//! The fixed texts of the lists: keyword forms, `config` keys, the reasons a list is
//! empty.

/// A keyword as offered: the word the parser is asked about, the label, what is
/// inserted, and whether an expression may start with it.
pub(crate) struct KeywordForm {
    pub gate: &'static str,
    pub label: &'static str,
    pub insert: &'static str,
    pub role: KeywordRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeywordRole {
    /// Continues the statement: a clause, a join, an operator.
    Continues,
    /// Starts an expression; offered where an expression is written.
    StartsExpression,
    /// `group by all`.
    GroupsAll,
    /// Inside `over (…)` or a WINDOW clause.
    Window,
}

const fn form(gate: &'static str, label: &'static str) -> KeywordForm {
    KeywordForm {
        gate,
        label,
        insert: label,
        role: KeywordRole::Continues,
    }
}

const fn window(gate: &'static str, label: &'static str) -> KeywordForm {
    KeywordForm {
        gate,
        label,
        insert: label,
        role: KeywordRole::Window,
    }
}

const fn starts(
    gate: &'static str,
    label: &'static str,
    insert: &'static str,
) -> KeywordForm {
    KeywordForm {
        gate,
        label,
        insert,
        role: KeywordRole::StartsExpression,
    }
}

/// In this order; after a FROM item the order is the golden `after-from`.
pub(crate) const KEYWORD_FORMS: &[KeywordForm] = &[
    form("from", "from"),
    form("on", "on"),
    form("using", "using"),
    form("asc", "asc"),
    form("desc", "desc"),
    form("where", "where"),
    form("group", "group by"),
    form("order", "order by"),
    form("limit", "limit"),
    form("join", "join"),
    form("left", "left join"),
    form("inner", "inner join"),
    form("cross", "cross join"),
    form("right", "right join"),
    form("full", "full outer join"),
    form("having", "having"),
    form("union", "union all"),
    form("union", "union"),
    form("when", "when"),
    form("then", "then"),
    form("else", "else"),
    form("end", "end"),
    form("and", "and"),
    form("or", "or"),
    form("is", "is"),
    form("in", "in"),
    form("between", "between"),
    form("like", "like"),
    form("over", "over"),
    window("partition", "partition by"),
    window("rows", "rows"),
    window("range", "range"),
    form("select", "select"),
    KeywordForm {
        gate: "all",
        label: "all",
        insert: "all",
        role: KeywordRole::GroupsAll,
    },
    starts("case", "case", "case when $1 then $2 end"),
    starts("cast", "cast", "cast($1 as $2)"),
    starts("distinct", "distinct", "distinct"),
    starts("exists", "exists", "exists ($1)"),
    // A literal reads as a name too: offered where `null` is.
    starts("null", "false", "false"),
    starts("interval", "interval", "interval"),
    starts("not", "not", "not"),
    starts("null", "null", "null"),
    starts("null", "true", "true"),
];

/// After choosing these the next list opens by itself.
pub(crate) const OPENS_NEXT_LIST: &[&str] = &[
    "from",
    "join",
    "left join",
    "inner join",
    "cross join",
    "right join",
    "full outer join",
    "on",
    "group by",
    "order by",
    "partition by",
];

/// A `config(…)` key: grey text, what is inserted, what it takes, its values.
pub(crate) struct ConfigKey {
    pub key: &'static str,
    pub grey: &'static str,
    pub insert: &'static str,
    pub takes: SettingTakes,
    pub values: &'static [&'static str],
}

/// What a setting is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingTakes {
    Value,
    /// One column, in quotes.
    Column,
    /// A list of columns, in brackets.
    Columns,
}

const fn key(
    key: &'static str,
    grey: &'static str,
    insert: &'static str,
    values: &'static [&'static str],
) -> ConfigKey {
    ConfigKey {
        key,
        grey,
        insert,
        takes: SettingTakes::Value,
        values,
    }
}

const fn columns(
    key: &'static str,
    grey: &'static str,
    insert: &'static str,
) -> ConfigKey {
    ConfigKey {
        key,
        grey,
        insert,
        takes: SettingTakes::Columns,
        values: &[],
    }
}

/// How it is built, the table on SingleStore, how it is rebuilt, incremental runs;
/// then the rest by name. Each is read by the SingleStore adapter of the fork.
pub(crate) const CONFIG_KEYS: &[ConfigKey] = &[
    key(
        "materialized",
        "view, table, incremental, ephemeral",
        "materialized='$1'",
        &["view", "table", "incremental", "ephemeral"],
    ),
    columns(
        "shard_key",
        "columns rows are distributed by",
        "shard_key=[$1]",
    ),
    columns(
        "sort_key",
        "columns the columnstore is sorted by",
        "sort_key=[$1]",
    ),
    columns(
        "primary_key",
        "columns of the primary key",
        "primary_key=[$1]",
    ),
    columns(
        "unique_table_key",
        "columns of a unique key",
        "unique_table_key=[$1]",
    ),
    key(
        "full_refresh_strategy",
        "how a full rebuild replaces the table",
        "full_refresh_strategy='$1'",
        &["in_place", "swap"],
    ),
    key("chunks", "rebuild in this many parts", "chunks=$1", &[]),
    ConfigKey {
        key: "chunk_output_by",
        grey: "column that splits the result",
        insert: "chunk_output_by='$1'",
        takes: SettingTakes::Column,
        values: &[],
    },
    columns(
        "unique_key",
        "columns an incremental run matches on",
        "unique_key=[$1]",
    ),
    key(
        "incremental_strategy",
        "how an incremental run writes",
        "incremental_strategy='$1'",
        &["append", "delete+insert", "merge", "microbatch"],
    ),
    key("charset", "character set", "charset='$1'", &[]),
    key(
        "chunk_verification",
        "how chunks are checked",
        "chunk_verification='$1'",
        &["off", "sampled", "full"],
    ),
    key("collation", "collation of text", "collation='$1'", &[]),
    key(
        "contract",
        "enforced columns and types",
        "contract={'enforced': $1}",
        &[],
    ),
    columns(
        "fulltext_key",
        "columns of the full-text index",
        "fulltext_key=[$1]",
    ),
    key("grants", "who may read it", "grants={'select': [$1]}", &[]),
    key(
        "incremental_predicates",
        "extra merge conditions",
        "incremental_predicates=[$1]",
        &[],
    ),
    key(
        "on_schema_change",
        "what to do when columns change",
        "on_schema_change='$1'",
        &["ignore", "fail", "append_new_columns", "sync_all_columns"],
    ),
    key(
        "reference",
        "copied to every node",
        "reference=$1",
        &["true", "false"],
    ),
    key(
        "sql_header",
        "SQL run before the model",
        "sql_header='$1'",
        &[],
    ),
    key(
        "storage_type",
        "columnstore or rowstore",
        "storage_type='$1'",
        &["columnstore", "rowstore"],
    ),
];

/// What dbt gives every model, after `ref`, `source` and the project's macros.
pub(crate) struct Builtin {
    pub label: &'static str,
    pub grey: &'static str,
    pub insert: &'static str,
}

pub(crate) const DBT_BUILTINS: &[Builtin] = &[
    Builtin {
        label: "config",
        grey: "settings of this model",
        insert: "config($1)",
    },
    Builtin {
        label: "var",
        grey: "project variable",
        insert: "var('$1')",
    },
    Builtin {
        label: "is_incremental()",
        grey: "true on an incremental run",
        insert: "is_incremental()",
    },
    Builtin {
        label: "this",
        grey: "the table this model builds",
        insert: "this",
    },
    Builtin {
        label: "target",
        grey: "the connection in use",
        insert: "target",
    },
    Builtin {
        label: "env_var",
        grey: "environment variable",
        insert: "env_var('$1')",
    },
];

/// Names dbt gives that are not macros of the project.
pub(crate) const BUILTIN_NAMES: &[&str] = &[
    "ref",
    "source",
    "config",
    "var",
    "is_incremental",
    "this",
    "target",
    "env_var",
];

/// The tags that open a block, or stand alone: label, grey text, what is inserted.
pub(crate) const OPENING_TAGS: &[(&str, &str, &str)] = &[
    ("if", "condition", "if $1"),
    ("for", "loop", "for $1 in $2"),
    ("set", "variable", "set $1 = $2"),
    ("do", "a call without output", "do $1"),
    ("macro", "new macro", "macro $1($2)"),
    ("call", "a call with a body", "call $1"),
    ("filter", "a filter over a block", "filter $1"),
    ("raw", "text Jinja leaves alone", "raw"),
];

pub(crate) const ANOTHER_CONDITION: &str = "another condition";
pub(crate) const NO_CONDITION_HOLDS: &str = "when no condition holds";
pub(crate) const NO_ROWS: &str = "when the loop runs no time";

pub(crate) fn describe_closing_tag(word: &str, line: usize) -> String {
    format!("closes the {word} on line {line}")
}

pub(crate) const KEY_COLUMN_ENDINGS: &[&str] = &["_hkey", "_key", "_id", "_bk"];

pub(crate) const NOTHING_IN_TEXT: &str =
    "Nothing is offered inside a string, a comment or a number.";
pub(crate) const NEW_NAME: &str = "A new name is written here.";
pub(crate) const NUMBER_HERE: &str = "A number is written here.";
pub(crate) const NOTHING_FOLLOWS: &str =
    "The statement cannot continue with a word here.";
pub(crate) const NOT_UNDERSTOOD: &str =
    "The statement around the cursor cannot be read yet.";
pub(crate) const JINJA_ARGUMENT: &str = "Any value can be written here.";
pub(crate) const NOT_IN_A_MODEL: &str = "Only a model has settings.";
pub(crate) const NOTHING_IN_TAG: &str = "Nothing is offered at this place of the tag.";
pub(crate) const NO_MODELS: &str = "The project has no other model.";
pub(crate) const NO_SOURCES: &str = "The project declares no source.";
pub(crate) const NO_VARIABLES: &str = "The project has no variables.";
pub(crate) const EVERY_KEY_WRITTEN: &str = "Every setting is written already.";
pub(crate) const NOT_A_COLUMN_LIST: &str = "This is not the column list of a model.";

pub(crate) fn describe_no_source(source: &str) -> String {
    format!("There is no source {source}.")
}

pub(crate) fn describe_unknown_qualifier(written: &str) -> String {
    format!("Nothing named {written} can be read here.")
}

pub(crate) fn describe_unknown_columns(name: &str) -> String {
    format!("The columns of {name} are not known yet.")
}

pub(crate) fn describe_all_listed(model: &str) -> String {
    format!("Every column of {model} is listed.")
}

pub(crate) fn describe_no_such_model(model: &str) -> String {
    format!("There is no model {model}.")
}

pub(crate) fn count_columns(count: usize) -> String {
    match count {
        1 => "1 column".to_string(),
        count => format!("{count} columns"),
    }
}

pub(crate) fn count_tables(count: usize) -> String {
    match count {
        1 => "1 table".to_string(),
        count => format!("{count} tables"),
    }
}

pub(crate) fn describe_join_use(models: usize) -> String {
    match models {
        1 => "join used in 1 other model".to_string(),
        models => format!("join used in {models} other models"),
    }
}

pub(crate) const NOT_ALL_KNOWN: &str = "columns not all known";

pub(crate) fn describe_readers(models: usize) -> String {
    match models {
        1 => "read by 1 model".to_string(),
        models => format!("read by {models} models"),
    }
}

pub(crate) const SAME_KEY_COLUMN: &str = "same key column in both";
pub(crate) const NOT_AGGREGATED: &str = "every column that is not aggregated";
pub(crate) const EVERY_COLUMN: &str = "every column, also future ones";

pub(crate) fn describe_all_columns(count: usize, input: &str) -> String {
    format!("all {count} columns of {input}")
}
