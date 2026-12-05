//! What to offer at the cursor: a ranked list, the card beside it, signature help and
//! the columns a YAML file can still list (pure: text, cursor and what the project
//! knows in, lists out).

mod cards;
mod jinja;
mod signature;
mod sql;
mod usage;
mod words;
mod world;
mod yaml;

#[cfg(test)]
mod tests;

use s2_lineage::VisibleColumn;
use s2_sql::TextSpan;

pub use jinja::locate_jinja_cursor;
pub use sql::locate_sql_cursor;
pub use usage::{ModelUse, UsageCounts, gather_usage_counts, prepare_model_use};
pub use world::{
    DeclaredColumns, FileKind, FunctionCatalogue, MacroHome, MacroInfo, MacroKind,
    ModelColumn, ModelInfo, ProjectVariable, SourceInfo, World,
};

/// Where the cursor is: in the SQL, or inside a Jinja tag of the template.
#[derive(Debug, Clone, PartialEq)]
pub enum Cursor {
    Sql(Box<SqlCursor>),
    Jinja(JinjaCursor),
}

/// The cursor in SQL, with what the statement around it makes visible.
#[derive(Debug, Clone, PartialEq)]
pub struct SqlCursor {
    /// The word being typed, in the SQL.
    pub typed: TextSpan,
    pub visible: s2_lineage::VisibleNames,
    /// The words the statement can continue with.
    pub keywords: Vec<&'static str>,
    /// The call whose parentheses the cursor is in.
    pub call: Option<s2_sql::OpenCall>,
    pub item: SelectItemPlace,
    /// Inside a string, a comment or a number.
    pub inert: Option<s2_sql::Inert>,
}

/// Whether the cursor starts the first item of a select list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectItemPlace {
    FirstItem,
    Elsewhere,
}

/// The cursor inside a Jinja tag of the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JinjaCursor {
    /// The word or quoted text being typed, in the template.
    pub typed: TextSpan,
    pub place: JinjaPlace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JinjaPlace {
    /// `{{ ▮`: a name starts the expression.
    ExpressionStart,
    /// `ref('▮`
    RefName,
    /// `source('▮`
    SourceName,
    /// `source('raw', '▮`
    SourceTable { source: String },
    /// `var('▮`
    VariableName,
    /// `config(▮`; the keys already written.
    ConfigKey { written: Vec<String> },
    /// `config(materialized='▮`
    ConfigValue { key: String },
    /// Inside the parentheses of a call, outside quotes.
    Argument { name: String, argument: usize },
    /// Anywhere else in a tag.
    Elsewhere,
}

/// What a list item is, so the editor can choose an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CandidateKind {
    Cte,
    Model,
    Source,
    Table,
    Input,
    Column,
    /// Several columns, a join condition: written for the user.
    Suggestion,
    Function,
    Macro,
    Keyword,
    Setting,
    Value,
    Variable,
}

/// Whether choosing the item should open the next list by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextList {
    Opens,
    Stays,
}

/// What an item stands for, for its card.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    Cte {
        name: String,
        columns: Vec<VisibleColumn>,
    },
    Model {
        name: String,
    },
    Source {
        source: String,
        table: String,
    },
    SourceName {
        source: String,
    },
    Column {
        /// The input it is read from, as the query names it.
        input: String,
        column: VisibleColumn,
    },
    Function {
        name: String,
    },
    Macro {
        name: String,
    },
    Setting {
        key: String,
    },
    Variable {
        name: String,
    },
    /// A keyword, a value, a written suggestion: the line says it all.
    Plain,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub label: String,
    /// What it is, in at most four words.
    pub grey: String,
    /// With `$1`, `$2` where the cursor goes next.
    pub insert: String,
    /// The word being typed, which the insertion replaces.
    pub replaces: TextSpan,
    /// What typing filters on.
    pub filter: String,
    /// 0 first.
    pub rank: usize,
    pub kind: CandidateKind,
    pub next: NextList,
    pub subject: Subject,
}

/// A ranked list; when empty, why.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompletionList {
    pub items: Vec<Candidate>,
    pub empty_because: Option<String>,
}

impl CompletionList {
    pub(crate) fn of(
        mut items: Vec<Candidate>,
        reason: impl FnOnce() -> String,
    ) -> CompletionList {
        for (rank, item) in items.iter_mut().enumerate() {
            item.rank = rank;
        }
        let empty_because = items.is_empty().then(reason);
        CompletionList {
            items,
            empty_because,
        }
    }

    pub(crate) fn empty(reason: impl Into<String>) -> CompletionList {
        CompletionList {
            items: Vec::new(),
            empty_because: Some(reason.into()),
        }
    }
}

/// The signature of the call around the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHelp {
    /// `date_format(date, format)`
    pub label: String,
    /// Each parameter in `label`.
    pub parameters: Vec<TextSpan>,
    /// Index into `parameters`.
    pub active: usize,
    /// What it does.
    pub purpose: Option<String>,
    /// Where a macro is defined.
    pub home: Option<String>,
}

impl SignatureHelp {
    /// The lines a user reads.
    pub fn describe(&self) -> String {
        [
            Some(self.label.as_str()),
            self.purpose.as_deref(),
            self.home.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
    }
}

/// Ranked items for the cursor; or none, with the reason.
pub fn gather_candidates(cursor: &Cursor, world: &World) -> CompletionList {
    match cursor {
        Cursor::Sql(cursor) => sql::gather_sql_candidates(cursor, world),
        Cursor::Jinja(cursor) => jinja::gather_jinja_candidates(cursor, world),
    }
}

/// The card beside the list for one item.
pub fn describe_candidate(candidate: &Candidate, world: &World) -> String {
    cards::describe_subject(candidate, world)
}

pub fn prepare_signature_help(cursor: &Cursor, world: &World) -> Option<SignatureHelp> {
    signature::prepare_signature_help(cursor, world)
}

/// Columns of the model whose `columns:` the cursor is in that the YAML does not
/// list yet.
pub fn gather_yaml_candidates(
    yaml: &str,
    offset: usize,
    world: &World,
) -> CompletionList {
    yaml::gather_yaml_candidates(yaml, offset, world)
}
