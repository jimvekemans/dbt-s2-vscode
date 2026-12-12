//! Standard output. A write that fails ends the command: quietly when the reader went
//! away (`| head`), with a sentence on standard error for any other failure.

use std::fmt::Arguments;
use std::io::{ErrorKind, Write};

/// What the project's own text may do on a terminal: nothing but print. Text from a
/// repository (a file name, a quoted line of YAML, a message of the engine) reaches the
/// terminal through here, so a control character in it (an escape sequence that moves
/// the cursor, sets the title or hides what was printed) or a character that reorders
/// text is a space. New lines and tabs stay.
fn make_plain(text: &str) -> String {
    let moves_the_terminal = |found: char| {
        (found.is_control() && found != '\n' && found != '\t')
            || matches!(found, '\u{061C}' | '\u{200E}' | '\u{200F}')
            || ('\u{202A}'..='\u{202E}').contains(&found)
            || ('\u{2066}'..='\u{2069}').contains(&found)
    };
    text.chars()
        .map(|found| {
            if moves_the_terminal(found) {
                ' '
            } else {
                found
            }
        })
        .collect()
}

pub fn write(arguments: Arguments) {
    let text = make_plain(&arguments.to_string());
    if let Err(error) = std::io::stdout().write_all(text.as_bytes()) {
        stop_after(&error);
    }
}

pub fn write_line(arguments: Arguments) {
    let text = make_plain(&arguments.to_string());
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout
        .write_all(text.as_bytes())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_a_repository_cannot_move_the_terminal_or_reorder_what_is_printed() {
        assert_eq!(make_plain("models/a\u{1b}[2J.sql"), "models/a [2J.sql");
        assert_eq!(make_plain("a\u{7}b\rc\u{9b}d"), "a b c d");
        assert_eq!(make_plain("gnp\u{202E}.sql"), "gnp .sql");
        assert_eq!(make_plain("a\u{2066}b"), "a b");
        // What a report is made of stays.
        assert_eq!(
            make_plain("a\tb\nc \u{e9}\u{4e2d}"),
            "a\tb\nc \u{e9}\u{4e2d}"
        );
    }
}
