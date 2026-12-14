//! What is known about a file once it is read, before any limit is applied.

use crate::model::{ItemPath, RelPath, Scope};

/// Whose signature a function has. A method of a trait impl has the trait's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureOrigin {
    Own,
    FixedByTrait,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionFacts {
    pub item: ItemPath,
    pub line: u32,
    pub body_lines: u32,
    pub complexity: u32,
    pub nesting: u32,
    pub parameters: u32,
    pub bool_parameters: u32,
    pub string_errors: u32,
    pub unwraps: u32,
    pub signature: SignatureOrigin,
    pub scope: Scope,
}

/// A type whose name ends in `Manager`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagerFacts {
    pub item: ItemPath,
    pub line: u32,
    pub scope: Scope,
}

/// A `mod name;` that a file declares, with the inline modules around it. The file it
/// names is found from the path of the file that declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleDeclaration {
    pub path: Vec<String>,
    pub scope: Scope,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileFacts {
    pub lines: u32,
    pub has_header: bool,
    pub functions: Vec<FunctionFacts>,
    pub managers: Vec<ManagerFacts>,
    pub declared_modules: Vec<ModuleDeclaration>,
}

/// A file that was read. Its scope is `Test` once the files that declare it are known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyzedFile {
    pub path: RelPath,
    pub scope: Scope,
    pub facts: FileFacts,
}
