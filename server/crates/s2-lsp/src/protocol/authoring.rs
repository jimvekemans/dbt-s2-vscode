//! The wire types of the requests that write into the project from the editor's panels:
//! which node a file defines, the sources to declare, a file converted to a model, and
//! the documentation of a model.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{DocumentRef, FileLocation, TextPosition};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "NodeOfFileParams.ts")]
pub struct NodeOfFileParams {
    pub uri: String,
}

/// The node a file of the project defines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "NodeOfFile.ts")]
pub struct NodeOfFile {
    /// The name `ref()` takes.
    pub name: String,
    /// model, seed or snapshot.
    pub kind: String,
    /// The node's unique id.
    pub node: String,
}

/// How a planned change ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlannedOutcome.ts")]
pub enum PlannedOutcome {
    /// `edit` holds the change.
    Changes,
    /// There is nothing to change; `message` says so.
    Nothing,
    /// The change cannot be made; `message` says why.
    Refused,
}

/// A change the server planned and the editor makes: the answer of `planSources` and
/// `describe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlannedChange.ts")]
pub struct PlannedChange {
    pub outcome: PlannedOutcome,
    /// One sentence: what the edit does, or why there is none.
    pub message: String,
    /// The edit, as the editor's `WorkspaceEdit`; null unless the outcome is `changes`.
    #[ts(type = "unknown")]
    pub edit: Option<serde_json::Value>,
    /// The URIs of the files the edit changes or creates: the editor saves the ones
    /// that had no unsaved changes before.
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MissingSourceKind.ts")]
pub enum MissingSourceKind {
    /// A `source('a', 'b')` call that no YAML declares.
    UndeclaredCall,
    /// A `database.table` written by hand that no node of the project writes.
    HandWrittenTable,
}

/// A table the project reads and no sources file declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MissingSource.ts")]
pub struct MissingSource {
    pub kind: MissingSourceKind,
    /// The source's name: as the call writes it; for a hand-written table the name
    /// dbt S2 suggests (the one source of that database, else the database's name).
    pub source: String,
    pub table: String,
    /// The table's database; null for an undeclared call, which names none.
    pub database: Option<String>,
    /// The places that read it, at most 20.
    pub read_by: Vec<FileLocation>,
    /// How many places read it in all.
    pub readers: u32,
    /// The sources file it belongs in, project-relative, when one stands out: the file
    /// that declares that source, else the one file with a source of that database.
    pub suggested_file: Option<String>,
    /// How many of its columns dbt S2 knows from the warehouse; they are written too.
    pub known_columns: u32,
}

/// A YAML file of the project with a `sources:` list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "SourceFile.ts")]
pub struct SourceFile {
    /// Project-relative.
    pub file: String,
    /// The names of the sources it declares, in its order.
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MissingSources.ts")]
pub struct MissingSources {
    /// Undeclared calls first, each group by source and table.
    pub items: Vec<MissingSource>,
    pub source_files: Vec<SourceFile>,
    /// Where a new sources file goes when the project has none to add to,
    /// project-relative: `models/sources.yml` under the first folder of models.
    pub new_file: String,
}

/// A table to declare, and the file that declares it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "SourceToAdd.ts")]
pub struct SourceToAdd {
    pub source: String,
    pub table: String,
    /// Written as the source's `database` and `schema` when the source is new; left out
    /// for a call whose database is not known.
    #[serde(default)]
    #[ts(optional)]
    pub database: Option<String>,
    /// Project-relative: a YAML file of the project, or one to create.
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanSourcesParams.ts")]
pub struct PlanSourcesParams {
    pub items: Vec<SourceToAdd>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ConvertToModelParams.ts")]
pub struct ConvertToModelParams {
    /// A model of the project, or scratch SQL (an untitled editor included).
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ConvertToModelResult.ts")]
pub struct ConvertToModelResult {
    pub outcome: PlannedOutcome,
    /// One sentence: what was written as `ref()` and `source()`, or why nothing was.
    pub message: String,
    /// For a model of the project: the edit of its file, as the editor's
    /// `WorkspaceEdit` with the annotation the preview shows. Null for scratch SQL.
    #[ts(type = "unknown")]
    pub edit: Option<serde_json::Value>,
    /// For scratch SQL: the whole text of the model to write. Null for a model.
    pub text: Option<String>,
    /// The places written as `ref()` or `source()`.
    pub replaced: u32,
    /// The tables the file reads that the project does not have, as `database.table`:
    /// they stay as written until a source declares them.
    pub unknown_tables: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModelDocsParams.ts")]
pub struct ModelDocsParams {
    /// A model's or snapshot's template, or a properties file.
    pub text_document: DocumentRef,
    /// In a properties file: the place whose model entry is meant.
    #[serde(default)]
    #[ts(optional)]
    pub position: Option<TextPosition>,
}

/// What the properties file says of a column, against what the model returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DocColumnState.ts")]
pub enum DocColumnState {
    /// Listed, with a description.
    Described,
    /// Listed, without a description.
    Listed,
    /// The model returns it and the properties file does not list it.
    NotInYaml,
    /// The properties file lists it and the model no longer returns it.
    NotReturned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DocColumn.ts")]
pub struct DocColumn {
    pub name: String,
    /// The engine's type when live, else the type dbt S2 infers; null when unknown.
    pub data_type: Option<String>,
    /// As the properties file writes it; for one written with Jinja, as dbt renders it.
    pub description: String,
    pub state: DocColumnState,
    /// The names of its tests, as the properties file writes them (`unique`,
    /// `not_null`, `relationships`).
    pub tests: Vec<String>,
    /// The description is written with Jinja (`{{ doc('x') }}`): it is edited in the
    /// file, not here.
    pub read_only: bool,
}

/// A model, seed, snapshot or source next to the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DocNeighbour.ts")]
pub struct DocNeighbour {
    /// The model's name, or `source_name.table`.
    pub name: String,
    /// model, seed, snapshot or source.
    pub kind: String,
    /// Its file; null for a relation without one.
    pub uri: Option<String>,
}

/// A model as its properties file and its SQL describe it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModelDocs.ts")]
pub struct ModelDocs {
    /// The node's unique id.
    pub node: String,
    pub name: String,
    /// model or snapshot.
    pub kind: String,
    /// table, view, incremental, ephemeral or other.
    pub materialization: String,
    pub tags: Vec<String>,
    /// The template's file.
    pub uri: String,
    /// The entry in the properties file; null when the model has none yet.
    pub entry: Option<FileLocation>,
    /// Where a save writes, project-relative: the file of the entry, or the file an
    /// entry would be written to.
    pub writes_to: String,
    /// A save creates `writes_to`.
    pub creates_file: bool,
    pub description: String,
    /// The model's description is written with Jinja: it is edited in the file.
    pub description_read_only: bool,
    /// What the model returns, in its order, then what only the properties file lists.
    pub columns: Vec<DocColumn>,
    /// The names of the model's own tests, as the properties file writes them.
    pub tests: Vec<String>,
    pub parents: Vec<DocNeighbour>,
    pub children: Vec<DocNeighbour>,
    /// Why descriptions cannot be saved from here (columns in brackets, an anchor);
    /// null when they can.
    pub not_editable: Option<String>,
    /// The SQL on screen changed since the columns were read.
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ColumnDescription.ts")]
pub struct ColumnDescription {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DescribeParams.ts")]
pub struct DescribeParams {
    /// The node's unique id, as [`ModelDocs::node`] gave it.
    pub node: String,
    /// The model's description; left out when it does not change.
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
    /// The columns whose description changes; a column the properties file does not
    /// list yet is added.
    pub columns: Vec<ColumnDescription>,
}
