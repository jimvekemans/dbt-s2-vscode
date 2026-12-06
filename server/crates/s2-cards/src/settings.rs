//! The settings of a model that dbt S2 has words for, each sentence checked against the
//! SingleStore adapter and the rebuild code of the dbt fork.

#[derive(Debug, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    pub kind: SettingKind,
    /// One line of one or two sentences.
    pub says: &'static str,
    pub takes: Takes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    /// Goes into SingleStore's `create table`.
    Table,
    /// How this dbt rebuilds a model.
    Rebuild,
    Dbt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    Columns,
    OneOf(&'static [&'static str]),
    Other,
}

pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "materialized",
        kind: SettingKind::Dbt,
        says: "How dbt builds this model: `table` builds the table anew on every run, `view` saves the query as a view, `incremental` adds to the table it built before, `ephemeral` builds nothing and goes into each model that reads it as a CTE.",
        takes: Takes::OneOf(&["view", "table", "incremental", "ephemeral"]),
    },
    Setting {
        key: "shard_key",
        kind: SettingKind::Table,
        says: "The columns rows are distributed by. A join or GROUP BY on exactly these columns stays on one partition.",
        takes: Takes::Columns,
    },
    Setting {
        key: "sort_key",
        kind: SettingKind::Table,
        says: "The columns a columnstore table is sorted by (`SORT KEY`). With `storage_type: rowstore`, an index on them instead.",
        takes: Takes::Columns,
    },
    Setting {
        key: "primary_key",
        kind: SettingKind::Table,
        says: "The columns of the table's primary key (`PRIMARY KEY`).",
        takes: Takes::Columns,
    },
    Setting {
        key: "unique_table_key",
        kind: SettingKind::Table,
        says: "The columns of a unique key (`UNIQUE KEY`). Without a `shard_key` they are the shard key too, because SingleStore wants a unique key to hold the shard key.",
        takes: Takes::Columns,
    },
    Setting {
        key: "full_refresh_strategy",
        kind: SettingKind::Rebuild,
        says: "How a full rebuild replaces the table. `swap` builds a new table and exchanges the two at the end, so readers never see it empty.",
        takes: Takes::OneOf(&["in_place", "swap"]),
    },
    Setting {
        key: "chunks",
        kind: SettingKind::Rebuild,
        says: "A full rebuild runs in this many parts, each for one slice of the chunk key.",
        takes: Takes::Other,
    },
    Setting {
        key: "chunk_output_by",
        kind: SettingKind::Rebuild,
        says: "The output column a chunked rebuild splits the rows by, when the SQL has no chunk filters. Without it, the `unique_key` when that is one column.",
        takes: Takes::Columns,
    },
    Setting {
        key: "unique_key",
        kind: SettingKind::Dbt,
        says: "The columns an incremental run matches on: with `delete+insert` or `merge`, a new row replaces the row of the table with the same key.",
        takes: Takes::Columns,
    },
    Setting {
        key: "incremental_strategy",
        kind: SettingKind::Dbt,
        says: "How an incremental run writes its new rows: `append` adds them, `delete+insert` first deletes the rows with the same `unique_key`, `merge` updates those rows and needs a `primary_key` or `unique_table_key` on exactly the `unique_key`, `microbatch` replaces one time slice per batch. Without it, `delete+insert` when there is a `unique_key`, else `append`.",
        takes: Takes::OneOf(&["append", "delete+insert", "merge", "microbatch"]),
    },
    Setting {
        key: "charset",
        kind: SettingKind::Table,
        says: "The table's character set, given to `create table` as `CHARACTER SET`.",
        takes: Takes::Other,
    },
    Setting {
        key: "chunk_verification",
        kind: SettingKind::Rebuild,
        says: "How a chunked rebuild checks its chunk filters: `sampled` builds the first chunk's rows again in two halves, `full` builds the whole result again in one chunk more, `off` does not check. A difference fails the model before the swap.",
        takes: Takes::OneOf(&["off", "sampled", "full"]),
    },
    Setting {
        key: "collation",
        kind: SettingKind::Table,
        says: "The table's collation, given to `create table` as `COLLATE`.",
        takes: Takes::Other,
    },
    Setting {
        key: "contract",
        kind: SettingKind::Dbt,
        says: "With `enforced: true`, the build stops when the columns of the SQL differ from the YAML's in name, type or number, and the YAML's constraints go into `create table`.",
        takes: Takes::Other,
    },
    Setting {
        key: "fulltext_key",
        kind: SettingKind::Table,
        says: "The columns of a full-text index (`FULLTEXT`).",
        takes: Takes::Columns,
    },
    Setting {
        key: "grants",
        kind: SettingKind::Dbt,
        says: "Privileges granted after every build, as `{select: ['reporter']}`. A grantee that starts with `ROLE ` is a role.",
        takes: Takes::Other,
    },
    Setting {
        key: "incremental_predicates",
        kind: SettingKind::Dbt,
        says: "Extra SQL conditions for an incremental run. With `delete+insert` and `microbatch` they limit the rows deleted; with `append` and `merge`, the new rows written.",
        takes: Takes::Other,
    },
    Setting {
        key: "on_schema_change",
        kind: SettingKind::Dbt,
        says: "What an incremental run does when the columns of the SQL differ from the table's: `ignore` (the default) writes the table's columns only, `fail` stops, `append_new_columns` adds the new columns, `sync_all_columns` also drops the missing ones and changes types.",
        takes: Takes::OneOf(&[
            "ignore",
            "fail",
            "append_new_columns",
            "sync_all_columns",
        ]),
    },
    Setting {
        key: "reference",
        kind: SettingKind::Table,
        says: "With `true`, a reference table: SingleStore keeps a copy on every node, so it has no shard key.",
        takes: Takes::Other,
    },
    Setting {
        key: "sql_header",
        kind: SettingKind::Dbt,
        says: "SQL put before the `create table` or `create view` statement, such as a `set` for the session.",
        takes: Takes::Other,
    },
    Setting {
        key: "storage_type",
        kind: SettingKind::Table,
        says: "`rowstore` makes a rowstore table. Without it, SingleStore makes the table of its default kind, a columnstore unless the cluster says otherwise.",
        takes: Takes::OneOf(&["columnstore", "rowstore"]),
    },
    Setting {
        key: "enabled",
        kind: SettingKind::Dbt,
        says: "With `false`, dbt leaves this model out of the project.",
        takes: Takes::OneOf(&["true", "false"]),
    },
    Setting {
        key: "tags",
        kind: SettingKind::Dbt,
        says: "Names to select models by: `dbt run --select tag:nightly`.",
        takes: Takes::Other,
    },
    Setting {
        key: "alias",
        kind: SettingKind::Dbt,
        says: "The table's name, instead of the model's. A custom `schema` is still put in front of it.",
        takes: Takes::Other,
    },
    Setting {
        key: "schema",
        kind: SettingKind::Dbt,
        says: "SingleStore has no schemas inside a database: a custom schema is put in front of the table's name, with `_`.",
        takes: Takes::Other,
    },
    Setting {
        key: "database",
        kind: SettingKind::Dbt,
        says: "The database the table is built in, instead of the connection's.",
        takes: Takes::Other,
    },
];

pub fn find_setting(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|setting| setting.key == key)
}
