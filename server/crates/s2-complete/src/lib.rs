//! What to offer at the cursor: a ranked list, the card beside it, signature help and
//! the columns a YAML file can still list (pure: text, cursor and what the project
//! knows in, lists out).

mod jinja;
mod pipeline;
mod routine;
mod signature;
mod sql;
mod usage;
mod words;
mod world;
mod yaml;

#[cfg(test)]
mod tests;

use s2_lineage::{InputOrigin, VisibleColumn};
use s2_sql::TextSpan;

pub use jinja::locate_jinja_cursor;
pub use pipeline::{PipelineCursor, locate_pipeline_cursor};
pub use routine::{DeclaredName, RoutineCursor, locate_routine_cursor};
pub use sql::locate_sql_cursor;
pub use usage::{
    ModelUse, UsageCounts, gather_function_calls, gather_macro_calls,
    gather_usage_counts, prepare_model_use, prepare_model_use_from,
};
pub use world::{
    DeclaredColumns, FileKind, FunctionCatalogue, MacroHome, MacroInfo, MacroKind,
    ModelColumn, ModelInfo, ModelKind, ProjectVariable, SourceInfo, World,
};

/// Where the cursor is: in the SQL, or inside a Jinja tag of the template.
#[derive(Debug, Clone, PartialEq)]
pub enum Cursor {
    Sql(Box<SqlCursor>),
    Jinja(JinjaCursor),
    /// In the body of a procedure or function.
    Routine(Box<RoutineCursor>),
    /// In a `CREATE PIPELINE` statement.
    Pipeline(Box<PipelineCursor>),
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
    /// The CTE whose body the cursor is in.
    pub cte: Option<String>,
    /// The names the text above the cursor reads after `from` or `join`, lowercased.
    pub read: Vec<String>,
    /// Right after `from (` with nothing after: a subquery may start as well.
    pub open_parenthesis: s2_sql::OpenParenthesis,
    /// How the statement around the cursor was read.
    pub parse: ParseStep,
    /// Inside a string, a comment or a number.
    pub inert: Option<s2_sql::Inert>,
}

/// Which step of the marker procedure read the statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParseStep {
    Parsed,
    ParsedAfterCut,
    Unreadable,
    NothingHere,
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
    /// `config(shard_key=[▮`: outside quotes, in the brackets of a list.
    ConfigList { key: String },
    /// `{% ▮`: the word of a statement tag. The blocks open before it, innermost
    /// last, each with the line (from 1) of the tag that opens it.
    TagStart {
        open: Vec<(String, usize)>,
        closing: TagClosing,
    },
    /// Inside the parentheses of a call, outside quotes.
    Argument { name: String, argument: usize },
    /// Anywhere else in a tag.
    Elsewhere,
}

/// What a list item is, so the editor can choose an icon.
/// Whether the tag at the cursor is closed already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagClosing {
    Closed,
    Open,
}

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
    /// A parameter or variable of the procedure or function being written.
    Declared,
    JinjaTag,
}

impl CandidateKind {
    /// Whether the text an item of this kind inserts is written here, with `$1` places;
    /// the others insert names of the project as they stand, whatever they hold.
    pub(crate) fn writes_places(self) -> bool {
        matches!(
            self,
            CandidateKind::Function
                | CandidateKind::Macro
                | CandidateKind::Keyword
                | CandidateKind::Setting
                | CandidateKind::JinjaTag
        )
    }
}

/// How the editor reads the text an item inserts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertFormat {
    Text,
    /// With `$1`, `$2`: places the cursor visits.
    Snippet,
}

impl InsertFormat {
    pub(crate) fn of(kind: CandidateKind, insert: &str) -> InsertFormat {
        let has_place = insert
            .match_indices('$')
            .any(|(at, _)| insert[at + 1..].starts_with(|c: char| c.is_ascii_digit()));
        match kind.writes_places() && has_place {
            true => InsertFormat::Snippet,
            false => InsertFormat::Text,
        }
    }
}

/// Whether choosing the item should open the next list by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextList {
    Opens,
    Stays,
}

/// Which thing an item is: what the server builds the item's card from (the card of
/// its hover). A keyword has no card.
#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    /// A model of the project, by its name.
    Model {
        name: String,
    },
    /// A source table.
    Source {
        source: String,
        table: String,
    },
    /// A source, all its tables.
    SourceName {
        source: String,
    },
    /// A CTE of this file, with its columns.
    Cte {
        name: String,
        columns: Vec<VisibleColumn>,
    },
    /// An input of the select that is no model, source or CTE: a subquery or a table.
    Input {
        name: String,
        origin: InputOrigin,
    },
    /// A column, with the input it comes from as the query names it.
    Column {
        input: String,
        origin: InputOrigin,
        column: VisibleColumn,
    },
    /// A column a model returns, outside SQL (YAML, `config`).
    ModelColumn {
        model: String,
        column: String,
    },
    /// A name the select list gives.
    SelectAlias {
        name: String,
    },
    Function {
        name: String,
    },
    /// A macro of the project or a package.
    Macro {
        name: String,
    },
    /// What dbt gives every model: `ref`, `source`, `config`, `var`, `this`, …
    DbtName {
        name: String,
    },
    /// A Jinja statement tag: `if`, `endfor`, …
    JinjaTag {
        word: String,
    },
    /// A `config` key.
    Setting {
        key: String,
    },
    /// A value of a `config` key.
    SettingValue {
        key: String,
        value: String,
    },
    /// A project variable.
    Variable {
        name: String,
    },
    /// A parameter or variable of a procedure or function, seen from `at`.
    Declared {
        name: String,
        at: usize,
    },
    Keyword {
        word: String,
    },
    /// Text written for the user from several things.
    Written(Writing),
}

/// What a written item is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Writing {
    /// A join condition other models use.
    JoinCondition,
    /// Key columns with the same name in both inputs.
    SameKeyColumns,
    /// The select items that are not aggregated.
    NotAggregated,
    /// Every column of one input.
    AllColumnsOf { input: String },
    /// `*`
    EveryColumn,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub label: String,
    /// What it is, in at most four words.
    pub grey: String,
    /// With `$1`, `$2` where the cursor goes next, when `format` says so.
    pub insert: String,
    pub format: InsertFormat,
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
        Cursor::Routine(cursor) => routine::gather_routine_candidates(cursor, world),
        Cursor::Pipeline(cursor) => pipeline::gather_pipeline_candidates(cursor, world),
    }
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
