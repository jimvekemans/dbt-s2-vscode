//! The commands of dbt that build nothing: clean, the docs site, and the cleanup of the
//! warehouse by a macro of the project.

use crate::cleanup::{Cleanup, compose_cleanup_operation};
use crate::command::{ProjectSettings, SelectionFlags, compose_selection_arguments};

/// Where `dbt docs serve` listens: this machine only.
pub const DOCS_HOST: &str = "127.0.0.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectTask {
    Clean,
    DocsGenerate,
    DocsServe,
    /// `dbt run-operation` of the project's cleanup macro.
    CleanUpWarehouse,
}

/// The port `dbt docs serve` listens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocsPort(pub u16);

impl Default for DocsPort {
    fn default() -> DocsPort {
        DocsPort(8580)
    }
}

/// What one task is composed from.
#[derive(Debug, Clone, Copy)]
pub struct TaskRequest<'a> {
    pub task: ProjectTask,
    pub settings: &'a ProjectSettings,
    pub docs_port: DocsPort,
    pub cleanup: &'a Cleanup,
}

/// The folders `clean-targets` of `dbt_project.yml` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanTargets {
    Named(Vec<String>),
    /// Not written, empty, or written with Jinja: dbt alone knows.
    Unread,
}

impl ProjectTask {
    pub const ALL: [ProjectTask; 4] = [
        ProjectTask::Clean,
        ProjectTask::DocsGenerate,
        ProjectTask::DocsServe,
        ProjectTask::CleanUpWarehouse,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ProjectTask::Clean => "Clean Project",
            ProjectTask::DocsGenerate => "Generate dbt Docs",
            ProjectTask::DocsServe => "Open dbt Docs",
            ProjectTask::CleanUpWarehouse => "Clean Up Warehouse",
        }
    }

    /// dbt's command group, when the subcommand has one, and its subcommand.
    fn words(self) -> (Option<&'static str>, &'static str) {
        match self {
            ProjectTask::Clean => (None, "clean"),
            ProjectTask::DocsGenerate => (Some("docs"), "generate"),
            ProjectTask::DocsServe => (Some("docs"), "serve"),
            ProjectTask::CleanUpWarehouse => (None, "run-operation"),
        }
    }
}

/// The arguments after the program: the task's words, the macro and its arguments for
/// the cleanup, the project settings, and for the docs server where it listens. Nothing
/// of `dbtS2.dbt.buildArgs`: those are for the runs that build.
pub fn compose_task_arguments(request: &TaskRequest) -> Vec<String> {
    let (group, subcommand) = request.task.words();
    let mut with_settings = compose_selection_arguments(
        subcommand,
        &SelectionFlags::default(),
        request.settings,
        &[],
    )
    .into_iter();
    let verb = with_settings.next();
    let (operation, listening) = match request.task {
        ProjectTask::DocsServe => {
            (Vec::new(), write_listening_flags(request.docs_port))
        }
        ProjectTask::CleanUpWarehouse => {
            (compose_cleanup_operation(request.cleanup), Vec::new())
        }
        ProjectTask::Clean | ProjectTask::DocsGenerate => (Vec::new(), Vec::new()),
    };
    group
        .map(str::to_string)
        .into_iter()
        .chain(verb)
        .chain(operation)
        .chain(with_settings)
        .chain(listening)
        .collect()
}

/// `--no-open`: the editor shows the site, not the system's browser.
fn write_listening_flags(port: DocsPort) -> Vec<String> {
    [
        "--host",
        DOCS_HOST,
        "--port",
        &port.0.to_string(),
        "--no-open",
    ]
    .map(str::to_string)
    .to_vec()
}

/// `http://127.0.0.1:8580/`.
pub fn write_docs_url(port: DocsPort) -> String {
    format!("http://{DOCS_HOST}:{}/", port.0)
}

/// Read line by line, as the file is written: a block list or one in brackets under a
/// `clean-targets:` at the start of a line. A name that is not a plain folder name
/// (Jinja, a control character) makes the whole list unread, so that the question
/// never shows a text it cannot vouch for.
pub fn read_clean_targets(project_file: &str) -> CleanTargets {
    let mut lines = project_file.lines();
    let Some(value) = lines.find_map(|line| line.strip_prefix("clean-targets:")) else {
        return CleanTargets::Unread;
    };
    let written = match strip_comment(value) {
        "" => gather_block_items(lines),
        bracketed => gather_bracket_items(bracketed),
    };
    let names: Option<Vec<String>> = written
        .unwrap_or_default()
        .into_iter()
        .map(standardize_folder_name)
        .collect();
    match names {
        Some(names) if !names.is_empty() => CleanTargets::Named(names),
        _ => CleanTargets::Unread,
    }
}

fn strip_comment(text: &str) -> &str {
    text.split(" #").next().unwrap_or_default().trim()
}

/// The `- name` lines that follow the key, up to the next key.
fn gather_block_items<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> Option<Vec<&'a str>> {
    let items = lines
        .map(str::trim_start)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map_while(|line| line.strip_prefix("- "))
        .map(strip_comment)
        .collect();
    Some(items)
}

fn gather_bracket_items(bracketed: &str) -> Option<Vec<&str>> {
    let inside = bracketed.strip_prefix('[')?.strip_suffix(']')?;
    let items = inside
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect();
    Some(items)
}

/// The name without its quotes; none for a name the question should not show.
fn standardize_folder_name(written: &str) -> Option<String> {
    let name = ['"', '\'']
        .into_iter()
        .find_map(|quote| written.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(written);
    let is_plain = |found: char| found.is_alphanumeric() || "-_./ ".contains(found);
    (!name.is_empty() && name.len() <= MOST_NAME_BYTES && name.chars().all(is_plain))
        .then(|| name.to_string())
}

const MOST_NAME_BYTES: usize = 200;

/// The folders the question names before it counts the rest.
const MOST_NAMED_FOLDERS: usize = 4;

pub fn write_clean_question(project: &str, targets: &CleanTargets) -> String {
    let names = match targets {
        CleanTargets::Named(names) => names.as_slice(),
        CleanTargets::Unread => &[],
    };
    match names {
        [] => format!(
            "Run dbt clean on {project}? dbt S2 reads no folder names under \
             clean-targets of dbt_project.yml, so dbt decides what it deletes."
        ),
        [only] => format!("Delete the folder {only} of {project}?"),
        [listed @ .., last] if names.len() <= MOST_NAMED_FOLDERS => {
            let listed = listed.join(", ");
            format!("Delete the folders {listed} and {last} of {project}?")
        }
        [..] => {
            let listed = names[..MOST_NAMED_FOLDERS].join(", ");
            let more = names.len() - MOST_NAMED_FOLDERS;
            format!("Delete the folders {listed} and {more} more of {project}?")
        }
    }
}
