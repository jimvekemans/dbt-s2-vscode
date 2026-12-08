//! Reading aids that need no engine: colours, folds, selection steps, workspace symbols,
//! links and hints (pure: text and names the server already found in, answers out, in
//! the coordinates of the text given).

mod colours;
mod folding;
mod lexer;
mod links;
mod routines;
mod selection;
mod signs;
mod symbols;

#[cfg(test)]
mod tests;

pub use s2_sql::{SqlText, TextSpan};

pub use colours::{
    TOKEN_KINDS, TOKEN_MARKS, colour_of_name, encode_colours, gather_call_colours,
    gather_jinja_colours,
};
pub use folding::gather_folds;
pub use lexer::blank_jinja;
pub use links::{describe_link, describe_star, gather_link_candidates};
pub use routines::{OutlineItem, OutlineKind, describe_routine_outline};
pub use selection::{gather_enclosing_spans, gather_enclosing_spans_by_brackets};
pub use signs::find_sign_at;
pub use symbols::{SymbolTable, describe_kind, search_symbols};

/// What a name is, in the order of [`TOKEN_KINDS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TokenKind {
    Class,
    Property,
    Function,
    Macro,
    Variable,
    Parameter,
    Type,
}

/// A set of [`TOKEN_MARKS`], one bit each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Marks(u32);

impl Marks {
    pub const NONE: Marks = Marks(0);
    pub const DECLARATION: Marks = Marks(1);
    pub const DEFAULT_LIBRARY: Marks = Marks(1 << 1);

    pub fn bits(self) -> u32 {
        self.0
    }

    pub fn has(self, other: Marks) -> bool {
        self.0 & other.0 == other.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Colour {
    pub at: TextSpan,
    pub kind: TokenKind,
    pub marks: Marks,
}

/// The kinds of names the server finds in compiled SQL (`s2_lineage::SymbolKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameKind {
    Relation,
    Cte,
    TableAlias,
    Column,
    ColumnAlias,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameRole {
    Defined,
    Used,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FoldKind {
    Code,
    Comment,
}

/// Lines are 0-based, as in LSP; `last_line` is the last line hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fold {
    pub first_line: u32,
    pub last_line: u32,
    pub kind: FoldKind,
}

/// What a `ref`, `source` or `doc` argument names; the server resolves it to a file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    Model {
        package: Option<String>,
        name: String,
    },
    Source {
        source: String,
    },
    SourceTable {
        source: String,
        table: String,
    },
    Doc {
        package: Option<String>,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkCandidate {
    /// The name inside the quotes.
    pub at: TextSpan,
    pub target: LinkTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarHint {
    pub label: String,
    /// One column per line.
    pub tooltip: String,
}

/// What owns a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    Model,
    Source,
    Seed,
    Snapshot,
}

/// In the order symbols of equal match are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolKind {
    Model,
    Source,
    Seed,
    Snapshot,
    Macro,
    Column(Owner),
}

/// A name of the project for Go to Symbol in Workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSymbol {
    /// The own name: `hub_customer`, the table of a source, the column.
    pub name: String,
    pub kind: SymbolKind,
    /// `raw` for a source table; the model or `source.table` for a column.
    pub container: Option<String>,
    /// Relative to the project root, with `/`.
    pub file: String,
    /// 1-based, when the symbol has a line of its own.
    pub line: Option<u32>,
}

impl ProjectSymbol {
    /// `raw.hub_customer`, `sat_customer.segment`.
    pub fn display_name(&self) -> String {
        match &self.container {
            Some(container) => format!("{container}.{}", self.name),
            None => self.name.clone(),
        }
    }
}
