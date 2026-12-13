//! What a change is: edits, files, the columns that get a name, and how it was shown
//! right.

use std::path::PathBuf;

use s2_graph::ColumnId;
use s2_sql::{LineColumn, SqlText, TextSpan};

use crate::verify::RenamedName;

/// A replacement of text in a file as it was read: `span` holds the old text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub file: PathBuf,
    pub span: TextSpan,
    /// Where `span` starts.
    pub at: LineColumn,
    pub old: String,
    pub text: String,
    /// Why the edit is not the plain one; the report prints it in its third column.
    pub reason: Option<String>,
}

/// The reason of an edit that writes a `*` out as its columns, one of them under the new
/// name.
pub(crate) const WRITTEN_OUT: &str = "the * is written out";

impl Edit {
    /// Whether the edit writes a `*` out as its columns.
    pub fn writes_star_out(&self) -> bool {
        self.reason.as_deref() == Some(WRITTEN_OUT)
    }

    /// Replaces `span` of `file`, whose text is `text`.
    pub fn replace(
        file: PathBuf,
        text: &SqlText,
        span: TextSpan,
        new_text: &str,
        reason: Option<&str>,
    ) -> Edit {
        Edit {
            at: text.line_column(span.start),
            old: text.slice(span).to_string(),
            file,
            span,
            text: new_text.to_string(),
            reason: reason.map(str::to_string),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRename {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// A file the change writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFile {
    pub path: PathBuf,
    pub text: String,
}

/// What holds a column that gets the new name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnHolder {
    /// A model or a source of the project: its schema, its YAML and its readers follow.
    Relation,
    /// A CTE or a subquery of one model's query: `column` names the model.
    Query,
}

/// A column that has the new name after the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamedColumn {
    pub column: ColumnId,
    pub holder: ColumnHolder,
    /// As the report names it: `model.column`, `source.table.column` or
    /// `model.cte.column`.
    pub shown: String,
    pub new_name: String,
    /// What the report says about it: how the column came to be renamed.
    pub why: Option<String>,
}

/// A place the change cannot follow: the model has an error there until it is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandPlace {
    pub file: PathBuf,
    pub span: TextSpan,
    pub at: LineColumn,
    pub reason: String,
}

/// A place that spells the old name and that nothing says the meaning of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookPlace {
    pub file: PathBuf,
    pub span: TextSpan,
    pub at: LineColumn,
    /// The line it stands in.
    pub text: String,
    /// Why what it means there is not known, when the line does not say it.
    pub reason: Option<String>,
}

/// The other places that spell the old name and stay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherPlaces {
    pub name: String,
    pub count: usize,
}

/// How the change was shown right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proof {
    /// Every touched model was rendered and traced again with the edits.
    ReadAgain { models: usize },
    /// The one model of a rename inside a file, the same.
    FileReadAgain,
    /// The model returns the same columns in the same order from the same places.
    SameResult,
    /// Every render of the model compiles to the same query as before.
    SameQuery,
    /// Found by name in the files; `what` says what was checked.
    FoundByName { what: String },
    /// Nothing that a model reads changes.
    NothingRead,
    /// The routine was read again with the edits: each name reads what it read before.
    RoutineReadAgain,
    /// Every file with an edit was read again: each call reads the routine it read.
    CallsReadAgain { files: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSet {
    /// The first line of the report: what is changed.
    pub title: String,
    pub edits: Vec<Edit>,
    pub renamed_files: Vec<FileRename>,
    pub new_files: Vec<NewFile>,
    pub renamed_columns: Vec<RenamedColumn>,
    /// Names inside one file that the edits write under another name.
    pub renamed_names: Vec<RenamedName>,
    pub by_hand: Vec<HandPlace>,
    pub look_at: Vec<LookPlace>,
    /// "After the rename".
    pub notes: Vec<String>,
    pub other_places: Option<OtherPlaces>,
    pub proof: Proof,
}

impl ChangeSet {
    pub fn new(title: String, proof: Proof) -> ChangeSet {
        ChangeSet {
            title,
            edits: Vec::new(),
            renamed_files: Vec::new(),
            new_files: Vec::new(),
            renamed_columns: Vec::new(),
            renamed_names: Vec::new(),
            by_hand: Vec::new(),
            look_at: Vec::new(),
            notes: Vec::new(),
            other_places: None,
            proof,
        }
    }

    /// The files with edits, in the order of their first edit.
    pub fn gather_edited_files(&self) -> Vec<&PathBuf> {
        let mut files: Vec<&PathBuf> = Vec::new();
        for edit in &self.edits {
            if !files.contains(&&edit.file) {
                files.push(&edit.file);
            }
        }
        files
    }
}

/// `text` with the edits of one file applied.
pub fn apply_edits(text: &str, edits: &[Edit]) -> String {
    let mut ordered: Vec<&Edit> = edits.iter().collect();
    ordered.sort_by_key(|edit| edit.span.start);
    let mut written = String::new();
    let mut copied = 0;
    for edit in ordered {
        let Some(kept) = text.get(copied..edit.span.start) else {
            continue;
        };
        if text.get(edit.span.start..edit.span.end).is_none() {
            continue;
        }
        written.push_str(kept);
        written.push_str(&edit.text);
        copied = edit.span.end;
    }
    written.push_str(text.get(copied..).unwrap_or_default());
    written
}
