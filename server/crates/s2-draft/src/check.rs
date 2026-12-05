//! Tags that are not complete, and blocks without their end.

use crate::{
    BlockRole, CalledName, Closing, JinjaProblem, JinjaScan, JinjaTag, Severity,
    TagKind, TextFix,
};

/// Statement words that open a block closed by `end<word>`; `set` only in its block
/// form.
pub const BLOCK_WORDS: &[&str] = &[
    "if",
    "for",
    "macro",
    "call",
    "filter",
    "set",
    "raw",
    "materialization",
    "test",
    "snapshot",
    "docs",
];

/// Unclosed tags at their opening; when every tag is closed, blocks without their end
/// at their opening and ends that close nothing.
pub fn check_jinja(scan: &JinjaScan) -> Vec<JinjaProblem> {
    let unclosed: Vec<JinjaProblem> = scan
        .tags
        .iter()
        .filter(|tag| tag.closing == Closing::Unclosed)
        .map(|tag| JinjaProblem {
            severity: Severity::Error,
            message: format!("This `{}` is not closed.", tag.kind.opening()),
            at: tag.opening(),
            fix: None,
        })
        .collect();
    if !unclosed.is_empty() {
        return unclosed;
    }
    let mut problems = Vec::new();
    let mut open: Vec<(&JinjaTag, &str)> = Vec::new();
    for tag in scan
        .tags
        .iter()
        .filter(|tag| tag.kind == TagKind::Statement)
    {
        let Some(word) = tag.block_word.as_deref() else {
            continue;
        };
        match tag.block_role {
            BlockRole::Opens => open.push((tag, word)),
            BlockRole::Closes => {
                let opened = &word["end".len()..];
                match open.iter().rposition(|(_, open_word)| *open_word == opened) {
                    Some(position) => {
                        for (unended, open_word) in open.drain(position..).skip(1) {
                            problems.push(describe_missing_end(unended, open_word));
                        }
                    }
                    None => problems.push(JinjaProblem {
                        severity: Severity::Error,
                        message: format!("This `{{% {word} %}}` closes nothing."),
                        at: tag.span,
                        fix: None,
                    }),
                }
            }
            BlockRole::None => {}
        }
    }
    for (unended, word) in open {
        problems.push(describe_missing_end(unended, word));
    }
    problems.sort_by_key(|problem| problem.at.start);
    problems
}

fn describe_missing_end(tag: &JinjaTag, word: &str) -> JinjaProblem {
    JinjaProblem {
        severity: Severity::Error,
        message: format!("This `{{% {word} %}}` has no `{{% end{word} %}}`."),
        at: tag.span,
        fix: None,
    }
}

/// A known name one or two edits away.
pub fn suggest_name<'a>(name: &str, known: &'a [String]) -> Option<&'a str> {
    s2_sql::find_nearest(name, known)
}

/// For a call of a macro the project does not have; `known` are the macros it has.
pub fn describe_unknown_macro(call: &CalledName, known: &[String]) -> JinjaProblem {
    let name = &call.name;
    let (message, fix) = match suggest_name(name, known) {
        Some(near) => (
            format!("There is no macro `{name}`. Did you mean `{near}`?"),
            Some(TextFix {
                title: format!("Change to `{near}`"),
                replace: call.at,
                with: near.to_string(),
            }),
        ),
        None => (format!("There is no macro `{name}`."), None),
    };
    JinjaProblem {
        severity: Severity::Error,
        message,
        at: call.at,
        fix,
    }
}
