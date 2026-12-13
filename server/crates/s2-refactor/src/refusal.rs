//! Why nothing is changed, one sentence each.

use std::path::PathBuf;

/// A place in a file, 1-based, the column counted in characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLine {
    pub file: PathBuf,
    pub line: u64,
    pub column: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotAName {
        new: String,
    },
    ReservedWord {
        new: String,
    },
    SameName {
        name: String,
    },
    ColumnExists {
        model: String,
        column: String,
    },
    CteExists {
        new: String,
    },
    AliasExists {
        new: String,
    },
    NoName,
    Function {
        name: String,
    },
    Package {
        name: String,
        package: String,
    },
    ComesWithDbt {
        name: String,
    },
    Seed {
        seed: String,
        column: String,
        file: PathBuf,
    },
    FileError {
        file: PathBuf,
        line: u64,
    },
    ColumnsNotDeclared {
        model: String,
        relation: String,
    },
    Unsaved {
        file: PathBuf,
    },
    /// A name that stands where it is would read something else after the rename.
    Captured {
        name: String,
        at: FileLine,
        other: String,
    },
    /// A name that stands where it is could be a column of either of two inputs.
    Ambiguous {
        name: String,
        at: FileLine,
        holders: Vec<String>,
    },
    /// A rename that gives a column the name of another that the model returns.
    TwoColumnsNamed {
        model: String,
        name: String,
        at: FileLine,
    },
    /// A `*` over a join with `using`, which returns the column once.
    UsingUnderStar {
        model: String,
        name: String,
        at: FileLine,
    },
    /// A CTE that a macro writes, not the file.
    CteWrittenByMacro {
        cte: String,
        call: String,
        line: u64,
    },
    ModelExists {
        new: String,
    },
    MacroExists {
        new: String,
    },
    SeedExists {
        new: String,
    },
    /// A file the change would rename onto.
    FileExists {
        file: PathBuf,
    },
    /// The model does not render after the edits.
    NotRendered {
        file: PathBuf,
        message: String,
    },
    /// The edits do not give what the model gave before.
    NotWhatItWas {
        model: String,
        at: FileLine,
    },
    /// A name that would read no column of what the select reads.
    NotAColumnOfAnything {
        name: String,
        at: FileLine,
    },
    /// YAML or `config()` that would list a column the model does not return.
    NamesNoColumn {
        name: String,
        model: String,
        at: FileLine,
    },
    /// The `*` that returns the column to rename cannot be written out.
    StarToWrite {
        name: String,
        at: FileLine,
        /// The sentence that says why its columns are not all known.
        why: String,
    },
    /// An item with no `as` that reads the renamed column, and no `as` can be appended
    /// to: its column is named by its own text, which the rename changes.
    ItemWithoutAs {
        at: FileLine,
    },
    /// A `*` over relations whose columns are not all known.
    StarGuess {
        relation: String,
    },
    /// A `*` over a relation whose columns are known, but not in the table's order.
    StarOrderUnknown {
        relation: String,
    },
    /// A change other than a rename, on a model with an error.
    ChangeFileError {
        file: PathBuf,
        line: u64,
    },
    /// A change other than a rename that does not give what the model gave before.
    NotTheSameAfterChange {
        model: String,
        at: FileLine,
    },
    NothingToDo {
        what: String,
    },
    /// A procedure or function whose statement does not read as SQL.
    RoutineFileError {
        file: PathBuf,
        line: u64,
    },
    /// The routine has a parameter or a variable of that name.
    NameTaken {
        routine: String,
        new: String,
    },
    /// A name that may be the thing renamed or a column of a table of its query.
    NameOrColumn {
        name: String,
        at: FileLine,
        /// The thing, as the sentence names it: `the parameter n of trim_audit`.
        what: String,
        holders: Vec<String>,
    },
    /// A name inside a text, which dynamic SQL may read.
    NameInText {
        name: String,
        at: FileLine,
    },
    NameInQuotes {
        name: String,
        at: FileLine,
    },
    /// A name inside an item of an `ECHO` that the caller reads by the text of the item.
    ReturnedByText {
        name: String,
        at: FileLine,
    },
    /// A name that a select list gives to a column, without `AS`.
    NameAsColumn {
        name: String,
        at: FileLine,
    },
    RoutineExists {
        new: String,
    },
    /// A file that is no procedure file calls the routine.
    CalledElsewhere {
        name: String,
        at: FileLine,
    },
    /// No source is declared.
    Sources(crate::sources::SourcesRefusal),
    /// The file is not made a model.
    Convert(crate::convert::ConvertRefusal),
    /// No description is written.
    Describe(crate::describe::DescribeRefusal),
}

pub fn describe_refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::NotAName { new } => format!(
            "`{new}` is not a name dbt S2 writes: use letters, digits and _, and do not \
             start with a digit."
        ),
        Refusal::ReservedWord { new } => {
            format!("`{new}` is a reserved word of SingleStore.")
        }
        Refusal::SameName { name } => format!("`{name}` is its name already."),
        Refusal::ColumnExists { model, column } => {
            format!("{model} already has a column {column}.")
        }
        Refusal::CteExists { new } => {
            format!("This statement already has a CTE {new}.")
        }
        Refusal::AliasExists { new } => {
            format!("{new} already names a table in this select.")
        }
        Refusal::NoName => "There is no name here to rename.".to_string(),
        Refusal::Function { name } => format!("{name} is a function of SingleStore."),
        Refusal::Package { name, package } => format!(
            "{name} belongs to the package {package}: only what this project defines is \
             renamed."
        ),
        Refusal::ComesWithDbt { name } => format!("{name} comes with dbt."),
        Refusal::Seed { seed, column, file } => format!(
            "{seed}.{column} is named by the first line of {}. Change it there.",
            file.display()
        ),
        Refusal::FileError { file, line } => format!(
            "{} has an error on line {line}. Fix it first: a rename is only proven on \
             models that are read without one.",
            file.display()
        ),
        Refusal::ColumnsNotDeclared { model, relation } => format!(
            "{model} reads {relation}, whose columns are not declared: which names are \
             this column cannot be told."
        ),
        Refusal::Unsaved { file } => format!(
            "{} has changes that are not saved. A rename that leaves the file reads the \
             saved project.",
            file.display()
        ),
        Refusal::Captured { name, at, other } => format!(
            "After the rename, {name} at {}:{}:{} would read {other} instead.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::Ambiguous { name, at, holders } => format!(
            "After the rename, {name} at {}:{}:{} could be a column of {}.",
            at.file.display(),
            at.line,
            at.column,
            holders.join(" or of ")
        ),
        Refusal::TwoColumnsNamed { model, name, at } => format!(
            "After the rename, {model} would return two columns named {name}, the second at \
             {}:{}:{}.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::UsingUnderStar { model, name, at } => format!(
            "{model} returns {name} once through a * over the join using ({name}) at \
             {}:{}:{}: after the rename the join needs on, and {model} would return two \
             columns.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::CteWrittenByMacro { cte, call, line } => format!(
            "The CTE {cte} is written by {call} on line {line}, not in this file."
        ),
        Refusal::ModelExists { new } => format!("There is a model {new} already."),
        Refusal::MacroExists { new } => format!("There is a macro {new} already."),
        Refusal::SeedExists { new } => format!("There is a seed {new} already."),
        Refusal::FileExists { file } => format!("{} exists already.", file.display()),
        Refusal::NotRendered { file, message } => format!(
            "After the edits {} does not render: {message}",
            file.display()
        ),
        Refusal::NotWhatItWas { model, at } => format!(
            "After the rename, {model} would not return what it returned before, at \
             {}:{}:{}.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::NotAColumnOfAnything { name, at } => format!(
            "After the rename, {name} at {}:{}:{} would not be a column of anything the \
             select reads.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::NamesNoColumn { name, model, at } => format!(
            "After the rename, {name} at {}:{}:{} would name a column that {model} does \
             not return.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::StarToWrite { name, at, why } => format!(
            "The * at {}:{}:{} has to be written out to rename {name}. {why}",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::ItemWithoutAs { at } => format!(
            "The item at {}:{}:{} returns a column named by its own text, which the rename \
             changes, and no AS can be added there: write AS on it first.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::StarGuess { relation } => {
            format!("{relation} declares no columns: the list would be a guess.")
        }
        Refusal::StarOrderUnknown { relation } => format!(
            "{relation} declares its columns in YAML, and that order need not be the \
             table's: the list could be in the wrong order."
        ),
        Refusal::ChangeFileError { file, line } => format!(
            "{} has an error on line {line}. Fix it first: a change is only proven on \
             models that are read without one.",
            file.display()
        ),
        Refusal::NotTheSameAfterChange { model, at } => format!(
            "After the change, {model} would not return what it returned before, at \
             {}:{}:{}.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::NothingToDo { what } => what.clone(),
        Refusal::RoutineFileError { .. }
        | Refusal::NameTaken { .. }
        | Refusal::NameOrColumn { .. }
        | Refusal::RoutineExists { .. }
        | Refusal::CalledElsewhere { .. } => describe_routine_refusal(refusal),
        Refusal::NameInText { .. }
        | Refusal::NameInQuotes { .. }
        | Refusal::ReturnedByText { .. }
        | Refusal::NameAsColumn { .. } => describe_word_refusal(refusal),
        Refusal::Sources(refusal) => refusal.to_string(),
        Refusal::Convert(refusal) => refusal.to_string(),
        Refusal::Describe(refusal) => refusal.to_string(),
    }
}

/// The refusals of the rename of a procedure or function, and of what it is called by.
fn describe_routine_refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::RoutineFileError { file, line } => format!(
            "{} has an error on line {line}. Fix it first: a rename is only proven on a \
             procedure or function that is read without one.",
            file.display()
        ),
        Refusal::NameTaken { routine, new } => {
            format!("{routine} already has a parameter or variable {new}.")
        }
        Refusal::NameOrColumn {
            name,
            at,
            what,
            holders,
        } => format!(
            "{name} at {}:{}:{} could be {what} or a column of {}: a rename cannot tell \
             which.",
            at.file.display(),
            at.line,
            at.column,
            holders.join(" or of ")
        ),
        Refusal::RoutineExists { new } => {
            format!("There is a procedure or function {new} already.")
        }
        Refusal::CalledElsewhere { name, at } => format!(
            "{name} is also called in {}:{}:{}, which is no procedure file: a rename \
             changes procedure files only. Write the new name there first, then rename.",
            at.file.display(),
            at.line,
            at.column
        ),
        // `describe_refusal` sends only the variants above here. A build for tests stops on
        // another; the server a person runs says what it has, and does not end.
        other => {
            debug_assert!(false, "{other:?} is no refusal of a routine");
            format!("{other:?}")
        }
    }
}

/// The refusals of a name that stands in a routine's text where a rename cannot follow.
fn describe_word_refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::NameInText { name, at } => format!(
            "{name} is written inside a text at {}:{}:{}: a rename does not follow SQL that \
             is built from a text. Change that text by hand first.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::NameInQuotes { name, at } => format!(
            "{name} is written in quotes at {}:{}:{}, where a rename does not change it. \
             Write it without quotes first.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::ReturnedByText { name, at } => format!(
            "{name} at {}:{}:{} is part of a column that ECHO returns under the text of its \
             item: write a name for the column with AS first.",
            at.file.display(),
            at.line,
            at.column
        ),
        Refusal::NameAsColumn { name, at } => format!(
            "{name} at {}:{}:{} names a column that a query returns without AS: write AS \
             before it first.",
            at.file.display(),
            at.line,
            at.column
        ),
        // `describe_refusal` sends only the variants above here. A build for tests stops on
        // another; the server a person runs says what it has, and does not end.
        other => {
            debug_assert!(false, "{other:?} is no refusal of a word of a routine");
            format!("{other:?}")
        }
    }
}
