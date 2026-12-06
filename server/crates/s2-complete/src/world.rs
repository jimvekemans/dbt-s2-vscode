//! What the project knows, as completion is told it.

use s2_catalog::{DatabaseName, RelationKey, SchemaLookup};
use s2_lineage::{BaseColumn, InjectedModel};

use crate::usage::UsageCounts;

/// The project, the file being edited and the catalogue of functions.
pub struct World<'w> {
    /// Which relations exist and their columns, with types where known.
    pub schemas: &'w dyn SchemaLookup,
    /// For one-part names.
    pub default_database: DatabaseName,
    pub file: FileKind,
    pub models: &'w [ModelInfo],
    /// Models saved a moment ago that the project has not read yet.
    pub unread_models: &'w [ModelInfo],
    pub sources: &'w [SourceInfo],
    pub macros: &'w [MacroInfo],
    pub variables: &'w [ProjectVariable],
    /// Counted over the project as last analysed.
    pub usage: &'w UsageCounts,
    pub functions: &'w dyn FunctionCatalogue,
    /// Ephemeral models, read as CTEs.
    pub injected_models: &'w [InjectedModel],
}

/// What the file being edited is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileKind {
    /// A model builds its own relation; `ref` and `source` are written as Jinja.
    Model { name: String, relation: RelationKey },
    /// SQL that is only run: tables are written by name.
    Scratch,
    /// A file of macros.
    Macros,
}

/// What `ref` can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    Model,
    Seed,
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub name: String,
    pub kind: ModelKind,
    pub relation: RelationKey,
    /// `view`, `table`, `incremental`, `ephemeral`, …
    pub materialized: String,
    /// The columns named in `shard_key`, `sort_key`, `primary_key`, `unique_key` and
    /// `unique_table_key`.
    pub key_columns: Vec<String>,
    /// From the project folder, e.g. `models/raw_vault/sat_order.sql`.
    pub file: String,
    /// In the order the model returns them; empty when not known.
    pub columns: Vec<ModelColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelColumn {
    pub name: String,
    pub data_type: Option<String>,
    /// The column it copies unchanged, if it copies one.
    pub copies: Option<BaseColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    pub source: String,
    pub table: String,
    pub relation: RelationKey,
    pub columns: DeclaredColumns,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclaredColumns {
    Declared(Vec<String>),
    NotDeclared,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroInfo {
    pub name: String,
    pub parameters: Vec<String>,
    pub home: MacroHome,
    pub kind: MacroKind,
    /// The comment just above the macro, without its delimiters.
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroHome {
    /// A file of this project, from the project folder.
    File(String),
    /// A package, by its name; `dbt` for what dbt itself defines.
    Package(String),
}

/// Macros that dbt calls itself are never offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroKind {
    Macro,
    Materialization,
    Test,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectVariable {
    pub name: String,
    /// As written in `dbt_project.yml`.
    pub value: String,
}

/// SQL functions, with the texts a user reads about them.
pub trait FunctionCatalogue {
    /// The catalogue's own spelling of `name`, found without case.
    fn find_function(&self, name: &str) -> Option<&str>;
    /// Every function, any order.
    fn list_functions(&self) -> Vec<&str>;
    /// `date_format(date, format)`.
    fn describe_signature(&self, name: &str) -> String;
    /// What choosing it inserts, with `$1` places: `count($1)`.
    fn prepare_snippet(&self, name: &str) -> String;
    /// The grey text in a list: `aggregate function`.
    fn describe_kind(&self, name: &str) -> String;
    /// The parameters as the signature shows them, `…` for any number more.
    fn list_parameters(&self, name: &str) -> Vec<String>;
    /// One sentence on what it does.
    fn describe_purpose(&self, name: &str) -> Option<String>;
}

impl World<'_> {
    pub(crate) fn edited_model(&self) -> Option<&str> {
        match &self.file {
            FileKind::Model { name, .. } => Some(name),
            _ => None,
        }
    }

    pub(crate) fn edited_relation(&self) -> Option<&RelationKey> {
        match &self.file {
            FileKind::Model { relation, .. } => Some(relation),
            _ => None,
        }
    }

    pub(crate) fn list_models(&self) -> impl Iterator<Item = &ModelInfo> {
        self.models.iter().chain(self.unread_models)
    }

    pub(crate) fn find_model(&self, name: &str) -> Option<&ModelInfo> {
        self.list_models()
            .find(|model| model.name == name)
            .or_else(|| {
                self.list_models()
                    .find(|model| model.name.eq_ignore_ascii_case(name))
            })
    }

    pub(crate) fn find_model_of(&self, relation: &RelationKey) -> Option<&ModelInfo> {
        self.list_models()
            .find(|model| same_relation(&model.relation, relation))
    }

    pub(crate) fn find_source_of(&self, relation: &RelationKey) -> Option<&SourceInfo> {
        self.sources
            .iter()
            .find(|source| same_relation(&source.relation, relation))
    }
}

pub(crate) fn same_relation(left: &RelationKey, right: &RelationKey) -> bool {
    left.database.eq_ignore_ascii_case(&right.database)
        && left.table.eq_ignore_ascii_case(&right.table)
}
