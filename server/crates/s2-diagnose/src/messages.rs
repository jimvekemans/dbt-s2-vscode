//! The texts, in one place (goldens: `fixtures/edit/goldens/errors.md`).

/// The status bar tooltip of a file while a Jinja error stands.
pub const SQL_WAITS_FOR_JINJA: &str =
    "SQL checks wait until the Jinja of this file is complete.";

/// Up to this many columns are listed after "Its columns:".
pub(crate) const LISTED_COLUMNS: usize = 8;

/// `` `a` ``, `` `a` and `b` ``, `` `a`, `b` and `c` ``.
pub(crate) fn join_names(names: &[&str], last_word: &str) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} {last_word} {last}", rest.join(", ")),
    }
}

pub(crate) fn input_has_no_column(input: &str, column: &str) -> String {
    format!("`{input}` has no column `{column}`.")
}

pub(crate) fn no_input_has_column(column: &str) -> String {
    format!("No input of this select has a column `{column}`.")
}

pub(crate) fn did_you_mean(near: &str) -> String {
    format!(" Did you mean `{near}`?")
}

pub(crate) fn did_you_mean_from(near: &str, holders: &[&str]) -> String {
    format!(
        " Did you mean `{near}`, from {}?",
        join_names(holders, "or")
    )
}

pub(crate) fn its_columns(columns: &[&str]) -> String {
    let quoted: Vec<String> = columns.iter().map(|name| format!("`{name}`")).collect();
    format!(" Its columns: {}.", quoted.join(", "))
}

pub(crate) fn change_to(name: &str) -> String {
    format!("Change to `{name}`")
}

pub(crate) fn ambiguous_column(column: &str, holders: &[&str]) -> String {
    format!(
        "`{column}` is a column of {}. Say which one.",
        join_names(holders, "and")
    )
}

pub(crate) fn qualify_as(qualified: &str) -> String {
    format!("Qualify as `{qualified}`")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NearKind {
    Cte,
    Model,
    Source,
}

pub(crate) fn unknown_table_near(written: &str, kind: NearKind, near: &str) -> String {
    let kind = match kind {
        NearKind::Cte => "CTE",
        NearKind::Model => "model",
        NearKind::Source => "source",
    };
    format!(
        "There is no CTE, model or source named `{written}` here. Did you mean the {kind} `{near}`?"
    )
}

pub(crate) fn unknown_table(written: &str) -> String {
    format!(
        "`{written}` is no CTE, model or source of this project, so dbt does not know this model reads it."
    )
}

pub(crate) fn not_a_ref(written: &str, model: &str) -> String {
    format!(
        "`{written}` is a model of this project. Read it through `{}`, or dbt will not build it first.",
        ref_call(model)
    )
}

pub(crate) const WRAP_IN_REF: &str = "Wrap in ref()";

pub(crate) fn ref_call(model: &str) -> String {
    format!("{{{{ ref('{model}') }}}}")
}

pub(crate) fn source_call(source: &str, table: &str) -> String {
    format!("{{{{ source('{source}', '{table}') }}}}")
}
