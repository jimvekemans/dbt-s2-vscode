//! What each rule means, as `dbt-s2 lint --explain` prints it.

pub(crate) const EXPLAIN_CHUNK_JOIN: &str = r#"chunk-join (warning)

Two inputs of a chunked rebuild have chunk filters, and the join between them does not match the two filter columns.

Why it matters: every chunk reads only its own part of each filtered input. Two rows that join are in the same chunk only when the join matches the columns the inputs are filtered on. Otherwise the rebuild does not find the match: an inner join loses the rows, an outer join fills them with NULL. Nothing fails.

What to do: filter each input on the column the join uses for the shared key, or leave one of the two unfiltered (every chunk then reads all of it).

When dbt S2 is wrong: two columns that always go together (a business key and its hash key) look different to it. Say so on the model with `meta: {dbt_s2: {allow: [chunk-join]}}`, and let the build check the filters with `chunk_verification: sampled`."#;

pub(crate) const EXPLAIN_CHUNK_REPEAT: &str = r#"chunk-repeat (warning)

Rows reach the result of a chunked rebuild without passing a chunk filter.

Why it matters: an input without a chunk filter is read in full by every chunk. That is fine for a lookup that is joined to filtered rows. When its rows are kept on their own (the kept side of an outer join, a part of a UNION, a model whose filters only sit on side inputs), every chunk returns them, and the table holds them once per chunk. Nothing fails.

What to do: put a chunk filter on the input that decides which rows the model returns, on the column that the other filters use.

When dbt S2 is wrong: a WHERE that drops the extra rows again in a way it cannot follow. Allow the rule on the model with `meta: {dbt_s2: {allow: [chunk-repeat]}}`."#;

pub(crate) const EXPLAIN_CHUNK_GROUP: &str = r#"chunk-group (warning)

A GROUP BY, a DISTINCT, a UNION without ALL or an aggregate without GROUP BY works on chunk-filtered rows and leaves out the column they are filtered on.

Why it matters: each chunk groups only its own rows. A group whose rows sit in several chunks comes back once per chunk, each time with a part of its rows. Nothing fails.

What to do: group by the chunk key or a part of it, or filter the inputs on the column the model groups by.

When dbt S2 is wrong: the grouping column and the chunk key always go together (a business key and its hash key). Allow the rule on the model with `meta: {dbt_s2: {allow: [chunk-group]}}`, and let the build check it with `chunk_verification: sampled`."#;

pub(crate) const EXPLAIN_CHUNK_WINDOW: &str = r#"chunk-window (warning)

A window function works on chunk-filtered rows and is not partitioned by the column they are filtered on.

Why it matters: the window only sees the rows of one chunk at a time, so a rank, a running total or a lag is computed per chunk. Nothing fails.

What to do: partition the window by the chunk key or a part of it, or filter the inputs on the column the window is partitioned by.

When dbt S2 is wrong: the partition column and the chunk key always go together. Allow the rule on the model with `meta: {dbt_s2: {allow: [chunk-window]}}`."#;

pub(crate) const EXPLAIN_CHUNK_LIMIT: &str = r#"chunk-limit (warning)

A LIMIT works on chunk-filtered rows.

Why it matters: every chunk applies the LIMIT to its own rows, so the table can end up with as many times the rows as there are chunks, and not the ones the ORDER BY meant.

What to do: take the LIMIT out of the model, or do not rebuild this model in chunks.

When dbt S2 is wrong: never, as far as it knows."#;

pub(crate) const EXPLAIN_CHUNK_NO_KEY: &str = r#"chunk-no-key (error)

`chunks` is set, the SQL has no chunk filter, and dbt has no column to split the result on.

Why it matters: without chunk filters dbt splits the result on `chunk_output_by`, or on `unique_key` when that is one column. With neither, the rebuild stops with an error. A normal incremental run does not show it.

What to do: add chunk filters with `chunk_where` and `chunk_and`, or set `chunk_output_by`.

When dbt S2 is wrong: a project macro that writes the chunk predicates without `get_chunk_filter`. dbt rejects those too."#;

pub(crate) const EXPLAIN_CHUNK_OUTPUT: &str = r#"chunk-output (warning)

`chunks` is set, the SQL has no chunk filter, and dbt splits the result on the `unique_key`.

Why it matters: every chunk runs the whole query and keeps its part of the result. Memory for the joins stays the same; only the write gets smaller. dbt prints warning dbt1420 for it on every rebuild.

What to do: filter the inputs with `chunk_where` and `chunk_and`. To keep splitting the result, set `chunk_output_by` to the same column: that says it is meant.

When dbt S2 is wrong: never, as far as it knows."#;

pub(crate) const EXPLAIN_KEY_COLUMN: &str = r#"key-column (error)

`shard_key`, `sort_key`, `primary_key`, `unique_table_key`, `fulltext_key`, an entry of `indexes`, `unique_key` or `chunk_output_by` names a column that the model's SQL does not return.

Why it matters: SingleStore refuses to create the table (error 1072). For `unique_key` the first build works and the first incremental run fails.

What to do: use the name the SQL returns. Names are compared without case, as SingleStore does.

When dbt S2 is wrong: it only reports this when it knows every column of the model. If the columns come from a macro that asks the warehouse, check with Sync Catalog."#;

pub(crate) const EXPLAIN_TABLE_KEYS: &str = r#"table-keys (error)

The key settings of a model ask for a table SingleStore does not create.

Why it matters: the build fails. The cases: a `primary_key`, `unique_table_key` or unique index that leaves out a column of the shard key (error 1744); two unique keys of which one has several columns, on a columnstore table (1706); a reference table with a `shard_key` (1706); a unique entry in `indexes` on a columnstore table (1890); a `fulltext_key` on a rowstore table (1706).

What to do: follow the message of the case. Without `shard_key`, dbt uses `unique_table_key` as the shard key; without both, SingleStore uses the `primary_key`.

When dbt S2 is wrong: the cases were measured on SingleStore 10.10. Another version may allow more."#;

pub(crate) const EXPLAIN_SHARD_KEY: &str = r#"shard-key (hint)

The joins that read a table do not use its shard key, and most of them agree on another column.

Why it matters: SingleStore joins two tables on one partition only when the join matches the whole shard key of both. For every other join it moves the rows of one side between partitions first, which costs time and memory.

What to do: if the joins listed under the hint are how the table is mostly read, make their column the shard key. Check first that it spreads the rows evenly.

When dbt S2 is wrong: it counts joins in the project's SQL, not how often or on how many rows they run. A join that reads the table through a view with a renamed or computed key is not counted."#;

pub(crate) const EXPLAIN_YAML_COLUMN: &str = r#"yaml-column (warning)

The YAML of a model lists a column that the SQL does not return.

Why it matters: the description is of a column that is not there, and a test on it fails when it runs.

What to do: remove the column from the YAML, or return it from the SQL.

When dbt S2 is wrong: it only reports this when it knows every column of the model."#;

pub(crate) const EXPLAIN_CONTRACT_COLUMN: &str = r#"contract-column (error)

A model has `contract: {enforced: true}`, and the columns in its YAML are not the columns its SQL returns.

Why it matters: dbt compares the two before it builds the model and stops when they differ.

What to do: list the same columns in the YAML and in the SQL.

When dbt S2 is wrong: it compares names only. dbt also compares the data types."#;

pub(crate) const EXPLAIN_SELECT_STAR: &str = r#"select-star (hint)

A `select *` reads a table whose columns dbt S2 does not know.

Why it matters: the columns of the model, and of everything that reads it, are then not certain: the status bar shows less than 100.0% certain.

What to do: list the columns of the source in its YAML, or run Sync Catalog while live.

When dbt S2 is wrong: never; it says what it does not know."#;
