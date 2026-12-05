//! Every text a finding says. `fixtures/lint/goldens/messages.md` is their spec.

/// A list of column names as a setting shows it: `a, b`.
pub(crate) fn list_columns(columns: &[String]) -> String {
    columns.join(", ")
}

pub(crate) fn chunk_join(
    right: &str,
    right_key: &str,
    left: &str,
    left_key: &str,
) -> String {
    format!(
        "`{right}` is chunk-filtered on {right_key} and `{left}` on {left_key}, but this \
         join does not match those two columns. Rows that belong together can land in \
         different chunks: a chunked rebuild then misses the match."
    )
}

pub(crate) fn chunk_join_second_filter(
    keys: &str,
    through: &str,
    filter: &str,
) -> String {
    format!(
        "These rows are already chunk-filtered on {keys} (through `{through}`). This \
         second filter on `{filter}` keeps only the rows whose two keys land in the same \
         chunk."
    )
}

pub(crate) fn chunk_repeat_join(kept: &str, join: &str) -> String {
    format!(
        "`{kept}` is read in full by every chunk, and this {join} keeps all its rows: the \
         ones without a match in the chunk come back from every chunk."
    )
}

pub(crate) fn chunk_repeat_part(operator: &str) -> String {
    format!(
        "This part of the {operator} reads no chunk-filtered input: every chunk returns \
         its rows again."
    )
}

pub(crate) fn chunk_repeat_model(model: &str, chunks: i64) -> String {
    format!(
        "No chunk filter decides which rows `{model}` returns: every chunk returns all of \
         them, so the rebuilt table holds each row {chunks} times."
    )
}

pub(crate) fn chunk_group(keys: &str) -> String {
    format!(
        "This GROUP BY leaves out the chunk key ({keys}): rows of one group can sit in \
         different chunks, and each chunk returns its own part of the group."
    )
}

pub(crate) fn chunk_group_whole() -> String {
    "This aggregate has no GROUP BY, so every chunk returns its own total.".to_string()
}

pub(crate) fn chunk_group_distinct(keys: &str) -> String {
    format!(
        "This DISTINCT leaves out the chunk key ({keys}): the same row can come back from \
         several chunks."
    )
}

pub(crate) fn chunk_group_union(keys: &str) -> String {
    format!(
        "This UNION removes duplicates inside one chunk only: its columns leave out the \
         chunk key ({keys}), so the same row can come back from several chunks."
    )
}

pub(crate) fn chunk_window(keys: &str) -> String {
    format!(
        "This window is not partitioned by the chunk key ({keys}): it only sees the rows \
         of one chunk at a time."
    )
}

pub(crate) fn chunk_window_unpartitioned() -> String {
    "This window has no PARTITION BY: in a chunked rebuild it only sees the rows of one \
     chunk at a time."
        .to_string()
}

pub(crate) fn chunk_limit(chunks: i64) -> String {
    format!(
        "In a chunked rebuild this LIMIT applies to each chunk on its own, so the table \
         can end up with {chunks} times as many rows."
    )
}

pub(crate) fn chunk_no_key(model: &str, chunks: i64) -> String {
    format!(
        "`chunks: {chunks}` on `{model}` has nothing to split on: the SQL has no chunk \
         filter, and there is no `chunk_output_by` or single-column `unique_key`. The \
         rebuild fails when it runs."
    )
}

pub(crate) fn chunk_output(model: &str, chunks: i64, column: &str) -> String {
    format!(
        "`{model}` is rebuilt in {chunks} chunks by splitting its result on `{column}` \
         (its `unique_key`): every chunk still reads all inputs. Filter the inputs with \
         `chunk_where` or `chunk_and`, or set `chunk_output_by: {column}` to keep this."
    )
}

/// The sentence that names a returned column close to `name`.
pub(crate) fn did_you_mean(nearest: Option<&str>) -> String {
    match nearest {
        Some(column) => format!(" Did you mean `{column}`?"),
        None => String::new(),
    }
}

pub(crate) fn key_column_table(key: &str, name: &str, model: &str) -> String {
    format!(
        "`{key}` names `{name}`, but `{model}` returns no column of that name. SingleStore \
         refuses the table (error 1072: Key column '{name}' doesn't exist in table)."
    )
}

pub(crate) fn key_column_unique_key(name: &str, model: &str) -> String {
    format!(
        "`unique_key` names `{name}`, but `{model}` returns no column of that name. The \
         first incremental run fails on it."
    )
}

pub(crate) fn key_column_chunk_output_by(name: &str, model: &str) -> String {
    format!(
        "`chunk_output_by` names `{name}`, but `{model}` returns no column of that name. \
         The chunked rebuild fails on it."
    )
}

pub(crate) fn table_keys_shard_key(
    setting: &str,
    columns: &str,
    shard_key: &str,
) -> String {
    format!(
        "`{setting}` ({columns}) must contain every column of `shard_key` ({shard_key}). \
         SingleStore refuses the table (error 1744: unique keys must contain all columns \
         of the shard key)."
    )
}

pub(crate) fn table_keys_unique_table_key(
    setting: &str,
    columns: &str,
    shard_key: &str,
) -> String {
    format!(
        "`{setting}` ({columns}) must contain every column of the shard key, which dbt \
         takes from `unique_table_key` ({shard_key}) here. SingleStore refuses the table \
         (error 1744: unique keys must contain all columns of the shard key)."
    )
}

pub(crate) fn table_keys_two_unique_keys() -> String {
    "`primary_key` and `unique_table_key` ask for two unique keys, and one of them has \
     more than one column. SingleStore refuses that on a columnstore table (error 1706)."
        .to_string()
}

pub(crate) fn table_keys_reference(model: &str) -> String {
    format!(
        "`{model}` is a reference table and also has a `shard_key`. SingleStore refuses \
         the table (error 1706: Sharded reference tables). Remove one of the two."
    )
}

pub(crate) fn table_keys_unique_index(model: &str) -> String {
    format!(
        "`indexes` asks for a unique index on `{model}`. SingleStore cannot add a unique \
         index to a columnstore table after it is built (error 1890). Use `primary_key` \
         or `unique_table_key`."
    )
}

pub(crate) fn table_keys_fulltext(model: &str) -> String {
    format!(
        "`fulltext_key` on `{model}`, a rowstore table: SingleStore refuses it (error 1706: \
         FULLTEXT KEY on ROWSTORE table)."
    )
}

/// The shard key a candidate asks for, as a setting.
fn shard_key_setting(candidate: &[String]) -> String {
    match candidate {
        [single] => single.clone(),
        several => format!("[{}]", several.join(", ")),
    }
}

/// ` (2 match `x`.)`, or nothing.
fn runner_up(runner_up: Option<(&[String], usize)>) -> String {
    let Some((candidate, count)) = runner_up else {
        return String::new();
    };
    let verb = match count {
        1 => "matches",
        _ => "match",
    };
    format!(" ({count} {verb} `{}`.)", list_columns(candidate))
}

/// The joins on `table`: `local` use its shard key, `best` match `candidate`.
pub(crate) struct ShardKeyCounts<'a> {
    pub table: &'a str,
    pub shard_key: &'a [String],
    pub joins: usize,
    pub local: usize,
    pub candidate: &'a [String],
    pub best: usize,
    pub runner_up: Option<(&'a [String], usize)>,
}

pub(crate) fn shard_key(counts: &ShardKeyCounts) -> String {
    let ShardKeyCounts {
        table,
        shard_key,
        joins,
        local,
        candidate,
        best,
        ..
    } = counts;
    let shard_key_text = list_columns(shard_key);
    let candidate_text = list_columns(candidate);
    let setting = shard_key_setting(candidate);
    let runner_up = runner_up(counts.runner_up);
    if shard_key.is_empty() {
        return format!(
            "`{table}` has no shard key, so its rows are spread at random and none of the \
             {joins} joins with it stays on one partition. {best} of them match \
             `{candidate_text}` with the other table's shard key: `shard_key: {setting}` \
             would keep those joins on one partition.{runner_up}"
        );
    }
    match local {
        0 => format!(
            "None of the {joins} joins with `{table}` uses its shard key \
             (`{shard_key_text}`), so SingleStore moves rows between partitions for each of \
             them. {best} of them match `{candidate_text}` with the other table's shard \
             key: `shard_key: {setting}` would keep those joins on one partition.{runner_up}"
        ),
        _ => {
            let verb = match local {
                1 => "uses",
                _ => "use",
            };
            format!(
                "{local} of the {joins} joins with `{table}` {verb} its shard key \
                 (`{shard_key_text}`). {best} match `{candidate_text}` with the other \
                 table's shard key: `shard_key: {setting}` would keep those joins on one \
                 partition instead.{runner_up}"
            )
        }
    }
}

pub(crate) fn shard_key_related(candidate: &[String], other: &str) -> String {
    format!("`{}`, the shard key of `{other}`", list_columns(candidate))
}

pub(crate) fn yaml_column_not_in_sql(model: &str, column: &str) -> String {
    format!(
        "`{model}` does not return `{column}`: the SQL never names it. The YAML still \
         lists it."
    )
}

pub(crate) fn yaml_column_dropped(model: &str, column: &str) -> String {
    format!(
        "`{model}` does not return `{column}`: the SQL uses it but leaves it out of the \
         result. The YAML still lists it."
    )
}

pub(crate) fn yaml_column_stray_end(
    model: &str,
    returned: &str,
    written: &str,
    stray: &str,
) -> String {
    format!(
        "`{model}` returns `{returned}`, not `{written}`. Remove the `{stray}` from the \
         name in the YAML."
    )
}

pub(crate) fn contract_column_in_sql(model: &str, column: &str) -> String {
    format!(
        "`{model}` has an enforced contract, and the SQL returns `{column}`, which the \
         YAML does not list. dbt refuses to build the model."
    )
}

pub(crate) fn contract_column_in_yaml(model: &str, column: &str) -> String {
    format!(
        "`{model}` has an enforced contract, and the YAML lists `{column}`, which the SQL \
         does not return. dbt refuses to build the model."
    )
}

pub(crate) fn select_star(relation: &str, model: &str) -> String {
    format!(
        "`*` reads `{relation}`, whose columns dbt S2 does not know, so the columns of \
         `{model}` are not certain. List them in the source's YAML, or run Sync Catalog \
         while live."
    )
}

/// Appended to a finding on a setting that neither the model's `config()` nor its
/// YAML entry writes.
pub const SETTING_ELSEWHERE: &str =
    " The setting comes from dbt_project.yml or another file.";

pub(crate) fn filtered_here(input: &str) -> String {
    format!("`{input}` is filtered here")
}

/// A name in `meta.dbt_s2.allow` that is no rule.
pub(crate) fn unknown_allowed_rule(name: &str, nearest: Option<&str>) -> String {
    let first = format!("`{name}` is not a lint rule, so it allows nothing.");
    match nearest {
        Some(rule) => format!("{first} Did you mean `{rule}`?"),
        None => format!("{first} See \"dbt S2: Explain Lint Rule\" for the names."),
    }
}
