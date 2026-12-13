//! Why no description is written, one sentence each.

use std::path::PathBuf;

use crate::describe::{MOST_COLUMNS_PER_SAVE, MOST_DESCRIPTION_BYTES};
use crate::refusal::Refusal;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DescribeRefusal {
    #[error(
        "{node} is not a model or snapshot of this project, so there is nothing to \
         describe in it."
    )]
    NotAModel { node: String },
    #[error(
        "{} writes the entry of {model} in braces: change its descriptions there by \
         hand.",
        .file.display()
    )]
    EntryInBraces { file: PathBuf, model: String },
    #[error(
        "{} writes the columns of {model} in brackets or braces: change their \
         descriptions there by hand.",
        .file.display()
    )]
    ColumnsInBrackets { file: PathBuf, model: String },
    #[error(
        "{} uses a YAML anchor or alias in the entry of {model}: change its \
         descriptions there by hand.",
        .file.display()
    )]
    AnchorOrAlias { file: PathBuf, model: String },
    #[error(
        "{} is a link to a file outside the project, and dbt S2 does not write there.",
        .file.display()
    )]
    LinkedOutside { file: PathBuf },
    #[error(
        "{} lists its {section} in brackets: add the entry of {model} there by hand.",
        .file.display()
    )]
    ListInBrackets {
        file: PathBuf,
        section: &'static str,
        model: String,
    },
    #[error(
        "{} exists already and has no list to put the entry of {model} in: add it \
         there by hand.",
        .file.display()
    )]
    FileInTheWay { file: PathBuf, model: String },
    #[error(
        "{column} is not a column of {model}: the model does not return it and its \
         properties file does not list it."
    )]
    UnknownColumn { model: String, column: String },
    #[error("{column} is named twice in what is to be saved.")]
    ColumnNamedTwice { column: String },
    #[error(
        "The description of {what} is written with Jinja or in a form dbt S2 does not \
         rewrite, so it cannot be changed from here: change it in {}.",
        .file.display()
    )]
    ReadOnly { what: String, file: PathBuf },
    #[error(
        "The description of {what} is {bytes} bytes long: a description is at most \
         {MOST_DESCRIPTION_BYTES} bytes."
    )]
    TooLong { what: String, bytes: usize },
    #[error(
        "The description of {what} has a control character: only line feeds and tabs \
         are written."
    )]
    ControlCharacter { what: String },
    #[error(
        "{count} columns are named, and one save writes {MOST_COLUMNS_PER_SAVE} at \
         most."
    )]
    TooManyColumns { count: usize },
    #[error("The column name {name:?} is not one plain line of text.")]
    NotOnePlainLine { name: String },
    #[error(
        "dbt S2 cannot tell where these descriptions go in {}: change them there by \
         hand.",
        .file.display()
    )]
    CannotPlace { file: PathBuf },
}

impl From<DescribeRefusal> for Refusal {
    fn from(refusal: DescribeRefusal) -> Refusal {
        Refusal::Describe(refusal)
    }
}
