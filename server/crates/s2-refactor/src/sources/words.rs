//! The words of sources: the tables found missing, the files and items a plan takes,
//! and the sentences of a refusal.

use std::path::PathBuf;

use s2_sql::TextSpan;

use crate::refusal::Refusal;

/// A place that reads a table: the call or the name, in the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPlace {
    pub file: PathBuf,
    pub span: TextSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingKind {
    /// A `source('a', 'b')` call that no YAML declares.
    UndeclaredCall,
    /// A `database.table` written by hand that no node of the project writes.
    HandWrittenTable,
}

/// A table the project reads and no sources file declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingSource {
    pub kind: MissingKind,
    /// As the call writes it; for a hand-written table the name dbt S2 suggests: the one
    /// source of that database, else the database's name.
    pub source: String,
    pub table: String,
    /// `None` for a call, which names no database.
    pub database: Option<String>,
    /// Every place that reads it, by file and place.
    pub read_by: Vec<ReadPlace>,
    /// Project-relative: the file that declares that source, else the one file with a
    /// source of that database.
    pub suggested_file: Option<PathBuf>,
    /// How many of its columns the warehouse gave.
    pub known_columns: usize,
}

/// A YAML file of the project, in a folder of models, with a `sources:` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub file: PathBuf,
    /// The names of the sources it declares, in its order.
    pub sources: Vec<String>,
}

/// A table to declare, and the file that declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceToAdd {
    pub source: String,
    pub table: String,
    /// Written as the source's `database` and `schema` when the source is new; `None`
    /// when it is not known.
    pub database: Option<String>,
    /// Project-relative: a YAML file in a folder of models, or one to create.
    pub file: PathBuf,
}

/// The name a source, a table or a database was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameOf {
    Source,
    Table,
    Database,
}

impl std::fmt::Display for NameOf {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            NameOf::Source => "source",
            NameOf::Table => "table",
            NameOf::Database => "database",
        })
    }
}

/// Why no source is declared.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourcesRefusal {
    #[error("{} lists its sources in brackets: add the table there by hand.", .file.display())]
    SourcesInBrackets { file: PathBuf },
    #[error(
        "{} writes the source {name} in brackets: add the table there by hand.",
        .file.display()
    )]
    SourceInBrackets { file: PathBuf, name: String },
    #[error(
        "{} lists the tables of {name} in brackets: add the table there by hand.",
        .file.display()
    )]
    TablesInBrackets { file: PathBuf, name: String },
    #[error(
        "{} uses a YAML anchor or alias in its sources: add the table there by hand.",
        .file.display()
    )]
    AnchorOrAlias { file: PathBuf },
    #[error("{} is not in a folder of models, where sources are declared.", .file.display())]
    OutsideModels { file: PathBuf },
    #[error("{} is not a YAML file: sources are declared in .yml or .yaml files.", .file.display())]
    NotYaml { file: PathBuf },
    #[error("{} cannot be read as text.", .file.display())]
    Unreadable { file: PathBuf },
    #[error(
        "{} is a link to a file outside the project, and dbt S2 does not write there.",
        .file.display()
    )]
    LinkedOutside { file: PathBuf },
    #[error("{source_name}.{table} is declared already in {}.", .file.display())]
    AlreadyDeclared {
        source_name: String,
        table: String,
        file: PathBuf,
    },
    #[error("The {what} name {name:?} is not one plain line of text.")]
    NotOnePlainLine { what: NameOf, name: String },
}

impl From<SourcesRefusal> for Refusal {
    fn from(refusal: SourcesRefusal) -> Refusal {
        Refusal::Sources(refusal)
    }
}
