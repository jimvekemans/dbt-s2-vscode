//! The vocabulary of the gate: the checks, test or production code, where a thing is, and
//! what a violation is.

use std::fmt;

/// One thing the gate measures. The order is the order of the report and of the baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Check {
    FileLength,
    FunctionLength,
    Complexity,
    Nesting,
    Parameters,
    BoolParameter,
    UnwrapCall,
    StringError,
    ManagerType,
    ModuleHeader,
}

impl Check {
    pub const ALL: [Check; 10] = [
        Check::FileLength,
        Check::FunctionLength,
        Check::Complexity,
        Check::Nesting,
        Check::Parameters,
        Check::BoolParameter,
        Check::UnwrapCall,
        Check::StringError,
        Check::ManagerType,
        Check::ModuleHeader,
    ];

    /// The name used in the report, in the baseline and in JSON.
    pub fn name(self) -> &'static str {
        match self {
            Check::FileLength => "file-length",
            Check::FunctionLength => "function-length",
            Check::Complexity => "complexity",
            Check::Nesting => "nesting",
            Check::Parameters => "parameters",
            Check::BoolParameter => "bool-parameter",
            Check::UnwrapCall => "unwrap",
            Check::StringError => "string-error",
            Check::ManagerType => "manager-type",
            Check::ModuleHeader => "module-header",
        }
    }

    pub fn parse(name: &str) -> Option<Check> {
        Check::ALL.into_iter().find(|check| check.name() == name)
    }
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Test code has limits of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Production,
    Test,
}

impl Scope {
    /// The scope of a thing inside another: test code stays test code.
    pub fn within(self, outer: Scope) -> Scope {
        if self == Scope::Test || outer == Scope::Test {
            Scope::Test
        } else {
            Scope::Production
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Scope::Production => "production",
            Scope::Test => "test",
        }
    }
}

/// A file, relative to the root that was measured, written with forward slashes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(String);

impl RelPath {
    pub fn new(path: impl Into<String>) -> RelPath {
        RelPath(path.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where in a file a thing is, as `mod a::impl Foo::fn bar`; `-` for the file itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemPath(String);

impl ItemPath {
    pub const FILE: &'static str = "-";

    pub fn new(path: impl Into<String>) -> ItemPath {
        ItemPath(path.into())
    }

    pub fn of_file() -> ItemPath {
        ItemPath(ItemPath::FILE.to_string())
    }

    pub fn is_file(&self) -> bool {
        self.0 == ItemPath::FILE
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ItemPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What the baseline knows a violation by: not its line, so that edits elsewhere in the
/// file do not move it. The derived order is the order of the baseline file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub check: Check,
    pub file: RelPath,
    pub item: ItemPath,
}

/// A measured value above its limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub key: Key,
    pub line: u32,
    pub value: u32,
    pub limit: u32,
    pub scope: Scope,
}

impl Violation {
    /// How far over the limit, for putting the worst first.
    pub fn overshoot(&self) -> u32 {
        self.value.saturating_sub(self.limit)
    }
}
