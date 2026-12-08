//! Standard output. A write that fails ends the command: quietly when the reader went
//! away (`| head`), with a sentence on standard error for any other failure.

use std::fmt::Arguments;
use std::io::{ErrorKind, Write};

pub fn write(arguments: Arguments) {
    if let Err(error) = std::io::stdout().write_fmt(arguments) {
        stop_after(&error);
    }
}

pub fn write_line(arguments: Arguments) {
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout
        .write_fmt(arguments)
        .and_then(|()| stdout.write_all(b"\n"))
    {
        stop_after(&error);
    }
}

/// What the buffer still holds when the command is done.
pub fn flush() {
    if let Err(error) = std::io::stdout().flush() {
        stop_after(&error);
    }
}

/// Ends the command from wherever it writes, for `main` to catch: unwinding runs the
/// destructors, and the exit code stays `main`'s to give.
pub struct OutputEnded;

fn stop_after(error: &std::io::Error) -> ! {
    if error.kind() != ErrorKind::BrokenPipe {
        let _ = writeln!(
            std::io::stderr(),
            "dbt-s2 cannot write to standard output: {error}"
        );
    }
    std::panic::resume_unwind(Box::new(OutputEnded))
}

macro_rules! say {
    ($($argument:tt)*) => {
        $crate::console::write(format_args!($($argument)*))
    };
}

macro_rules! sayln {
    () => {
        $crate::console::write_line(format_args!(""))
    };
    ($($argument:tt)*) => {
        $crate::console::write_line(format_args!($($argument)*))
    };
}
