//! Every limit of the gate, and how each is counted, in one table that `--help` prints.

use crate::model::{Check, Scope};

/// What one check measures and where it draws the line. A value above a limit is a
/// violation. `None` means the check does not look at that kind of code.
pub struct Rule {
    pub check: Check,
    pub production: Option<u32>,
    pub test: Option<u32>,
    pub unit: &'static str,
    pub counted: &'static str,
}

/// The rules, in the order of `Check::ALL`. Change a limit here and nowhere else: the
/// help, the report and the tests read this table. Lowering a limit makes the code that
/// crosses it new violations; raise nothing to make a failure go away.
pub const RULES: [Rule; 10] = [
    Rule {
        check: Check::FileLength,
        production: Some(800),
        test: Some(1500),
        unit: "lines",
        counted: "Lines of the .rs file, as `wc -l` counts them. Test code is a file named \
                  tests.rs, a file under a tests, examples or benches folder, and a module \
                  declared #[cfg(test)] (found from the file that declares it).",
    },
    Rule {
        check: Check::FunctionLength,
        production: Some(40),
        test: Some(80),
        unit: "code lines",
        counted: "Code lines of a function body: the lines strictly between the line of its \
                  opening { and the line of its closing }, without blank lines and \
                  comment-only lines (every line of a multi-line string counts). The \
                  signature is not counted. A closure counts in its function; a function \
                  nested in a function counts in both.",
    },
    Rule {
        check: Check::Complexity,
        production: Some(15),
        test: Some(20),
        unit: "paths",
        counted: "Cyclomatic complexity: 1, plus 1 for each if (an else if is an if), \
                  while, for, loop, match arm after the first, match guard, && and ||, ? \
                  and let-else. The arguments of macros are not read. A nested function is \
                  measured on its own.",
    },
    Rule {
        check: Check::Nesting,
        production: Some(4),
        test: Some(5),
        unit: "levels",
        counted: "The deepest stack of if, match, while, for and loop bodies and closures \
                  inside one function. An else if chain is one level; the condition of an \
                  if and the scrutinee of a match are on the level of the construct.",
    },
    Rule {
        check: Check::Parameters,
        production: Some(4),
        test: Some(6),
        unit: "parameters",
        counted: "Parameters of a signature, self not counted. A method of a trait impl is \
                  skipped: the trait fixes its signature. The house style prefers a \
                  named-field request struct from three; the limit is where the code \
                  already is, to be lowered as it is migrated.",
    },
    Rule {
        check: Check::BoolParameter,
        production: Some(0),
        test: None,
        unit: "bool parameters",
        counted: "Parameters of type bool in a function of non-test code (trait impls \
                  skipped). Use a two-variant enum.",
    },
    Rule {
        check: Check::UnwrapCall,
        production: Some(0),
        test: None,
        unit: "calls",
        counted: "Calls of .unwrap() with no argument in a function of non-test code. Use \
                  ? or .expect(\"why it cannot fail\").",
    },
    Rule {
        check: Check::StringError,
        production: Some(0),
        test: None,
        unit: "return types",
        counted: "A return type Result<_, String> in non-test code (trait impls skipped). \
                  Use a thiserror enum.",
    },
    Rule {
        check: Check::ManagerType,
        production: Some(0),
        test: None,
        unit: "types",
        counted: "A struct, enum, union, trait or type alias whose name ends in Manager, in \
                  non-test code. Name the role: Registry, Runner, Scheduler, Client.",
    },
    Rule {
        check: Check::ModuleHeader,
        production: Some(0),
        test: None,
        unit: "files",
        counted: "A file of non-test code that does not start with a `//!` header.",
    },
];

/// A limit as the report and the help write it.
pub fn limit_text(limit: Option<u32>) -> String {
    limit.map_or("not checked".to_string(), |limit| limit.to_string())
}

pub fn rule_of(check: Check) -> &'static Rule {
    &RULES[check as usize]
}

/// The limit for a check in production or test code, `None` when it is not checked there.
pub fn limit_of(check: Check, scope: Scope) -> Option<u32> {
    let rule = rule_of(check);
    match scope {
        Scope::Production => rule.production,
        Scope::Test => rule.test,
    }
}
