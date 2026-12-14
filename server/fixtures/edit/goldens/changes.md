# Changes: a name is changed where it means the thing, and nowhere else

Golden texts for rename and the other changes dbt S2 writes for you (L5). The project is
`server/fixtures/rename_vault`: a hub, two satellites and a link, and seven models that read
them. Places are `line:column`, 1-based, the column counted in characters.

In a data vault the same column name stands in every table. `hub_customer_hkey` is written 50
times in this project: it is a column of the hub, of the satellite, of the link, of the source
tables behind them and of three marts. Search and replace cannot rename the hub's column. dbt S2
can, because it knows for every one of the 50 places which column is meant there.

A rename starts where you rename. The new name begins at one place, X: the model, or the CTE
or subquery, whose column you name. Nothing upstream of X changes, no file of anything X reads
is edited, and the column's name there stays what it was. From X on, the rename follows the
column downstream, all the way: every read of it reads the new name, and every column that
only copies it, or passes it on with `select *`, gets the new name too.

The rules, in the order they decide a doubtful case:

1. **A rename changes one thing and proves it.** Before anything is offered, every model that
   is touched is rendered and traced again in memory with the edits. Each must return the
   columns it returned before, read from where it read them before; only the columns under
   *Gets the new name* have another name. When that does not hold, nothing is offered and the
   place that differs is named.
2. **What the name is decides where the new name begins, X** (table under "what F2 renames").
   The model, or the CTE or subquery, whose column you name: F2 on an item of a select (its `as`
   name, or an item that is only a column name) is that select's; F2 on a read anywhere else
   (`where`, `on`, inside an expression, a YAML entry of a model) is the nearest model or CTE
   that returns what is read, not followed through `*` to where the column was first written;
   `dbt-s2 rename <model>.<column>` is that model's. A source's column is the start of its chain.
3. **At X the column is named with the new name.** An item that is a column name becomes
   `c as new`; `expr as c` becomes `expr as new`. When the column reaches X's select through a
   `*`, the `*` is written out as its columns, and this one is `c as new`; the report says why
   on that edit. Where the columns of the `*` are not all known, nothing is offered and the
   sentence names the line.
4. **Downstream follows, all the way.** Every read of X's column reads the new name. A select
   item that copies it without its own `as`, and a `*`, pass the new name on: that model's or
   CTE's column is renamed too, and the rename goes on into what reads it: YAML entries, keys,
   constraints, `relationships` fields, arguments of Jinja calls (rule 5), descriptions to look
   at, in every model it reaches. An item with its own `as` keeps its name; only its read
   changes, and so does an item that has none and is no column name (`upper(c)`, `c is null`):
   it gains an `as` with the text that named it. A rename never writes `new as old`. A
   `using ( )` over tables that all get the new name is written with it. Where this would give
   a model two columns of one name, or break a `using ( )` that joins a table that gets the new
   name and one that does not, nothing is offered and the sentence names the place.
   The report lists every column that gets the new name, and how: `named here`, `the * is
   written out`, `reads it with select *`, `copies it`.
5. **A name inside a Jinja call is changed when rendering proves it.** A string argument that
   spells the name (`{{ chunk_where('hub_customer_hkey') }}`) is changed, the file is rendered,
   and the edit is kept when the call then reads the renamed column wherever it read it before
   and nothing else moved. No other text of a Jinja tag is ever changed.
6. **What cannot be changed is listed with its reason, never skipped in silence.** *Change by
   hand*: the place reads the column and no edit of this file can follow it; the model has an
   error there until it is changed. *Look at*: the old name stands as text and nothing says
   what it means there (a description, an argument of a test of your own), in X's model or in
   a model the rename reaches. Upstream of X, and in what the rename does not reach, the name
   is another column and is counted with the others that stay.
7. **In YAML a name is changed where the key says it is a column of that model**: the `name` of
   a column entry; an item of `unique_key`, `shard_key`, `sort_key`, `primary_key`,
   `unique_table_key`, `fulltext_key` or of the `columns` of an index or of a constraint of the
   model; an item of `combination_of_columns`; and, in any YAML file of the project, the `field`
   of a `relationships` test whose `to` is that model. The same keys in a `config( )` call.
8. **`x as x` is never written.** Where an edit would leave an alias that repeats the name
   before it, the alias goes. Renaming a column and renaming it back gives the files they
   started from, except that a `*` that was written out stays written out.
9. **Names are compared the way SingleStore compares them** (measured): column names without
   regard to case; CTE, alias and table names exactly.

## what F2 renames

| The cursor is on | Where the new name begins (X) | How far |
|---|---|---|
| a CTE's name, where it is defined or read | the CTE | the statement |
| a table alias | the alias | the select it belongs to |
| the `as` name of an item of a select, or an item that is a column name and nothing else | the column of that select: the model's, or the CTE's or subquery's | downstream: the file, and the project where the model's column is renamed |
| a column name anywhere else (`where`, `on`, inside an expression) | the column of the nearest model or CTE that returns what is read, not followed through `select *` | downstream, the same |
| a column's `name` in a YAML file | that column of the model or source | downstream: the project |
| a model's name inside `ref( )`, or its file is renamed | the model | the project, by name |
| a macro's name, where it is defined or called | the macro | the project, by name |

Not renamed, each with its sentence (under "refused"): a function, a keyword, a model or macro
of a package, a seed's column, anything in a file with an error.

## a column of a model

`dbt-s2 rename hub_customer.hub_customer_hkey customer_hkey --dry-run`. F2 on line 1 of
`models/raw_vault/hub_customer.sql` gives the same change, and so does F2 where another model
reads the column from the hub itself, such as `customers.hub_customer_hkey` in the join on line 7
of `dim_customer.sql`: the first line says what is renamed, whatever file the cursor was in.
Without `--dry-run` the files are written and the same report is printed.

```
Rename hub_customer.hub_customer_hkey to customer_hkey

  28 edits in 12 files
   1 place to change by hand
   1 place to look at
  20 other places spell hub_customer_hkey and stay: there it is another column

Proven: 8 models were read again with the edits. Each returns the columns it returned before,
read from where it read them before, except at the place to change by hand.

Gets the new name
  hub_customer.hub_customer_hkey                           named here
  all_keys.customers.hub_customer_hkey                     reads it with select *
  customer_orders.customers.hub_customer_hkey              reads it with select *
  customer_orders.joined.hub_customer_hkey                 copies it
  customer_orders.hub_customer_hkey                        copies it
  customer_orders_lost.customers.hub_customer_hkey         reads it with select *
  customer_orders_lost.hub_customer_hkey                   copies it
  customers_current.hub_customer_hkey                      reads it with select *
  customers_with_orders.customers.hub_customer_hkey        reads it with select *
  customers_with_orders.hub_customer_hkey                  copies it
  dim_customer.hub_customer_hkey                           copies it
  customer_keys.hub_customer_hkey                          copies it

models/raw_vault/hub_customer.sql
   1:8    hub_customer_hkey → hub_customer_hkey as customer_hkey   the column is named here
   4:40   hub_customer_hkey → customer_hkey

models/raw_vault/hub_customer.yml
   8:19   hub_customer_hkey → customer_hkey                        unique_key
   9:19   hub_customer_hkey → customer_hkey                        shard_key
  10:30   hub_customer_hkey → customer_hkey                        sort_key
  12:15   hub_customer_hkey → customer_hkey                        column

models/marts/all_keys.sql
   3:21   hub_customer_hkey → customer_hkey                        argument of chunk_where
   5:8    hub_customer_hkey → customer_hkey

models/marts/customer_keys.sql
   1:8    hub_customer_hkey → customer_hkey

models/marts/customer_orders.sql
   3:21   hub_customer_hkey → customer_hkey                        argument of chunk_where
  22:19   hub_customer_hkey → customer_hkey
  29:36   hub_customer_hkey → customer_hkey
  33:59   hub_customer_hkey → customer_hkey
  34:55   hub_customer_hkey → customer_hkey
  39:5    hub_customer_hkey → customer_hkey
  47:10   hub_customer_hkey → customer_hkey

models/marts/customer_orders_lost.sql
   3:21   hub_customer_hkey → customer_hkey                        argument of chunk_where
  11:15   hub_customer_hkey → customer_hkey
  15:51   hub_customer_hkey → customer_hkey

models/marts/customers_current.yml
   7:19   hub_customer_hkey → customer_hkey                        shard_key
   9:15   hub_customer_hkey → customer_hkey                        column

models/marts/customers_with_orders.sql
  10:15   hub_customer_hkey → customer_hkey
  14:56   hub_customer_hkey → customer_hkey

models/marts/dim_customer.sql
   2:15   hub_customer_hkey → customer_hkey
   7:84   hub_customer_hkey → customer_hkey

models/marts/marts.yml
   9:19   hub_customer_hkey → customer_hkey                        shard_key

models/raw_vault/link_customer_order.yml
  14:24   hub_customer_hkey → customer_hkey                        relationships test, field

models/raw_vault/sat_customer.yml
  19:24   hub_customer_hkey → customer_hkey                        relationships test, field

Change by hand
  models/marts/customers_with_orders.sql:3:5
      {{ without_ghost_customer() }} writes hub_customer_hkey here, and the name is not in this
      file: it stands in macros/without_ghost_customer.sql:3:7. The model has an error at this
      place until it is changed.

Look at
  models/raw_vault/hub_customer.yml:5:40
      description: One row per customer. hub_customer_hkey is the MD5 of customer_bk.

After the rename
  hub_customer is built incrementally and its table still has hub_customer_hkey: build it once
  with --full-refresh.
```

The order: the model that names the column, its YAML file, then every other file by path.
Inside a file by place. The third column says why an edit is not the plain one; a plain edit
has none.

What the example shows, and what a test must hold on to:

- The new name begins in `hub_customer`, and nothing upstream of it changes: the source table
  behind it keeps `hub_customer_hkey`. Line 1 of `hub_customer.sql` is the item that names the
  column: it becomes `hub_customer_hkey as customer_hkey`.
- `hub_customer.sql` line 4 is `where hub_customer_hkey not in (select hub_customer_hkey from
  {{ this }})`. The first name reads the source table and stays. The second reads the model's
  own table and changes. It gets no `as`: nothing reads the name of a subquery that is only
  compared (`in ( )`, `exists ( )`, a subquery used as one value).
- `customer_orders.sql` has three chunk filters that spell the name, on lines 3, 7 and 12. Only
  line 3 filters the hub. Lines 7 and 12 filter the satellite and the link, whose own columns
  have the same name; they stay, and so do `details.hub_customer_hkey` on line 33 and
  `links.hub_customer_hkey` on line 34.
- Line 22 copies the column into the CTE `joined` without an `as` of its own: it reads the new
  name and passes it on, so `joined` has the new column and so do the places that read it from
  `joined`, lines 39 and 47. The last select copies it too, so the column of `customer_orders`
  is renamed, and `shard_key: [hub_customer_hkey]` of `customer_orders` in `marts.yml` follows.
  `customers`, a CTE that is `select *` over the hub, passes it on as well.
- `all_keys.sql` line 5 reads the column under an `as` of its own, `hkey`: the item keeps its
  name and only its read changes.
- `customers_current` is `select * from {{ ref('hub_customer') }}`: its file has no edit, its
  column is renamed, its YAML follows, and `customer_keys`, which reads it, copies the column.
- `sat_customer.yml` spells the name five times. One is the hub's column: the `field` of the
  test that points at the hub.

Where the cursor is on a column that a model returns by name, the new name begins in that model:
`dbt-s2 rename customer_keys.hub_customer_hkey customer_hkey --dry-run`, or F2 on the item in
line 1 of `customer_keys.sql`, renames the column of `customer_keys` and nothing upstream of it:
`customers_current` and the hub keep their names.

```
Rename customer_keys.hub_customer_hkey to customer_hkey

   1 edit in 1 file
  49 other places spell hub_customer_hkey and stay: there it is another column

Proven: 1 model was read again with the edits. It returns the columns it returned before, read
from where it read them before.

Gets the new name
  customer_keys.hub_customer_hkey        named here

models/marts/customer_keys.sql
   1:8   hub_customer_hkey → hub_customer_hkey as customer_hkey   the column is named here
```

## a name inside one file

A CTE: `dbt-s2 rename models/marts/customer_orders.sql --at 1:6 hubs --dry-run`. The edits are
the places the editor highlights for the name (`reading.md`, highlights), no more and no fewer.

```
Rename the CTE customers to hubs in models/marts/customer_orders.sql

  7 edits in 1 file

Proven: the model was read again with the edits and returns what it returned before.

models/marts/customer_orders.sql
   1:6    customers → hubs
  22:9    customers → hubs
  23:9    customers → hubs
  29:26   customers → hubs
  32:10   customers → hubs
  33:49   customers → hubs
  34:45   customers → hubs
```

A column a CTE names: F2 on `order_rank`, line 45, to `nth_order`. Two edits, `31:14` where the
`as` names it and `45:19` where it is read. The new name begins in the CTE `joined`; the last
select reads it only inside `max(case when order_rank = 1 …) as last_order_ts`, so the model's
columns keep their names and nothing leaves the file. Had the last select returned it as it is
(`select order_rank from joined`), that item would have become `nth_order` too, and so would
the column of `customer_orders`, in its YAML and in every model that reads it (rule 4).

A rename inside one file reads the text on screen, saved or not. A rename that leaves the file
reads the saved project; every file it would change must be saved. A column of a CTE leaves the
file when its new name reaches a column of the model that a YAML file lists or another model
reads.

## a column in YAML only

`dbt-s2 rename sat_customer.dv_load_ts loaded_at --dry-run`. No model reads the column by name;
the satellite's own keys and its test do. The three models that read the satellite are read
again all the same: a rename is proven on every reader, edited or not. `customer_orders` reads
it with a `select *` in its CTE `details`, which passes the new name on to nobody.

```
Rename sat_customer.dv_load_ts to loaded_at

  4 edits in 2 files
  9 other places spell dv_load_ts and stay: there it is another column

Proven: 4 models were read again with the edits. Each returns the columns it returned before,
read from where it read them before.

Gets the new name
  sat_customer.dv_load_ts                   named here
  customer_orders.details.dv_load_ts        reads it with select *

models/raw_vault/sat_customer.sql
   1:65   dv_load_ts → dv_load_ts as loaded_at                     the column is named here

models/raw_vault/sat_customer.yml
   8:37   dv_load_ts → loaded_at                                   sort_key
  12:57   dv_load_ts → loaded_at                                   combination_of_columns
  20:15   dv_load_ts → loaded_at                                   column
```

## a column that a model passes on with `*`

Most models of a dbt project end with `select * from final`. In `models/marts`,
`country_names` is `with final as (select * from {{ ref('ref_country') }}) select * from
final`, with an entry in `marts.yml` that holds a contract, a primary key constraint and tests;
`country_codes` reads it by name; `country_ranked` ends with `select * from final order by
label`, and `label` is written by `as` inside the CTE; `customers_current` is `select *` over
the hub, with a `where`.

The new name begins in the model you name, and a `*` that returns the column cannot stand
there: it is written out as its columns, and this one is `c as new` (rule 3). What the model
reads, upstream of it, is not touched.

`dbt-s2 rename country_names.country_name title --dry-run`: the `*` of the last select is
written out, the model's entry in YAML follows, and `country_codes`, which copies the column,
reads the new name. `ref_country` and `final` keep `country_name`.

```
Rename country_names.country_name to title

  3 edits in 3 files
  1 place to look at
  7 other places spell country_name and stay: there it is another column

Proven: 2 models were read again with the edits. Each returns the columns it returned before,
read from where it read them before.

Gets the new name
  country_names.country_name        the * is written out
  country_codes.country_name        copies it

models/marts/country_names.sql
   4:7    * → country_code, country_name as title                  the * is written out

models/marts/marts.yml
  37:15   country_name → title                                     column

models/marts/country_codes.sql
   1:22   country_name → title

Look at
  models/marts/marts.yml:23:33
      description: The countries. country_name is the English name.
```

`dbt-s2 rename country_names.country_code iso_code --dry-run` changes the same entry in two
places: the column, and the `columns` of the constraint (`constraint columns`), which stands
before the entry's own `columns:` and must not be taken for them.

`dbt-s2 rename country_ranked.label caption --dry-run`: the model returns what `final` returns,
so the `*` is written out and `final` keeps `label`. The `order by` of the last select reads
`label` of `final` as it did and stays.

```
Rename country_ranked.label to caption

  1 edit in 1 file
  2 other places spell label and stay: there it is another column

Proven: 1 model was read again with the edits. It returns the columns it returned before, read
from where it read them before.

Gets the new name
  country_ranked.label        the * is written out

models/marts/country_ranked.sql
   5:7   * → country_code, label as caption                       the * is written out
```

F2 on `label` where `as` writes it, in the CTE, begins the new name there: the `*` of the last
select passes it on, so the model's column is renamed, and the `order by` that reads it from
`final` is written again.

```
Rename the column label to caption in models/marts/country_ranked.sql

  2 edits in 1 file

Proven: 1 model was read again with the edits. It returns the columns it returned before, read
from where it read them before.

Gets the new name
  country_ranked.final.label        named here
  country_ranked.label              reads it with select *

models/marts/country_ranked.sql
   2:42   label → caption
   6:10   label → caption
```

`dbt-s2 rename customers_current.hub_customer_hkey customer_hkey --dry-run`: the model is
`select *` over the hub, with a `where`. The `*` is written out; the hub, which it reads, is not
touched. The YAML of the model follows, and `customer_keys` copies the column. Renamed back, the
files are the fixture's, except that the `*` of `customers_current.sql` stays written out.

```
Rename customers_current.hub_customer_hkey to customer_hkey

   4 edits in 3 files
  47 other places spell hub_customer_hkey and stay: there it is another column

Proven: 2 models were read again with the edits. Each returns the columns it returned before,
read from where it read them before.

Gets the new name
  customers_current.hub_customer_hkey        the * is written out
  customer_keys.hub_customer_hkey            copies it

models/marts/customers_current.sql
   1:7    * → hub_customer_hkey as customer_hkey, customer_bk, dv_load_ts   the * is written out

models/marts/customers_current.yml
   7:19   hub_customer_hkey → customer_hkey                                 shard_key
   9:15   hub_customer_hkey → customer_hkey                                 column

models/marts/customer_keys.sql
   1:8    hub_customer_hkey → customer_hkey
```

A `final` that a macro writes (`with final as ({{ build_hash_cte(source_relation="prep_final",
…) }}) select * from final`) is read by the model's last select, upstream of X, and is not
changed: the `*` of the last select is written out. A last select that a macro writes cannot be
written out: the place is listed under *change by hand* with its reason, and the model is proven
except at that place, as `customers_with_orders` is for `without_ghost_customer()`.

Two things are refused here, because the result would really differ (the last two sentences of
"refused"). The first: the `*` hands a column the name of one that the select writes (`select
h.*, s.customer_name as customer_number from … h join … s on …`, with `hub_customer.customer_bk`
renamed to `customer_number`). The second: `select * from {{ ref('customers_current') }} a join
{{ ref('sat_customer') }} s using (hub_customer_hkey)` returns the joined column once; written
with `on` it would be returned twice, so the place under *change by hand* would not give the
model back what it returned.

A subquery in `from` that has no name is read by the select around it, by `*` or by name, as a
CTE is: it passes the new name on, and so do the items that copy it, as `select * from (select
…, row_number() over (…) as rn from …) where rn = 1` needs.

## a column that a CTE returns

F2 on a name read where a CTE returns it begins the new name in that CTE. In `customer_orders.sql`
the CTE `customers` is `select *` over the hub, and `customers.hub_customer_hkey` on line 34 is
read from it: the `*` of `customers` is written out, this one as `hub_customer_hkey as
customer_hkey`, and the hub keeps its name, as do the CTEs `details` and `links` and every
other model. What reads the CTE's column reads the new name: `joined` copies it, the last
select copies it from `joined`, and so the column of `customer_orders` is renamed, with its
`shard_key` in `marts.yml`. The chunk filter on line 3 reads the hub's column, upstream of
`customers`, and stays.

```
Rename the column hub_customer_hkey to customer_hkey in models/marts/customer_orders.sql

   8 edits in 2 files
  43 other places spell hub_customer_hkey and stay: there it is another column

Proven: 1 model was read again with the edits. It returns the columns it returned before, read
from where it read them before.

Gets the new name
  customer_orders.customers.hub_customer_hkey        the * is written out
  customer_orders.joined.hub_customer_hkey           copies it
  customer_orders.hub_customer_hkey                  copies it

models/marts/customer_orders.sql
   2:11   * → hub_customer_hkey as customer_hkey, customer_bk, dv_load_ts   the * is written out
  22:19   hub_customer_hkey → customer_hkey
  29:36   hub_customer_hkey → customer_hkey
  33:59   hub_customer_hkey → customer_hkey
  34:55   hub_customer_hkey → customer_hkey
  39:5    hub_customer_hkey → customer_hkey
  47:10   hub_customer_hkey → customer_hkey

models/marts/marts.yml
   9:19   hub_customer_hkey → customer_hkey                                 shard_key
```

## refused

Nothing is changed and the sentence is the whole answer: on standard error with exit code 1, in
the editor as the message of the rename.

`dbt-s2 rename hub_customer.hub_customer_hkey customer_bk`:

```
hub_customer already has a column customer_bk.
```

`dbt-s2 rename sat_customer.customer_name country_name`. `customer_countries.sql` reads both
tables without saying which one a column comes from:

```
After the rename, country_name at models/marts/customer_countries.sql:1:8 could be a column of
details or of countries.
```

F2 on `sat_order`, line 12 of `customer_orders_lost.sql`:

```
The CTE sat_order is written by {{ import_chunked('sat_order', 'hub_order_hkey') }} on line 9,
not in this file.
```

The others, one line each. `{…}` is filled in; nothing else varies.

```
`{new}` is not a name dbt S2 writes: use letters, digits and _, and do not start with a digit.
`{new}` is a reserved word of SingleStore.
`{name}` is its name already.
This statement already has a CTE {new}.
{new} already names a table in this select.
There is no name here to rename.
{name} is a function of SingleStore.
{name} belongs to the package {package}: only what this project defines is renamed.
{name} comes with dbt.
{seed}.{column} is named by the first line of {file}. Change it there.
{file} has an error on line {line}. Fix it first: a rename is only proven on models that are read without one.
{model} reads {relation}, whose columns are not declared: which names are this column cannot be told.
{file} has changes that are not saved. A rename that leaves the file reads the saved project.
After the rename, {name} at {file}:{line}:{column} would read {other} instead.
After the rename, {model} would return two columns named {name}, the second at {file}:{line}:{column}.
{model} returns {name} once through a * over the join using ({name}) at {file}:{line}:{column}: after the rename the join needs on, and {model} would return two columns.
The * at {file}:{line}:{column} has to be written out to rename {name}. {reason}
The item at {file}:{line}:{column} returns a column named by its own text, which the rename changes, and no AS can be added there: write AS on it first.
```

A reader that joins with `using (country_code)` cannot follow a rename of one side: the place
is listed under *change by hand* with `using ({name}) needs the column under one name in both
tables: write the join with on.`

`{reason}` is the sentence that says why the columns of the `*` are not all known, the one that
*Expand `*`* gives: `{relation} declares no columns: the list would be a guess.`, `{relation}
declares its columns in YAML, and that order need not be the table's: the list could be in the
wrong order.`, or, for a `*` that a macro writes, `This `*` is written by a macro: its columns are
not written out here.`

## a model's name

F2 on the name inside `ref('sat_order')`, or renaming the file `sat_order.sql` in the explorer.
A model that does not exist yet cannot be rendered, so this change is found by name and says
so. A name that was missed is not silent: the model that reads it has an error as soon as the
files are saved.

```
Rename the model sat_order to sat_order_v2

  3 edits in 3 files, 1 file renamed
  1 place to change by hand

Found by name, not proven: every model that reads sat_order is changed or listed below.

models/raw_vault/sat_order.sql → models/raw_vault/sat_order_v2.sql

models/marts/all_keys.sql
   7:61   sat_order → sat_order_v2                                 ref

models/marts/customer_orders.sql
  15:27   sat_order → sat_order_v2                                 ref

models/raw_vault/link_customer_order.yml
  19:26   sat_order → sat_order_v2                                 relationships test, to

Change by hand
  models/marts/customer_orders_lost.sql:9:1
      {{ import_chunked('sat_order', 'hub_order_hkey') }} reads the model, and the name is an
      argument of a macro: what else the macro makes of it is not known.
```

Changed: the argument of `ref( )` in its one- and two-argument form; the model's `name` in its
YAML entry; a YAML file named like the model is renamed with it; `to: ref('…')` of a
`relationships` test. *Every model that reads it is changed or listed* is checked against the
project: a model that depends on the renamed one and has neither an edit nor a line under
*change by hand* gets that line, with `reads the model, and no ref('{name}') is written in the
file.`

## a macro's name

F2 on `import_chunked` where it is defined (`macros/import_chunked.sql`, `2:10`) or called
(`customer_orders_lost.sql`, `9:4`). Found by name in the Jinja of every file of the project:
models, macros, tests, snapshots, analyses. A string that holds the name
(`adapter.dispatch('…')`, a hook in `dbt_project.yml`) is listed under *look at*.

```
Rename the macro import_chunked to import_cte

  2 edits in 2 files

Found by name, not proven: every call of import_chunked in the Jinja of this project.

macros/import_chunked.sql
   2:10   import_chunked → import_cte

models/marts/customer_orders_lost.sql
   9:4    import_chunked → import_cte
```

## expand `*`

On a `*`, offered as *Expand `*` to 3 columns*. Line 2 of `customer_orders.sql`,
`    select * from {{ ref('hub_customer') }}`, becomes

```
    select
        hub_customer_hkey,
        customer_bk,
        dv_load_ts
    from {{ ref('hub_customer') }}
```

When the `*` is the whole select list: one column per line, four spaces deeper than its
`select`, and what follows the list starts a new line under the `select`. When it shares the
list with other items, the columns take its place on its line, separated by `, `. A `t.*`
writes `t.` before every column; a `*` over more than one table writes each column with its
table. Proven: the model returns the same columns in the same order from the same places.

Not offered where the columns are not all known. In the menu *Refactor* it stands greyed out
with the reason:

```
{relation} declares no columns: the list would be a guess.
```

## qualify columns

In a select that reads more than one table, offered as *Add the table name to 2 columns*.
Line 1 of `customer_countries.sql`, `select customer_name, country_name`, becomes

```
select details.customer_name, countries.country_name
```

Only names that one table has. A name in `using ( )` stays. Proven as above.

## columns in YAML

On a model whose YAML entry lists fewer columns than the model returns, offered in the model
and in its YAML file as *Add 1 column to customers_current.yml*. After line 11 of
`models/marts/customers_current.yml`:

```
      - name: dv_load_ts
        description: ""
```

An entry is written the way its neighbours are: `description: ""` when a column of that model
has a description, `data_type` when one has a data type and the type is known. Columns are
added in the order the model returns them, after the last one listed.

On a model without a YAML entry, offered as *Describe customer_keys in customer_keys.yml*. The
new file, `models/marts/customer_keys.yml`:

```
version: 2

models:
  - name: customer_keys
    description: ""
    columns:
      - name: hub_customer_hkey
        description: ""
      - name: customer_bk
        description: ""
```

Where: a file named like the model, next to it. Only when the folder has exactly one YAML file
with a `models:` list does the entry go to the end of that list instead. `data_type` is written
for every column only when the model's contract is enforced.

## declare sources

*Add Source* and *Add Missing Sources* write the tables a project reads into a YAML file of
its folders of models, as one change the Sources tab shows beside the tables. Nothing is written
before the person says yes, and nothing is read from the warehouse to write it: the columns
are the ones dbt S2 already holds from the last time it was live.

The edit splices lines into the file as it is. What is not a source is not touched, and
neither is a comment or a blank line. A table goes where its neighbours are written, at their
indent. The titles, one table, several tables in one file, several files:

```
Declare raw.invoices in models/sources.yml
```

```
Declare 3 tables in models/sources.yml
Declare 4 tables in 2 files
```

Four shapes of file. The source is in the file already: the table goes at the end of its
`tables:`, written as the tables above it, with the columns the warehouse gave when the file
writes columns (and their `data_type` when the file writes it):

```
      - name: invoices
        columns:
          - name: invoice_id
            data_type: bigint
          - name: amount
            data_type: decimal(18,2)
```

The file has `sources:` and not this source: a new entry at the end of the list, with the keys
its neighbours write. SingleStore has no schema level, so a project writes `database:` and
`schema:` with the same value:

```
  - name: shop
    database: raw_shop
    schema: raw_shop
    tables:
      - name: orders
```

A YAML file without `sources:` gets the section appended, after a blank line:

```

sources:
  - name: raw
    database: raw_vault
    schema: raw_vault
    tables:
      - name: invoices
```

A file that does not exist is created with `version: 2` and the list, `database:` and
`schema:` both written:

```
version: 2

sources:
  - name: raw
    database: raw_vault
    schema: raw_vault
    tables:
      - name: invoices
```

Refused, each with one sentence that says where to add the table by hand. The sentences name
the file as the project writes its path:

```
models/brackets.yml lists its sources in brackets: add the table there by hand.
models/brackets.yml writes the source raw in brackets: add the table there by hand.
models/brackets.yml lists the tables of raw in brackets: add the table there by hand.
models/anchors.yml uses a YAML anchor or alias in its sources: add the table there by hand.
macros/sources.yml is not in a folder of models, where sources are declared.
models/sources.txt is not a YAML file: sources are declared in .yml or .yaml files.
raw.hub_customer is declared already in models/sources.yml.
The table name "a\nb" is not one plain line of text.
models/linked.yml is a link to a file outside the project, and dbt S2 does not write there.
models/pipe.yml cannot be read as text.
```

The light bulb on a table nothing near names, a hint of `unknown-table`:

```
Add raw_vault.invoices as a source…
```

## convert to model

*Convert to dbt Model* writes every table of a file that the project has, written by its name,
as `ref()` (a model, a seed or a snapshot) or `source()` (a source). Names that Jinja wrote
stay. The model is rendered again with the edits: every render has to compile to the same query,
the names compared exactly, a name without its database as the default database. A place that
does not hold stays as it was written, and the answer says so.

What is said when something was written, and when nothing was:

```
Wrote 1 table as ref().
Wrote 2 tables as source().
Wrote 3 tables as ref() or source().
No table is written as ref() or source().
```

When a place stays:

```
Wrote 1 table as ref(). Left as written: RAW_VAULT.hub_customer on line 3 (it would compile to other SQL).
```

Scratch SQL, an untitled editor or a `.sql` file outside the folders of models, is made the
text of a model: one statement that is a select, written with its closing `;` left out. Its
tables are written the same way and proven without the engine, by filling `ref` and `source`
in again and reading the same tree. What is refused, each with its sentence:

```
There is no SQL statement here to make a model of.
A model is one select, and this has 2 statements.
A model is one select, and this statement is not one: it starts with `insert`.
This SQL has an error on line 2. Fix it first: a model is only made from SQL that reads.
A Jinja tag of this SQL is not closed. Close it first: a model is only made from SQL that reads.
macros/import_chunked.sql is not a model of the project: Convert to dbt Model works on a model, or on SQL outside the project.
```

## describe

The Documentation tab saves what a person typed as one edit of the properties file, made at
once, with no preview, and saved by the tab. Only a description that differs from what the
file says is written, and nothing else in the file moves: not a comment, a blank line, the
line ends (`\r\n` stays), a byte order mark or a line the edit does not touch. The YAML is
read line by line and never read and written back.

The title of the change: where the entry stands, then where an entry goes when the model has
none, as *Describe customer_keys in customer_keys.yml* puts it (the one `models:` list of the
folder, else a file named like the model):

```
Describe hub_customer in hub_customer.yml
Describe customer_keys in customer_keys.yml
Describe customer_keys in customers_current.yml
```

What the tab says afterwards:

```
Wrote 1 description to models/raw_vault/hub_customer.yml.
Wrote 3 descriptions to models/raw_vault/hub_customer.yml.
Nothing to write: the descriptions are as the project has them already.
```

A description is replaced over its whole value, whether it was written bare, in single or
double quotes, over several lines, or as a block (`|`, `|-`, `>`, `>-`); a comment after it
stays. A key the entry does not have is added after its `- name:` line, at the indent of the
keys. A text of one line is written bare when YAML reads it back as it is, else in double
quotes; a text with line breaks is a `|-` block two columns in from its key, and where a block
would not keep it as it is, one line in double quotes with `\n`. An empty text is `""`, and
nothing at all where there is no key. `hub_customer.yml` after a save of the description of
the model (two lines), of `customer_bk` (`yes`) and of `dv_load_ts` (empty):

```
version: 2

models:
  - name: hub_customer
    description: |-
      One row per customer.
      hub_customer_hkey is the MD5 of customer_bk.
    config:
      materialized: incremental
      unique_key: hub_customer_hkey
      shard_key: [hub_customer_hkey]
      sort_key: [dv_load_ts, hub_customer_hkey]
    columns:
      - name: hub_customer_hkey
        description: The key every satellite and link of the customer carries.
        data_type: char(32)
        data_tests:
          - unique
          - not_null
      - name: customer_bk
        description: "yes"
        data_type: varchar(40)
      - name: dv_load_ts
        description: ""
        data_type: datetime(6)
```

A column the entry does not list yet is added as *Add 1 column to customers_current.yml* adds
it, with its description. A model without an entry gets one where *Describe customer_keys in
customer_keys.yml* puts it, listing every column the model returns, with what was typed in
it:

```
version: 2

models:
  - name: customer_keys
    description: One row per customer.
    columns:
      - name: hub_customer_hkey
        description: ""
      - name: customer_bk
        description: The customer number.
```

Refused, each with one sentence that says where to change the description by hand. The
sentences name the file as the project writes its path:

```
models/marts/braces.yml writes the entry of braced in braces: change its descriptions there by hand.
models/marts/brackets.yml writes the columns of bracketed in brackets or braces: change their descriptions there by hand.
models/marts/anchors.yml uses a YAML anchor or alias in the entry of anchored: change its descriptions there by hand.
models/marts/linked.yml is a link to a file outside the project, and dbt S2 does not write there.
models/marts/lists.yml lists its models in brackets: add the entry of listed there by hand.
models/marts/customer_keys.yml exists already and has no list to put the entry of customer_keys in: add it there by hand.
nobody is not a column of customer_orders: the model does not return it and its properties file does not list it.
hub_customer_hkey is named twice in what is to be saved.
The description of hub_customer is written with Jinja or in a form dbt S2 does not rewrite, so it cannot be changed from here: change it in models/raw_vault/hub_customer.yml.
The description of customer_bk is written with Jinja or in a form dbt S2 does not rewrite, so it cannot be changed from here: change it in models/raw_vault/hub_customer.yml.
The description of customer_bk is 8193 bytes long: a description is at most 8192 bytes.
The description of customer_bk has a control character: only line feeds and tabs are written.
2001 columns are named, and one save writes 2000 at most.
The column name "a\nb" is not one plain line of text.
model.rename_vault.nowhere is not a model or snapshot of this project, so there is nothing to describe in it.
```

A description written with Jinja (`{{ doc('x') }}`) is shown as dbt renders it and cannot be
changed from here. Nothing of this is read from the warehouse.

## in the editor

- F2, a name, Enter. A change inside one file is applied at once. A change that leaves the
  file opens the editor's preview of the edits first, under the first line of the report
  (`Rename hub_customer.hub_customer_hkey to customer_hkey`) and its counts. A `*` that the
  rename writes out stands in the preview in a group of its own, `The * is written out`, so
  that the reason is on its edit as it is in the third column of the report.
- After a change with places under *change by hand* or *look at*, one message:
  `Renamed. 1 place to change by hand, 1 to look at.` with *Show*, which lists the places with
  their reasons and jumps to each.
- The other changes are code actions: on the light bulb where a problem offers them, and in
  the menu *Refactor*. One that cannot be offered stands there greyed out with its reason.

## further sentences

Written while the crate was built, where the sections above had none; `{x}` is filled in.

Refusals:

```
{model} already has a column {column}.
There is a model {new} already.
There is a macro {new} already.
After the edits {file} does not render: {message}
After the rename, {model} would not return what it returned before, at {file}:{line}:{column}.
After the rename, {name} at {file}:{line}:{column} would not be a column of anything the select reads.
After the rename, {name} at {file}:{line}:{column} would name a column that {model} does not return.
There is no `*` here to expand.
This `*` is written by a macro: its columns are not written out here.
There is no select here.
This select reads one table: its columns need no table name.
Every column here has its table name.
{model} returns no column that is known.
{file} lists every column of {model}.
```

Places to change by hand, each ending in the same sentence:

```
{call} writes {name} here, and the name is not in this file. The model has an error at this place until it is changed.
{call} writes {name} here, and the name is not in this file: the macro {macro} builds it. The model has an error at this place until it is changed.
{call} writes {name} here, and changing its argument does not give what it gave before. The model has an error at this place until it is changed.
{call} writes {name} here. The model has an error at this place until it is changed.
{name} is written here, and it does not mean {name} in every rendering of this place. The model has an error at this place until it is changed.
{name} is the renamed column of one table and another column of the other here. The model has an error at this place until it is changed.
```

A note, for a column of a source (`{table}` is `source.table`):

```
{table} is a table of the warehouse and still has {name}: rename the column there too.
```

The proof and the count of other places in the singular, and with a place to change by hand:

```
Proven: 1 model was read again with the edits. It returns the columns it returned before, read from where it read them before.
Proven: 1 model was read again with the edits. It returns the columns it returned before, read from where it read them before, except at the place to change by hand.
1 other place spells {name} and stays: there it is another column
```

Titles and headers:

```
Rename the alias {old} to {new} in {file}
Rename the column {old} to {new} in {file}
Add {n} columns to {file}
Add the table name to 1 column
New file {path}
```

Reasons in the third column of an edit, besides those above: `index columns`, `{key} in config()`,
`name`, `column_name`, `the * is written out` (a `*` that names the renamed column, written as its
columns), `{model} keeps its column` (a computed item with no `as` of its own: its name would
change with its text, so it gains an `as` with the old text).

In the editor, as built (written while it was wired). The preview's group is labelled with the
report's first line; its description is the counts on one line, joined by ` · `, and for a model
or macro rename ends with `found by name, not proven`. Each place to change by hand or to look at
stands in the preview as an unchecked item that changes nothing, labelled with the place and its
reason:

```
Change by hand: models/marts/customers_with_orders.sql:3:5
Look at: models/marts/customers_current.yml:7:22
This line changes nothing: the checked edits are the rename.
```

The last line stands alone when there is no such place, so that the preview still opens. The
message after a change, when only one kind of place is left, or only notes:

```
Renamed. 1 place to change by hand.
Renamed. 1 place to look at.
Renamed. {note}
```

In the list *Show* opens, each row is described as `change by hand`, `look at` or
`After the rename`. A change that cannot be offered stands greyed out in *Refactor* only, titled
`Expand `*``, `Add the table name to the columns` or `Add the columns of {model} to YAML`, with
its reason. Without being asked the light bulb offers only what is about the place of the cursor
(a `*`, a YAML entry, a selection) or what a problem offers (`select-star`, `ambiguous-column`,
`yaml-column`); everything is in *Refactor*.

Written after the review of 7 December. A place where the old name is spelled is one of three
things: an edit, a listed place (*change by hand* or *look at*), or another column, counted in
`{n} other places spell {name} and stay`. It counts as another column only where a traced model
reads or names another column, or where a YAML key says it is a column of something that keeps
the name. Every other spelling is a place to look at, with the kind of its file as the reason,
printed under the line:

```
This model has an error, so what the name means here is not known.
This file defines a macro. What the name means here depends on where the macro is called.
This file is a singular test. dbt S2 does not trace tests, so what the name means here is not known.
This file is an analysis. dbt S2 does not trace analyses, so what the name means here is not known.
This file is not a model that dbt S2 traces, so what the name means here is not known.
```

More places to change by hand (a package's model, a linked file, a snapshot, a name in a macro's
arguments or in a `{% set %}`):

```
{model} belongs to the package {package} and reads {name} here: a rename does not change a package. The model has an error at this place until it is changed.
{model} belongs to the package {package} and reads the model: a rename does not change a package.
{file} is a link to a file outside the project, and a rename does not write there: change {old} to {new} here.
{snapshot} is a snapshot and reads {name} here: dbt S2 does not change the select of a snapshot. The snapshot has an error at this place until it is changed.
{call} writes {name} here, and the name is in its arguments, where dbt S2 does not change it. The model has an error at this place until it is changed.
{call} writes {name} here, and the name stands in the {% set %} at {file}:{line}:{column}. The model has an error at this place until it is changed.
```

More refusals. The last two are those of *Expand `*`*, *Add the table name* and the YAML changes,
which are no renames:

```
There is a seed {new} already.
{file} exists already.
{file} lists the columns of {model} in brackets: add them there by hand.
{relation} declares its columns in YAML, and that order need not be the table's: the list could be in the wrong order.
{file} has an error on line {line}. Fix it first: a change is only proven on models that are read without one.
After the change, {model} would not return what it returned before, at {file}:{line}:{column}.
```

One more reason in the third column of an edit: `indexes in config()`.

In the editor. A rename is answered from the last reading of the project, so one asked before a
save was read is refused, as is a file rename; and a file renamed in the explorer whose refs
could not be changed says so:

```
{file} changed since dbt S2 last read the project. Try again once it is read.
No ref was changed for this rename: {refusal}
{file} is renamed, and no ref('{old}') was changed: {refusal}
```

On the command line, `dbt-s2 rename` checks every file before it writes the first one, and puts
back what it wrote when a later write fails:

```
cannot write {file}: {error}. Nothing was written.
{file} exists already. Nothing was written.
{cause}. What was written before was put back: nothing is changed.
{cause}. These files could not be put back and hold the new text: {files}
```

## To verify when this is built

- Every place of the first report against the real engine's rendering of `rename_vault`, not
  only against the renderer the crate's tests use.
- That the files after the first rename give no new problem and no new lint finding except at
  the place to change by hand, and that `dbt-s2 lint` on them is otherwise word for word what
  it was.
- That renaming back gives the files of the fixture, byte for byte. Measured while it was wired:
  it does for `dv_load_ts`, `amount`, a CTE and a model file; not for the hub key, because after
  the first rename `customers_with_orders.sql` has its place to change by hand, and a rename is
  refused while a file it changes has an error. After that place is changed by hand, it does.
  A `*` that the first rename wrote out (`customers_current.sql`) stays written out.
- The count *20 other places*: 50 whole-word places in the project's `.sql` and `.yml` files,
  less the 28 edits, the macro's own line and the description.
- Whether the editor's preview can show a place that is not an edit; if not, the message with
  *Show* is the only place the two lists appear.
