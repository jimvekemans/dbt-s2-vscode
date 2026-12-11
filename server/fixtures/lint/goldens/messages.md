# Lints: the texts a user reads

Golden texts for M7. Tests compare against these blocks verbatim (the text inside each fence).
Names come from the `lint_vault` fixture. Words that never appear in any of them: aligned,
bucket, scope, block, AST, lineage state.

A finding has a rule, a severity (`error`, `warning` or `hint`), one message and a place.
`error` is for what dbt or SingleStore refuses. `warning` is for what builds and may be wrong.
`hint` is advice.

Positions are `file:line:column`, 1-based, in the file the user edits: the model's template,
or the YAML file that holds the setting or the column. A finding inside the SQL a macro call
renders sits on the call. When it is about one table (the table a star reads, an input of a
chunk plan) and exactly one quoted argument of the call is that table's name, it sits on that
name: `{{ ref('hub_customer') }}` gives the `h`, a longer macro call the entry that names it.

## rules

The table of the README, and of `dbt-s2 lint --help`.

```
chunk-join       warning  a join between two chunk-filtered inputs that does not match their filter columns
chunk-repeat     warning  rows that every chunk of a rebuild returns again
chunk-group      warning  a GROUP BY, DISTINCT or aggregate that leaves out the chunk key
chunk-window     warning  a window that is not partitioned by the chunk key
chunk-limit      warning  a LIMIT in a chunked rebuild
chunk-no-key     error    chunks with nothing to split on
chunk-output     warning  chunks that split the result instead of the inputs
key-column       error    a key setting that names a column the model does not return
table-keys       error    key settings that SingleStore refuses together
shard-key        hint     a shard key that the joins on the table do not use
yaml-column      warning  a column the YAML lists and the SQL does not return
contract-column  error    an enforced contract whose columns differ from the SQL
select-star      hint     a star over a table whose columns are not known
```

## chunk-join

On the join condition. The left input named is the one the condition reads, when that one has
a chunk filter; otherwise the first filtered input on the left.

```
`sat_order` is chunk-filtered on `hub_order_hkey` and `links` on `hub_customer_hkey`, but this join does not match those two columns. Rows that belong together can land in different chunks: a chunked rebuild then misses the match.
```

## chunk-join-second-filter

On a chunk filter in the WHERE of a select whose rows already carry another chunk key.

```
These rows are already chunk-filtered on `hub_customer_hkey` (through `links`). This second filter on `hub_order_hkey` keeps only the rows whose two keys land in the same chunk.
```

## chunk-repeat-join

On the join condition of a LEFT, RIGHT or FULL JOIN that keeps every row of an input no chunk
filter reaches.

```
`customers` is read in full by every chunk, and this LEFT JOIN keeps all its rows: the ones without a match in the chunk come back from every chunk.
```

## chunk-repeat-union

On the first token of the part.

```
This part of the UNION reads no chunk-filtered input: every chunk returns its rows again.
```

## chunk-repeat-model

On the first line of the model. Only when the SQL has chunk filters and none of them decides
which rows the model returns.

```
No chunk filter decides which rows `all_keys` returns: every chunk returns all of them, so the rebuilt table holds each row 4 times.
```

## chunk-group

On the grouping keys.

```
This GROUP BY leaves out the chunk key (`hub_customer_hkey`): rows of one group can sit in different chunks, and each chunk returns its own part of the group.
```

## chunk-group-whole

On the first aggregate of a select without GROUP BY.

```
This aggregate has no GROUP BY, so every chunk returns its own total.
```

## chunk-group-distinct

On the DISTINCT keyword; for a UNION without ALL, on the UNION.

```
This DISTINCT leaves out the chunk key (`hub_customer_hkey`): the same row can come back from several chunks.
```

```
This UNION removes duplicates inside one chunk only: its columns leave out the chunk key (`hub_customer_hkey`), so the same row can come back from several chunks.
```

## chunk-window

On the window function. The second text when the rows are chunk-filtered and the key is no
longer among their columns.

```
This window is not partitioned by the chunk key (`hub_customer_hkey`): it only sees the rows of one chunk at a time.
```

```
This window has no PARTITION BY: in a chunked rebuild it only sees the rows of one chunk at a time.
```

## chunk-limit

On the LIMIT value.

```
In a chunked rebuild this LIMIT applies to each chunk on its own, so the table can end up with 4 times as many rows.
```

## chunk-no-key

On the `chunks` setting.

```
`chunks: 4` on `order_facts` has nothing to split on: the SQL has no chunk filter, and there is no `chunk_output_by` or single-column `unique_key`. The rebuild fails when it runs.
```

## chunk-output

On the `chunks` setting. dbt warns about the same thing when the rebuild runs (dbt1420).

```
`order_amounts` is rebuilt in 4 chunks by splitting its result on `hub_order_hkey` (its `unique_key`): every chunk still reads all inputs. Filter the inputs with `chunk_where` or `chunk_and`, or set `chunk_output_by: hub_order_hkey` to keep this.
```

## key-column

On the column name inside the setting. For `shard_key`, `sort_key`, `primary_key`,
`unique_table_key`, `fulltext_key` and `indexes`, on models built as a table. The last
sentence only when a returned column is close by.

```
`shard_key` names `customer_hkey`, but `dim_customer` returns no column of that name. SingleStore refuses the table (error 1072: Key column 'customer_hkey' doesn't exist in table). Did you mean `hub_customer_hkey`?
```

For `unique_key` of an incremental model, and for `chunk_output_by`:

```
`unique_key` names `order_id`, but `order_facts` returns no column of that name. The first incremental run fails on it.
```

```
`chunk_output_by` names `order_id`, but `order_facts` returns no column of that name. The chunked rebuild fails on it.
```

## table-keys

On the setting named first. One text per combination the engine refuses, each measured on
SingleStore 10.10.

```
`primary_key` (hub_order_hkey) must contain every column of `shard_key` (order_ts). SingleStore refuses the table (error 1744: unique keys must contain all columns of the shard key).
```

Without `shard_key`, dbt uses `unique_table_key` as the shard key:

```
`primary_key` (order_id) must contain every column of the shard key, which dbt takes from `unique_table_key` (customer_id) here. SingleStore refuses the table (error 1744: unique keys must contain all columns of the shard key).
```

```
`primary_key` and `unique_table_key` ask for two unique keys, and one of them has more than one column. SingleStore refuses that on a columnstore table (error 1706).
```

```
`ref_segment` is a reference table and also has a `shard_key`. SingleStore refuses the table (error 1706: Sharded reference tables). Remove one of the two.
```

```
`indexes` asks for a unique index on `dim_order`. SingleStore cannot add a unique index to a columnstore table after it is built (error 1890). Use `primary_key` or `unique_table_key`.
```

```
`fulltext_key` on `dim_order`, a rowstore table: SingleStore refuses it (error 1706: FULLTEXT KEY on ROWSTORE table).
```

## shard-key

On the `shard_key` setting; for a table without one, on the model. Counted: the joins, in any
model, between this table and another table of the project where the join matches the other
table's whole shard key. A join through a view counts for the table under the view.

```
None of the 7 joins with `link_customer_order` uses its shard key (`link_customer_order_hkey`), so SingleStore moves rows between partitions for each of them. 5 of them match `hub_customer_hkey` with the other table's shard key: `shard_key: hub_customer_hkey` would keep those joins on one partition. (2 match `hub_order_hkey`.)
```

```
2 of the 9 joins with `link_customer_order` use its shard key (`link_customer_order_hkey`). 5 match `hub_customer_hkey` with the other table's shard key: `shard_key: hub_customer_hkey` would keep those joins on one partition instead.
```

```
`link_customer_order` has no shard key, so its rows are spread at random and none of the 7 joins with it stays on one partition. 5 of them match `hub_customer_hkey` with the other table's shard key: `shard_key: hub_customer_hkey` would keep those joins on one partition.
```

```
None of the 5 joins with `link_customer_order` uses its shard key (`link_customer_order_hkey`), so SingleStore moves rows between partitions for each of them. 4 of them match `hub_customer_hkey` with the other table's shard key: `shard_key: hub_customer_hkey` would keep those joins on one partition. (1 matches `hub_order_hkey`.)
```

## yaml-column

On the column's name in the YAML. The third text is for a name that ends in characters a
column name cannot hold (a comma copied from a select list), when the rest of it is a column
the SQL returns and the YAML does not list. The fourth: `Did you mean` is added to either of
the first two when a returned column that the YAML does not list is at most two letters away
from the name, and at most a third of the name's length.

```
`dim_customer` does not return `customer_email`: the SQL never names it. The YAML still lists it.
```

```
`dim_customer` does not return `customer_email`: the SQL uses it but leaves it out of the result. The YAML still lists it.
```

```
`dim_customer` returns `customer_name`, not `customer_name,`. Remove the `,` from the name in the YAML.
```

```
`dim_customer` does not return `customer_emial`: the SQL never names it. The YAML still lists it. Did you mean `customer_email`?
```

## contract-column

The first on the column in the SQL, the second on the column's name in the YAML.

```
`fct_order_contract` has an enforced contract, and the SQL returns `order_ts`, which the YAML does not list. dbt refuses to build the model.
```

```
`fct_order_contract` has an enforced contract, and the YAML lists `order_ts`, which the SQL does not return. dbt refuses to build the model.
```

## select-star

On the star.

```
`*` reads `raw_vault.orders_stream`, whose columns dbt S2 does not know, so the columns of `stg_orders_stream` are not certain. List them in the source's YAML, or run Sync Catalog while live.
```

## setting-elsewhere

Added to a finding about a setting that is written neither in the model's own `config()` nor
under the model in its YAML file. The finding then sits on the first line of the model.

```
 The setting comes from dbt_project.yml or another file.
```

## chunk-macro-misplaced

In the editor, added to the syntax error on a `chunk_where` call that follows a WHERE, and
on a `chunk_and` call that follows none.

```
 This select already has a WHERE: use `chunk_and` here.
```

```
 This select has no WHERE yet: use `chunk_where` here.
```

## lint-output

`dbt-s2 lint --project server/fixtures/lint_vault`, exit code 1. Sorted by file, then position.
Under a finding: the places it refers to. The first line says which places the rules were read
from (here none but the built in ones), then a blank line.

```
Rules: built in

models/marts/_marts.yml:31:7  error  chunk-no-key
    `chunks: 4` on `order_facts` has nothing to split on: the SQL has no chunk filter, and there is no `chunk_output_by` or single-column `unique_key`. The rebuild fails when it runs.
models/marts/_marts.yml:36:7  warning  chunk-output
    `order_amounts` is rebuilt in 4 chunks by splitting its result on `hub_order_hkey` (its `unique_key`): every chunk still reads all inputs. Filter the inputs with `chunk_where` or `chunk_and`, or set `chunk_output_by: hub_order_hkey` to keep this.
models/marts/_marts.yml:48:18  error  key-column
    `shard_key` names `customer_hkey`, but `dim_customer` returns no column of that name. SingleStore refuses the table (error 1072: Key column 'customer_hkey' doesn't exist in table). Did you mean `hub_customer_hkey`?
models/marts/_marts.yml:54:15  warning  yaml-column
    `dim_customer` does not return `customer_email`: the SQL never names it. The YAML still lists it.
models/marts/_marts.yml:59:7  error  table-keys
    `primary_key` (hub_order_hkey) must contain every column of `shard_key` (order_ts). SingleStore refuses the table (error 1744: unique keys must contain all columns of the shard key).
models/marts/_marts.yml:65:7  error  table-keys
    `ref_segment` is a reference table and also has a `shard_key`. SingleStore refuses the table (error 1706: Sharded reference tables). Remove one of the two.
models/marts/all_keys.sql:7:1  warning  chunk-repeat
    This part of the UNION reads no chunk-filtered input: every chunk returns its rows again.
models/marts/customer_orders_lost.sql:16:19  warning  chunk-join
    `sat_order` is chunk-filtered on `hub_order_hkey` and `links` on `hub_customer_hkey`, but this join does not match those two columns. Rows that belong together can land in different chunks: a chunked rebuild then misses the match.
      models/marts/customer_orders_lost.sql:9:1  `sat_order` is filtered here
      models/marts/customer_orders_lost.sql:7:5  `links` is filtered here
models/marts/customers_with_orders.sql:13:20  warning  chunk-repeat
    `customers` is read in full by every chunk, and this LEFT JOIN keeps all its rows: the ones without a match in the chunk come back from every chunk.
      models/marts/customers_with_orders.sql:6:5  `links` is filtered here
models/marts/fct_order_contract.sql:1:32  error  contract-column
    `fct_order_contract` has an enforced contract, and the SQL returns `order_ts`, which the YAML does not list. dbt refuses to build the model.
models/marts/orders_per_country.sql:15:14  warning  chunk-group
    This GROUP BY leaves out the chunk key (`hub_customer_hkey`): rows of one group can sit in different chunks, and each chunk returns its own part of the group.
      models/marts/orders_per_country.sql:3:5  `details` is filtered here
      models/marts/orders_per_country.sql:7:5  `links` is filtered here
models/marts/orders_per_country.sql:20:5  warning  chunk-window
    This window has no PARTITION BY: in a chunked rebuild it only sees the rows of one chunk at a time.
models/marts/orders_per_country.sql:23:7  warning  chunk-limit
    In a chunked rebuild this LIMIT applies to each chunk on its own, so the table can end up with 4 times as many rows.
models/raw_vault/_raw_vault.yml:17:7  hint  shard-key
    None of the 7 joins with `link_customer_order` uses its shard key (`link_customer_order_hkey`), so SingleStore moves rows between partitions for each of them. 5 of them match `hub_customer_hkey` with the other table's shard key: `shard_key: hub_customer_hkey` would keep those joins on one partition. (2 match `hub_order_hkey`.)
      models/marts/customer_orders.sql:34:19  `hub_customer_hkey`, the shard key of `hub_customer`
      models/marts/customer_orders.sql:35:20  `hub_order_hkey`, the shard key of `sat_order`
      models/marts/customer_orders_lost.sql:15:15  `hub_customer_hkey`, the shard key of `hub_customer`
      models/marts/customer_orders_lost.sql:16:19  `hub_order_hkey`, the shard key of `sat_order`
      models/marts/customers_with_orders.sql:13:20  `hub_customer_hkey`, the shard key of `hub_customer`
      models/marts/orders_per_country.sql:14:19  `hub_customer_hkey`, the shard key of `sat_customer`
      models/marts/orders_per_customer_bk.sql:11:15  `hub_customer_hkey`, the shard key of `hub_customer`
models/staging/stg_orders_stream.sql:1:8  hint  select-star
    `*` reads `raw_vault.orders_stream`, whose columns dbt S2 does not know, so the columns of `stg_orders_stream` are not certain. List them in the source's YAML, or run Sync Catalog while live.

15 findings in 12 models: 5 errors, 8 warnings, 2 hints. 1 allowed by a model's meta. 18 models checked.
```

## lint-output-clean

`dbt-s2 lint customer_orders --project server/fixtures/lint_vault`, exit code 0.

```
Rules: built in

No findings. 1 model checked.
```

## lint-summary-not-checked

The last line when a model has no compiled or parsed SQL.

```
3 findings in 2 models: 1 error, 2 warnings. 18 models checked, 1 not checked (its SQL does not compile or parse).
```

## chunk-plan

`dbt-s2 chunks customer_orders --project server/fixtures/lint_vault`, exit code 0.

```
customer_orders · table · rebuilt in 4 chunks on every run, swapped in when all are loaded

  input                 chunk filter        each chunk reads
  hub_customer          hub_customer_hkey   its part
  sat_customer          hub_customer_hkey   its part
  link_customer_order   hub_customer_hkey   its part
  sat_order             -                   all of it
  ref_country           -                   all of it

Checked: 4 joins, 1 GROUP BY, 1 window. No findings.
```

## chunk-plan-findings

`dbt-s2 chunks customer_orders_lost`.

```
customer_orders_lost · table · rebuilt in 4 chunks on every run, swapped in when all are loaded

  input                 chunk filter        each chunk reads
  hub_customer          hub_customer_hkey   its part
  link_customer_order   hub_customer_hkey   its part
  sat_order             hub_order_hkey      its part

Checked: 2 joins. 1 finding: dbt-s2 lint customer_orders_lost
```

## chunk-plan-incremental-output

`dbt-s2 chunks order_amounts`: an incremental model, in place, no chunk filter.

```
order_amounts · incremental · rebuilt in 4 chunks on --full-refresh and on the first build, loaded into the live table chunk by chunk

  No chunk filter in the SQL: every chunk runs the whole query and keeps its part of the result, by hub_order_hkey (the unique_key).
```

## chunk-plan-none

`dbt-s2 chunks dim_customer`, exit code 0.

```
dim_customer is not rebuilt in chunks: `chunks` is not set.
```

## chunk-plan-not-checked

The last line when something in the SQL could not be followed: a subquery over chunk-filtered
rows, a chunk filter on an expression, a table function.

```
Checked: 2 joins. Not checked: 1 subquery over chunk-filtered rows (line 14). No findings in what was checked.
```

## chunk-lens

The CodeLens on the first line of a model that is rebuilt in chunks.

```
4 chunks · 3 inputs filtered on hub_customer_hkey · 2 read in full
```

```
4 chunks · 3 inputs filtered on 2 keys · no input read in full
```

```
4 chunks · result split on hub_order_hkey · every chunk reads all inputs
```

## chunk-lens-pick

The quick pick the lens opens. Title, then one line per input; choosing one goes to where the
model reads it.

```
customer_orders: what each of the 4 chunks reads
hub_customer            its part, by hub_customer_hkey
sat_customer            its part, by hub_customer_hkey
link_customer_order     its part, by hub_customer_hkey
sat_order               all of it
ref_country             all of it
```

## chunk-lens-pick-checked

The line under the quick pick's title: what was checked, then what was found.

```
Checked: 4 joins, 1 GROUP BY, 1 window. No findings.
```

```
Checked: 2 joins. 1 finding, listed in the Problems panel.
```

```
Checked: 2 joins. Not checked: 1 subquery over chunk-filtered rows (line 14). No findings in what was checked.
```

## explain-action

The light bulb on a finding in the editor. It opens the rule's explanation.

```
Explain chunk-join
```

## explain

`dbt-s2 lint --explain chunk-join`. Every rule has the same four parts.

```
chunk-join (warning)

Two inputs of a chunked rebuild have chunk filters, and the join between them does not match the two filter columns.

Why it matters: every chunk reads only its own part of each filtered input. Two rows that join are in the same chunk only when the join matches the columns the inputs are filtered on. Otherwise the rebuild does not find the match: an inner join loses the rows, an outer join fills them with NULL. Nothing fails.

What to do: filter each input on the column the join uses for the shared key, or leave one of the two unfiltered (every chunk then reads all of it).

When dbt S2 is wrong: two columns that always go together (a business key and its hash key) look different to it. Say so on the model with `meta: {dbt_s2: {allow: [chunk-join]}}`, and let the build check the filters with `chunk_verification: sampled`.
```

## explanations

The other twelve, in the order of the rules table. Same layout: the first line is
`<rule> (<severity>)`.

```
chunk-repeat (warning)

Rows reach the result of a chunked rebuild without passing a chunk filter.

Why it matters: an input without a chunk filter is read in full by every chunk. That is fine for a lookup that is joined to filtered rows. When its rows are kept on their own (the kept side of an outer join, a part of a UNION, a model whose filters only sit on side inputs), every chunk returns them, and the table holds them once per chunk. Nothing fails.

What to do: put a chunk filter on the input that decides which rows the model returns, on the column that the other filters use.

When dbt S2 is wrong: a WHERE that drops the extra rows again in a way it cannot follow. Allow the rule on the model with `meta: {dbt_s2: {allow: [chunk-repeat]}}`.
```

```
chunk-group (warning)

A GROUP BY, a DISTINCT, a UNION without ALL or an aggregate without GROUP BY works on chunk-filtered rows and leaves out the column they are filtered on.

Why it matters: each chunk groups only its own rows. A group whose rows sit in several chunks comes back once per chunk, each time with a part of its rows. Nothing fails.

What to do: group by the chunk key or a part of it, or filter the inputs on the column the model groups by.

When dbt S2 is wrong: the grouping column and the chunk key always go together (a business key and its hash key). Allow the rule on the model with `meta: {dbt_s2: {allow: [chunk-group]}}`, and let the build check it with `chunk_verification: sampled`.
```

```
chunk-window (warning)

A window function works on chunk-filtered rows and is not partitioned by the column they are filtered on.

Why it matters: the window only sees the rows of one chunk at a time, so a rank, a running total or a lag is computed per chunk. Nothing fails.

What to do: partition the window by the chunk key or a part of it, or filter the inputs on the column the window is partitioned by.

When dbt S2 is wrong: the partition column and the chunk key always go together. Allow the rule on the model with `meta: {dbt_s2: {allow: [chunk-window]}}`.
```

```
chunk-limit (warning)

A LIMIT works on chunk-filtered rows.

Why it matters: every chunk applies the LIMIT to its own rows, so the table can end up with as many times the rows as there are chunks, and not the ones the ORDER BY meant.

What to do: take the LIMIT out of the model, or do not rebuild this model in chunks.

When dbt S2 is wrong: never, as far as it knows.
```

```
chunk-no-key (error)

`chunks` is set, the SQL has no chunk filter, and dbt has no column to split the result on.

Why it matters: without chunk filters dbt splits the result on `chunk_output_by`, or on `unique_key` when that is one column. With neither, the rebuild stops with an error. A normal incremental run does not show it.

What to do: add chunk filters with `chunk_where` and `chunk_and`, or set `chunk_output_by`.

When dbt S2 is wrong: a project macro that writes the chunk predicates without `get_chunk_filter`. dbt rejects those too.
```

```
chunk-output (warning)

`chunks` is set, the SQL has no chunk filter, and dbt splits the result on the `unique_key`.

Why it matters: every chunk runs the whole query and keeps its part of the result. Memory for the joins stays the same; only the write gets smaller. dbt prints warning dbt1420 for it on every rebuild.

What to do: filter the inputs with `chunk_where` and `chunk_and`. To keep splitting the result, set `chunk_output_by` to the same column: that says it is meant.

When dbt S2 is wrong: never, as far as it knows.
```

```
key-column (error)

`shard_key`, `sort_key`, `primary_key`, `unique_table_key`, `fulltext_key`, an entry of `indexes`, `unique_key` or `chunk_output_by` names a column that the model's SQL does not return.

Why it matters: SingleStore refuses to create the table (error 1072). For `unique_key` the first build works and the first incremental run fails.

What to do: use the name the SQL returns. Names are compared without case, as SingleStore does.

When dbt S2 is wrong: it only reports this when it knows every column of the model. If the columns come from a macro that asks the warehouse, check with Sync Catalog.
```

```
table-keys (error)

The key settings of a model ask for a table SingleStore does not create.

Why it matters: the build fails. The cases: a `primary_key`, `unique_table_key` or unique index that leaves out a column of the shard key (error 1744); two unique keys of which one has several columns, on a columnstore table (1706); a reference table with a `shard_key` (1706); a unique entry in `indexes` on a columnstore table (1890); a `fulltext_key` on a rowstore table (1706).

What to do: follow the message of the case. Without `shard_key`, dbt uses `unique_table_key` as the shard key; without both, SingleStore uses the `primary_key`.

When dbt S2 is wrong: the cases were measured on SingleStore 10.10. Another version may allow more.
```

```
shard-key (hint)

The joins that read a table do not use its shard key, and most of them agree on another column.

Why it matters: SingleStore joins two tables on one partition only when the join matches the whole shard key of both. For every other join it moves the rows of one side between partitions first, which costs time and memory.

What to do: if the joins listed under the hint are how the table is mostly read, make their column the shard key. Check first that it spreads the rows evenly.

When dbt S2 is wrong: it counts joins in the project's SQL, not how often or on how many rows they run. A join that reads the table through a view with a renamed or computed key is not counted.
```

```
yaml-column (warning)

The YAML of a model lists a column that the SQL does not return.

Why it matters: the description is of a column that is not there, and a test on it fails when it runs.

What to do: remove the column from the YAML, or return it from the SQL.

When dbt S2 is wrong: it only reports this when it knows every column of the model.
```

```
contract-column (error)

A model has `contract: {enforced: true}`, and the columns in its YAML are not the columns its SQL returns.

Why it matters: dbt compares the two before it builds the model and stops when they differ.

What to do: list the same columns in the YAML and in the SQL.

When dbt S2 is wrong: it compares names only. dbt also compares the data types.
```

```
select-star (hint)

A `select *` reads a table whose columns dbt S2 does not know.

Why it matters: the columns of the model, and of everything that reads it, are then not certain: the status bar shows less than 100.0% certain.

What to do: list the columns of the source in its YAML, or run Sync Catalog while live.

When dbt S2 is wrong: never; it says what it does not know.
```

## fixture

What each model of `lint_vault` is there for.

| Model | Shows |
|---|---|
| `hub_customer`, `sat_customer`, `sat_order`, `ref_country` | tables with keys, no finding |
| `link_customer_order` | `shard-key` |
| `stg_orders_stream` | `select-star` |
| `customer_orders` | a correct chunked rebuild: no finding, the chunk plan |
| `customer_orders_lost` | `chunk-join`; the second filter comes from a project macro |
| `orders_per_country` | `chunk-group`, `chunk-window`, `chunk-limit` |
| `customers_with_orders` | `chunk-repeat` on a LEFT JOIN |
| `all_keys` | `chunk-repeat` on a part of a UNION |
| `order_facts` | `chunk-no-key` |
| `order_amounts` | `chunk-output` |
| `orders_per_customer_bk` | `chunk-group`, allowed in the model's `meta` |
| `dim_customer` | `key-column`, `yaml-column` |
| `dim_order` | `table-keys`: the primary key leaves out the shard key |
| `ref_segment` | `table-keys`: a reference table with a shard key |
| `fct_order_contract` | `contract-column` |
