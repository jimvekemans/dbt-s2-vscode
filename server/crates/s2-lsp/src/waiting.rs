//! Rule 4 of `errors.md`: an error under the cursor waits. Which problems of an open
//! file are published now, and when to look again.

use std::time::Duration;

use lsp_types::{Diagnostic, NumberOrString, Range};

/// After this long without a change, every problem is published.
pub const SETTLE_TIME: Duration = Duration::from_millis(1000);

const TYPING_CODES: [&str; 2] = ["sql-syntax", "jinja"];
const NAME_CODES: [&str; 5] = [
    "unknown-column",
    "ambiguous-column",
    "unknown-table",
    "not-a-ref",
    "not-a-source",
];
/// Problems that sit on the name of a call while its arguments are being typed: `sum(a`
/// is not yet `sum(a, b)`.
const CALL_CODES: [&str; 2] = ["unsupported-function", "argument-count"];
/// A form that is complete only once the next word is typed: `left join t` before `on`.
const FORM_CODES: [&str; 1] = ["unsupported-syntax"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// This long after the last change.
    Typing(Duration),
    /// A save, or the text settled: everything.
    Settled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Publication {
    pub now: Vec<Diagnostic>,
    pub look_again_in: Option<Duration>,
}

/// `published` is the set published before this change, moved to the new text;
/// `changed` is where the new text differs from the text it was published for.
pub fn select_published(
    published: &[Diagnostic],
    found: &[Diagnostic],
    changed: Option<Range>,
    moment: Moment,
) -> Publication {
    let since_change = match moment {
        Moment::Typing(since_change) if since_change < SETTLE_TIME => since_change,
        _ => {
            return Publication {
                now: found.to_vec(),
                look_again_in: None,
            };
        }
    };
    let is_new = |diagnostic: &Diagnostic| {
        !published.iter().any(|known| {
            known.code == diagnostic.code
                && known.message == diagnostic.message
                && known.range == diagnostic.range
        })
    };
    let waits = |diagnostic: &&Diagnostic| {
        let code = code_of(diagnostic);
        let typing = TYPING_CODES.contains(&code) && is_new(diagnostic);
        let under_change = (NAME_CODES.contains(&code)
            || CALL_CODES.contains(&code)
            || FORM_CODES.contains(&code))
            && changed
                .is_some_and(|changed| touches(reach_of(diagnostic, code), changed));
        typing || under_change
    };
    let held = found.iter().filter(waits).count();
    Publication {
        now: found
            .iter()
            .filter(|diagnostic| !waits(diagnostic))
            .cloned()
            .collect(),
        look_again_in: (held > 0).then(|| SETTLE_TIME - since_change),
    }
}

/// Where a change touches a problem: its place, and for a call the rest of the line, where
/// the arguments are typed.
fn reach_of(diagnostic: &Diagnostic, code: &str) -> Range {
    let mut reach = diagnostic.range;
    if CALL_CODES.contains(&code) {
        reach.end.character = u32::MAX;
    }
    reach
}

fn code_of(diagnostic: &Diagnostic) -> &str {
    match &diagnostic.code {
        Some(NumberOrString::String(code)) => code,
        _ => "",
    }
}

/// Overlapping or meeting at an end.
fn touches(range: Range, changed: Range) -> bool {
    let before = |left: lsp_types::Position, right: lsp_types::Position| {
        (left.line, left.character) < (right.line, right.character)
    };
    !before(range.end, changed.start) && !before(changed.end, range.start)
}

#[cfg(test)]
mod tests {
    use lsp_types::{DiagnosticSeverity, Position};

    use super::*;

    fn found(code: &str, line: u32, start: u32, end: u32, message: &str) -> Diagnostic {
        Diagnostic {
            range: Range::new(Position::new(line, start), Position::new(line, end)),
            severity: Some(DiagnosticSeverity::ERROR),
            code: Some(NumberOrString::String(code.to_string())),
            message: message.to_string(),
            ..Diagnostic::default()
        }
    }

    fn on_line(line: u32, start: u32, end: u32) -> Option<Range> {
        Some(Range::new(
            Position::new(line, start),
            Position::new(line, end),
        ))
    }

    const SOON: Moment = Moment::Typing(Duration::from_millis(200));

    #[test]
    fn a_new_syntax_error_waits_until_the_text_settles() {
        let syntax = found("sql-syntax", 4, 2, 8, "Something is missing after `on`.");
        let soon = select_published(
            &[],
            std::slice::from_ref(&syntax),
            on_line(4, 8, 9),
            SOON,
        );
        assert!(soon.now.is_empty());
        assert_eq!(soon.look_again_in, Some(Duration::from_millis(800)));
        let settled = Moment::Typing(SETTLE_TIME);
        let later = select_published(
            &[],
            std::slice::from_ref(&syntax),
            on_line(4, 8, 9),
            settled,
        );
        assert_eq!(later.now, std::slice::from_ref(&syntax));
        assert_eq!(later.look_again_in, None);
        let known = select_published(
            std::slice::from_ref(&syntax),
            std::slice::from_ref(&syntax),
            on_line(9, 0, 1),
            SOON,
        );
        assert_eq!(known.now, [syntax], "published before: it stays");
    }

    #[test]
    fn a_name_problem_under_the_change_waits() {
        let unknown = found("unknown-column", 3, 4, 9, "`t` has no column `amont`.");
        let typed_at_end = select_published(
            &[],
            std::slice::from_ref(&unknown),
            on_line(3, 9, 9),
            SOON,
        );
        assert!(typed_at_end.now.is_empty());
        assert!(typed_at_end.look_again_in.is_some());
        let inside = select_published(
            &[],
            std::slice::from_ref(&unknown),
            on_line(3, 5, 6),
            SOON,
        );
        assert!(inside.now.is_empty());
    }

    #[test]
    fn a_problem_elsewhere_is_published_soon() {
        let unknown = found("unknown-column", 3, 4, 9, "`t` has no column `amont`.");
        let lint = found(
            "chunk-group",
            7,
            0,
            5,
            "This GROUP BY leaves out the chunk key.",
        );
        let soon = select_published(
            &[],
            &[unknown.clone(), lint.clone()],
            on_line(10, 0, 3),
            SOON,
        );
        assert_eq!(soon.now, [unknown, lint]);
        assert_eq!(soon.look_again_in, None);
    }

    #[test]
    fn a_problem_that_is_gone_is_removed_at_once() {
        let syntax = found("sql-syntax", 4, 2, 8, "Something is missing after `on`.");
        let soon = select_published(
            std::slice::from_ref(&syntax),
            &[],
            on_line(4, 8, 12),
            SOON,
        );
        assert!(soon.now.is_empty());
        assert_eq!(soon.look_again_in, None);
    }

    #[test]
    fn a_save_publishes_everything() {
        let syntax = found("sql-syntax", 4, 2, 8, "Something is missing after `on`.");
        let unknown = found("unknown-column", 3, 4, 9, "`t` has no column `amont`.");
        let all = [syntax, unknown];
        let saved = select_published(&[], &all, on_line(3, 4, 9), Moment::Settled);
        assert_eq!(saved.now, all);
        assert_eq!(saved.look_again_in, None);
    }

    #[test]
    fn the_new_problems_wait_under_the_cursor() {
        for (code, message) in [
            ("argument-count", "`sum` takes 1 argument, not 2."),
            (
                "unsupported-function",
                "`collect` only works inside a stored procedure on SingleStore.",
            ),
        ] {
            let call = found(code, 43, 4, 7, message);
            let under = select_published(
                &[],
                std::slice::from_ref(&call),
                on_line(43, 12, 13),
                SOON,
            );
            assert!(under.now.is_empty(), "{code} waits under the change");
            assert_eq!(under.look_again_in, Some(Duration::from_millis(800)));
            let elsewhere = select_published(
                &[],
                std::slice::from_ref(&call),
                on_line(10, 0, 3),
                SOON,
            );
            assert_eq!(elsewhere.now, std::slice::from_ref(&call));
            let settled = select_published(
                &[],
                std::slice::from_ref(&call),
                on_line(43, 12, 13),
                Moment::Typing(SETTLE_TIME),
            );
            assert_eq!(settled.now, [call]);
        }
    }

    #[test]
    fn a_form_singlestore_refuses_waits_under_the_change() {
        let form = found(
            "unsupported-syntax",
            35,
            14,
            23,
            "SingleStore does not accept `left join` without `on`. Write `on` and the condition that matches the rows, or `using` and the shared column.",
        );
        let under = select_published(
            &[],
            std::slice::from_ref(&form),
            on_line(35, 23, 24),
            SOON,
        );
        assert!(under.now.is_empty(), "the `on` is still being typed");
        assert_eq!(under.look_again_in, Some(Duration::from_millis(800)));
        let beyond = select_published(
            &[],
            std::slice::from_ref(&form),
            on_line(35, 30, 31),
            SOON,
        );
        assert_eq!(beyond.now, std::slice::from_ref(&form));
        let elsewhere =
            select_published(&[], std::slice::from_ref(&form), on_line(10, 0, 3), SOON);
        assert_eq!(elsewhere.now, std::slice::from_ref(&form));
        let settled = select_published(
            &[],
            std::slice::from_ref(&form),
            on_line(35, 23, 24),
            Moment::Typing(SETTLE_TIME),
        );
        assert_eq!(settled.now, [form]);
    }
}
