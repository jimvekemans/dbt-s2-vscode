//! The text of `--help`: every check, its limits and how it is counted, from the table.

use crate::thresholds::{RULES, Rule, limit_text};

const INTRO: &str = "\
quality-gate: the Rust quality gate

Reads every .rs file under --root with syn, measures files and functions against the
limits below, and compares the violations with a baseline. It fails when the code is
worse than the baseline: a violation that is not in it, or one whose value grew. It
passes, and says so, when a baselined violation got better or went away. It does not
need the workspace to compile.

Usage
    quality-gate [--root <dir>] [--baseline <file>] [--format text|json] [--update-baseline]

Options
    --root <dir>         The folder to measure: the one that holds crates/ and bins/.
                         Default: the current folder.
    --baseline <file>    The baseline. Default: <root>/quality-baseline.txt.
    --format text|json   The report. Default: text.
    --update-baseline    Rewrite the baseline from the code as it is now, and nothing
                         else. It is for ratcheting down: run it after fixing violations,
                         or after a reviewed move or rename, and commit the diff with the
                         reason. A line that appears or grows in that diff needs a
                         reviewer's yes.
    -h, --help           This text.

Checks (a value above its limit is a violation, so limit 0 allows none; the limits are
the constants of kit-quality/src/thresholds.rs)";

const OUTRO: &str = "\
Test code
    A file named tests.rs, a file under a folder named tests, examples or benches (code
    that no package ships), a module declared under #[cfg(test)] (found from the file
    that declares it), and everything inside a #[cfg(test)] item or a #[test] function.
    It has the limits on the right.

What is read
    Every .rs file under --root except folders that start with a dot, node_modules, the
    target folder of a crate, and files whose first lines say @generated. A function is
    named by its file and its item path (impl Foo::fn bar, mod x::fn y), not by its line;
    a second function of one path in a file is called '#2', the third '#3'.

Exit codes
    0  passed (also --help, and --update-baseline)
    1  failed: a violation that is not in the baseline, or a worse one
    2  no verdict: a usage error, no baseline, a malformed baseline, a file that does not
       parse or cannot be read, no Rust files under --root
";

pub fn render_help() -> String {
    let rules: Vec<String> = RULES.iter().map(describe_rule).collect();
    format!("{INTRO}\n\n{}\n\n{OUTRO}", rules.join("\n\n"))
}

fn describe_rule(rule: &Rule) -> String {
    let (production, test) = (limit_text(rule.production), limit_text(rule.test));
    let heading = format!(
        "    {}  limit {production} {}; test code {test}",
        rule.check, rule.unit
    );
    format!("{heading}\n{}", wrap(rule.counted, "        ", 88))
}

/// Breaks `text` into lines of at most `width` characters, each starting with `indent`.
fn wrap(text: &str, indent: &str, width: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.len() + 1 + word.len() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(format!("{indent}{word}")),
        }
    }
    lines.join("\n")
}
