//! Finding `sqlfmt` and running it on standard input, within a time limit.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::{NotFormatted, Side, TriedPlace};

/// What Format Document gives `sqlfmt`; on save the server passes less.
pub(crate) const DEFAULT_TIME_LIMIT: Duration = Duration::from_secs(10);

/// How often a run looks whether it is to stop.
const STOP_POLL: Duration = Duration::from_millis(20);

/// sqlfmt 0.30.0 puts this before the reason it refuses a file, on standard error.
const SQLFMT_ERROR_MARK: &str = "sqlfmt encountered an error:";

#[cfg(windows)]
const PROGRAM_NAMES: &[&str] = &["sqlfmt.exe", "sqlfmt"];
#[cfg(not(windows))]
const PROGRAM_NAMES: &[&str] = &["sqlfmt"];

/// `program arguments… -`, started in `folder` so that `sqlfmt` finds the project's
/// `pyproject.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlfmtCommand {
    program: PathBuf,
    arguments: Vec<String>,
    folder: Option<PathBuf>,
    time_limit: Duration,
}

impl SqlfmtCommand {
    pub fn new(program: impl Into<PathBuf>) -> SqlfmtCommand {
        SqlfmtCommand {
            program: program.into(),
            arguments: Vec::new(),
            folder: None,
            time_limit: DEFAULT_TIME_LIMIT,
        }
    }

    /// Before the `-` that is always last.
    pub fn with_arguments<I, S>(mut self, arguments: I) -> SqlfmtCommand
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.arguments.extend(arguments.into_iter().map(Into::into));
        self
    }

    pub fn in_folder(mut self, folder: impl Into<PathBuf>) -> SqlfmtCommand {
        self.folder = Some(folder.into());
        self
    }

    pub fn with_time_limit(mut self, limit: Duration) -> SqlfmtCommand {
        self.time_limit = limit;
        self
    }

    pub fn time_limit(&self) -> Duration {
        self.time_limit
    }
}

/// What came back from one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SqlfmtAnswer {
    Wrote(String),
    Refused(NotFormatted),
    /// Stopped from outside; the child is killed and reaped.
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stream {
    Output,
    Error,
}

/// The text goes in on standard input while both outputs are read on threads of their
/// own, so a large file cannot fill a pipe and stall. Past the time limit the child is
/// killed and reaped, as it is once `stop` is set; the reading threads end when the
/// pipes close.
pub(crate) fn run_sqlfmt(
    text: &str,
    command: &SqlfmtCommand,
    stop: &AtomicBool,
) -> SqlfmtAnswer {
    let mut process = Command::new(&command.program);
    process
        .args(&command.arguments)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(folder) = &command.folder {
        process.current_dir(folder);
    }
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            return SqlfmtAnswer::Refused(NotFormatted::CouldNotStart {
                program: command.program.display().to_string(),
                reason: error.to_string(),
            });
        }
    };
    let deadline = Instant::now() + command.time_limit;

    let (sender, receiver) = mpsc::channel();
    if let Err(error) = start_pipe_threads(&mut child, text, sender) {
        let refused = NotFormatted::CouldNotStart {
            program: command.program.display().to_string(),
            reason: format!("no thread to pass it the text: {error}"),
        };
        return kill_child(&mut child, SqlfmtAnswer::Refused(refused));
    }

    let (mut output, mut error) = (Vec::new(), Vec::new());
    let mut received = 0;
    while received < 2 {
        if stop.load(Ordering::Relaxed) {
            return kill_child(&mut child, SqlfmtAnswer::Stopped);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(left.min(STOP_POLL)) {
            Ok((Stream::Output, bytes)) => output = bytes,
            Ok((Stream::Error, bytes)) => error = bytes,
            Err(_) if left > STOP_POLL => continue,
            Err(_) => return stop_child(&mut child, command.time_limit),
        }
        received += 1;
    }
    let status = match wait_until(&mut child, deadline, stop) {
        Waited::Ended(status) => status,
        Waited::PastDeadline => return stop_child(&mut child, command.time_limit),
        Waited::Stopped => return kill_child(&mut child, SqlfmtAnswer::Stopped),
    };
    match status.success() {
        true => match String::from_utf8(output) {
            Ok(written) => SqlfmtAnswer::Wrote(written),
            Err(_) => SqlfmtAnswer::Refused(NotFormatted::Unreadable(Side::Result)),
        },
        false => SqlfmtAnswer::Refused(NotFormatted::SqlfmtRefused {
            message: read_refusal(
                &String::from_utf8_lossy(&error),
                &String::from_utf8_lossy(&output),
                status,
            ),
        }),
    }
}

/// One thread writes the text to standard input, one reads each output.
fn start_pipe_threads(
    child: &mut Child,
    text: &str,
    sender: mpsc::Sender<(Stream, Vec<u8>)>,
) -> std::io::Result<()> {
    if let Some(mut input) = child.stdin.take() {
        let text = text.as_bytes().to_vec();
        thread::Builder::new().spawn(move || input.write_all(&text))?;
    }
    read_on_thread(child.stdout.take(), Stream::Output, sender.clone())?;
    read_on_thread(child.stderr.take(), Stream::Error, sender)
}

fn read_on_thread(
    pipe: Option<impl Read + Send + 'static>,
    stream: Stream,
    sender: mpsc::Sender<(Stream, Vec<u8>)>,
) -> std::io::Result<()> {
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        let _ = sender.send((stream, bytes));
    })?;
    Ok(())
}

enum Waited {
    Ended(ExitStatus),
    PastDeadline,
    Stopped,
}

/// Both pipes are closed, so the child is ending; it is given until the deadline.
fn wait_until(child: &mut Child, deadline: Instant, stop: &AtomicBool) -> Waited {
    let mut pause = Duration::from_millis(1);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Waited::Ended(status);
        }
        if stop.load(Ordering::Relaxed) {
            return Waited::Stopped;
        }
        if Instant::now() >= deadline {
            return Waited::PastDeadline;
        }
        thread::sleep(pause.min(deadline.saturating_duration_since(Instant::now())));
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

fn stop_child(child: &mut Child, limit: Duration) -> SqlfmtAnswer {
    kill_child(
        child,
        SqlfmtAnswer::Refused(NotFormatted::NoAnswer { limit }),
    )
}

fn kill_child(child: &mut Child, answer: SqlfmtAnswer) -> SqlfmtAnswer {
    let _ = child.kill();
    let _ = child.wait();
    answer
}

/// sqlfmt's own reason; otherwise the last line on standard error (a Python traceback
/// ends with the exception), the first on standard output, or the exit code.
fn read_refusal(error: &str, output: &str, status: ExitStatus) -> String {
    let marked = error.lines().find_map(|line| {
        line.split_once(SQLFMT_ERROR_MARK)
            .map(|(_, reason)| reason.trim().to_string())
    });
    let last_error = error.lines().map(str::trim).rfind(|line| !line.is_empty());
    let first_output = output.lines().map(str::trim).find(|line| !line.is_empty());
    match (marked, last_error.or(first_output), status.code()) {
        (Some(reason), _, _) => reason,
        (None, Some(line), _) => line.to_string(),
        (None, None, Some(code)) => format!("it stopped with exit code {code}."),
        (None, None, None) => "it was stopped by a signal.".to_string(),
    }
}

/// The setting first, then `sqlfmt` on the PATH; every place tried is named when none
/// has it.
pub fn locate_sqlfmt(
    setting: Option<&Path>,
    path_variable: Option<&OsStr>,
) -> Result<PathBuf, NotFormatted> {
    let mut tried = Vec::new();
    if let Some(setting) = setting {
        if is_program(setting) {
            return Ok(setting.to_path_buf());
        }
        tried.push(TriedPlace::Setting(setting.to_path_buf()));
    }
    let on_path = path_variable
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| !folder.as_os_str().is_empty())
        .flat_map(|folder| PROGRAM_NAMES.iter().map(move |name| folder.join(name)))
        .find(|candidate| is_program(candidate));
    match on_path {
        Some(found) => Ok(found),
        None => {
            tried.push(TriedPlace::PathVariable);
            Err(NotFormatted::SqlfmtNotFound { tried })
        }
    }
}

fn is_program(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    let runnable = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let runnable = true;
    metadata.is_file() && runnable
}
