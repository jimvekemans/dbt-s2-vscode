# Errors as you type: the texts a user reads

Golden texts for the editing core (L1). Tests compare against these blocks verbatim (the text
inside each fence). Names come from the `lint_vault` fixture; unless a case says otherwise the
file is `models/marts/customer_orders.sql`, changed in the editor and **not saved**. Words that
never appear in any of them: draft, token, AST, parse tree, scope, lineage, rendered.

What the user sees follows four rules.

1. **The same answer before and after saving.** For a file whose text did not change, what is
   underlined while typing is what is underlined after a save, at the same places.
2. **One error per broken statement,** at the place a person would look: where text is missing
   or wrong, not where the parser gave up.
3. **Nothing about what is not known.** A column is only called unknown when every input it
   could come from has all its columns known. Nothing is said about text inside a Jinja call
   that changed since the last save.
4. **An error under the cursor waits.** A problem at the place of the last change shows after one
   second without a key; every other problem within 300 ms of the last key.

A diagnostic has a code, a severity, one message, a place, and sometimes a fix (a light-bulb
action). `error` is what SingleStore refuses for certain. `warning` builds wrong or fails for
all we know. `hint` is advice. Positions are `line:column-line:column`, 1-based, end exclusive.

## codes

```
sql-syntax            error    the statement cannot be read
unknown-column        warning  a column none of the inputs has
ambiguous-column      warning  a column more than one input has
unknown-table         warning  a name after FROM or JOIN that is no CTE, model or source
not-a-ref             warning  a model read by its table name instead of through ref()
not-a-source          warning  a source table read by its table name instead of through source()
jinja                 error    a Jinja tag that is not complete or does not render
unsupported-function  error    a function SingleStore refuses in a query
argument-count        error    a function called with a number of arguments it never takes
unsupported-syntax    error    a form of SQL that SingleStore refuses
```

## unknown-column

Line 34, `links.hub_customer_hkey` typed as `links.hub_custmer_hkey`. Place `34:25-34:41`.

```
`links` has no column `hub_custmer_hkey`. Did you mean `hub_customer_hkey`?
```

Fix:

```
Change to `hub_customer_hkey`
```

Line 26, `orders.amount` typed as `amont`. Place `26:9-26:14`. Five inputs, one near match.

```
No input of this select has a column `amont`. Did you mean `amount`, from `orders`?
```

Fix:

```
Change to `amount`
```

Line 39, `hub_customer_hkey` typed as `customer_key` (one input, nothing near). Place `39:5-39:17`.
No fix.

```
`joined` has no column `customer_key`. Its columns: `hub_customer_hkey`, `customer_bk`, `customer_name`, `country_name`, `amount`, `order_ts`, `order_rank`.
```

More than eight columns are not listed: the sentence then ends after the first.

```
`joined` has no column `customer_key`.
```

In `models/staging/stg_orders_stream.sql` (`select * from` a source whose columns are not
declared), `select no_such_column from …` gives no diagnostic at all.

## ambiguous-column

Line 29, `customers.hub_customer_hkey` typed as `hub_customer_hkey`. Place `29:26-29:43`.

```
`hub_customer_hkey` is a column of `customers`, `details` and `links`. Say which one.
```

Fixes, one per input, at most three:

```
Qualify as `customers.hub_customer_hkey`
```

## unknown-table

Line 32, `from customers` typed as `from custmers`. Place `32:10-32:18`.

```
There is no CTE, model or source named `custmers` here. Did you mean the CTE `customers`?
```

Fix:

```
Change to `customers`
```

Nothing near: no question, no fix, severity `hint`.

```
`archive.old_orders` is no CTE, model or source of this project, so dbt does not know this model reads it.
```

## not-a-ref

Line 2, `{{ ref('hub_customer') }}` replaced by `hub_customer`. Place `2:19-2:31`.

```
`hub_customer` is a model of this project. Read it through `{{ ref('hub_customer') }}`, or dbt will not build it first.
```

Fix:

```
Wrap in ref()
```

## not-a-source

Line 2, `{{ ref('hub_customer') }}` replaced by `raw_vault.hub_customer`, a table the project
declares as a source. Place `2:19-2:41`. The fix writes the call that declares it.

```
`raw_vault.hub_customer` is a source table of this project. Read it through `{{ source('raw', 'hub_customer') }}`, or dbt does not know this model reads it.
```

Fix:

```
Wrap in source()
```

## sql-syntax

A comma is missing. Line 26, `orders.amount,` typed without its comma. Place `26:16-26:22`
(the last word before the gap).

```
A comma is missing after `orders.amount`.
```

A comma too many. Line 31, `) as order_rank` typed as `) as order_rank,`. Place `31:24-31:25`.

```
Remove the comma before `from`, or add a column after it.
```

Something is missing. Line 36 typed up to `left join countries on`. Place `36:25-36:27`.

```
Something is missing after `on`.
```

A parenthesis is not closed. The `)` of line 37 removed. Place `38:1-38:7`, with the `(` of line
20 (`20:11-20:12`) as a related place.

```
Expected `)` before `select`: the `(` on line 20 is not closed.
```

Related place:

```
This `(` is not closed.
```

A parenthesis too many. Line 37 typed as `))`. Place `37:2-37:3`.

```
This `)` closes nothing.
```

A misspelt keyword. Line 38, `select` typed as `selct`. Place `38:1-38:6`.

```
`selct` is not SQL here. Did you mean `select`?
```

Fix:

```
Change to `select`
```

Anything else keeps the parser's own words, at the word it stopped on:

```
SQL syntax error: expected end of statement, found `over`
```

A scratch file with `select 1; selct 2; select 3 from; select 4` has exactly two errors, on
`selct` (place `1:11-1:16`) and on the `from` nothing follows (place `1:29-1:33`); the first and
last statements are fine.

```
Something is missing after `from`.
```

## jinja

Line 2 typed up to `select * from {{ ref('hub_customer') `. Place `2:19-2:21` (the opening).

```
This `{{` is not closed.
```

A call to a macro that does not exist, `{{ chunk_were('hub_customer_hkey') }}` on line 3. Place
`3:8-3:18`.

```
There is no macro `chunk_were`. Did you mean `chunk_where`?
```

Fix:

```
Change to `chunk_where`
```

While a Jinja error stands, the SQL of the file is not checked, and the status bar tooltip of the
file says:

```
SQL checks wait until the Jinja of this file is complete.
```

## unsupported-function

A function SingleStore knows by name and refuses in a query. Severity `error`; the place is the
name. In a scratch file, `select cume_dist() over (order by amount) from analytics.sat_order`.
Place `1:8-1:17`.

```
SingleStore does not support the window function `cume_dist`.
```

`select collect(order_ts) from analytics.sat_order`. Inside the body of a `create procedure`
the same call is not a problem.

```
`collect` only works inside a stored procedure on SingleStore.
```

## argument-count

A function of SingleStore called with a number of arguments it never takes, whatever they are.
Severity `error`; the place is the name. Line 44, `sum(amount)` typed as `sum(amount, 2)`.
Place `44:5-44:8`.

```
`sum` takes 1 argument, not 2.
```

In a scratch file, `select nullif(amount) from analytics.sat_order`:

```
`nullif` takes 2 arguments, not 1.
```

`select substring(customer_bk, 1, 2, 3) from analytics.hub_customer`:

```
`substring` takes 2 or 3 arguments, not 4.
```

Nothing is said about a name the catalogue does not hold (it may be a function of your own
database), about a count that was not measured as refused, or about a call inside a Jinja call
that changed since the last save.

## unsupported-syntax

A form SingleStore refuses as a syntax error, that other databases accept. Severity `error`;
the place is the form itself (for a join without `on`, the table that lacks it). Each of the
forms below was refused by SingleStore when it was measured. The same words in a form it
accepts are no problem: `group by rollup (…)`, `like`, `column::key`, `limit`, `create view`,
`create or replace procedure`, a `join` or `cross join` without `on`. Each fenced block is one
whole message. In a scratch file:

`select hub_order_hkey, sum(amount) from analytics.sat_order group by hub_order_hkey with rollup`.
Place `1:85-1:96`.

```
SingleStore does not accept `with rollup`. Write `group by rollup (a, b)` instead, with your columns in the brackets.
```

`select customer_bk from analytics.hub_customer where customer_bk ilike 'a%'`. Place `1:66-1:71`.

```
SingleStore does not accept `ilike`. Write `like`, with `lower()` around both sides if capital letters must not count.
```

`select hub_order_hkey from analytics.sat_order qualify row_number() over (order by order_ts) = 1`.
Place `1:48-1:55`.

```
SingleStore does not accept `qualify`. Compute the window function in a subquery or CTE, then filter on that column with `where` in the select that reads it.
```

`select customer_bk -> '$.name' from analytics.hub_customer`. Place `1:20-1:22`.

```
SingleStore does not accept `->`. To read a key of a JSON column write `column::key`.
```

`select customer_bk ->> '$.name' from analytics.hub_customer`. Place `1:20-1:23`.

```
SingleStore does not accept `->>`. To read a key of a JSON column as text write `column::%key`.
```

`create or replace table archive_orders (amount int)`. Place `1:8-1:18`.

```
SingleStore does not accept `create or replace table`. Write `drop table if exists` with the name of the table, then `create table`.
```

`create or replace view archive_orders as select amount from analytics.sat_order`. Place `1:8-1:18`.

```
SingleStore does not accept `create or replace view`. Write `create view`, or `alter view` to change a view that exists.
```

`select top 10 amount from analytics.sat_order`. Place `1:8-1:11`.

```
SingleStore does not accept `top`. Write `limit` and the number of rows at the end of the select.
```

`select amount from analytics.sat_order fetch first 10 rows only`. Place `1:40-1:45`.

```
SingleStore does not accept `fetch`. Write `limit` and the number of rows at the end of the select.
```

`select h.customer_bk from analytics.hub_customer h left join analytics.sat_order o`. Place
`1:62-1:83`.

```
SingleStore does not accept `left join` without `on`. Write `on` and the condition that matches the rows, or `using` and the shared column.
```

No fix is offered. Nothing is said about a variant nobody measured: `left outer join`,
`right join` and `full join` without `on`, a join of a subquery or a table function without `on`,
`top (10)`, and `create or replace` of a reference, temporary or external table. A form that
Jinja writes is said too: see the next section.

## unsupported-syntax-from-jinja

The same forms, in the SQL that Jinja writes: a macro's SQL, or a tag whose text holds the form
(`{{ "customer_bk ilike 'x'" }}`). The model is checked as it renders, so the place is the Jinja
call or tag that wrote the form, never a part of it, and the message of the form is followed by
the call, as for any other problem of the SQL a macro writes (`sql-syntax` has the same). No fix
is offered. Each fenced block is one whole message. In a model:

`where {{ "customer_bk ilike 'x'" }}`:

```
SingleStore does not accept `ilike`. Write `like`, with `lower()` around both sides if capital letters must not count. (in the SQL that `"customer_bk ilike 'x'"` renders to)
```

`{{ windowed() }}`, a macro that writes `qualify row_number() over (order by hub_customer_hkey) = 1`:

```
SingleStore does not accept `qualify`. Compute the window function in a subquery or CTE, then filter on that column with `where` in the select that reads it. (in the SQL that `windowed()` renders to)
```

`{{ open_join() }}`, a macro that writes `left join analytics.sat_order o`:

```
SingleStore does not accept `left join` without `on`. Write `on` and the condition that matches the rows, or `using` and the shared column. (in the SQL that `open_join()` renders to)
```

`left join {{ ref('hub_customer') }} o` with no `on`: the table that lacks it is the `ref`:

```
SingleStore does not accept `left join` without `on`. Write `on` and the condition that matches the rows, or `using` and the shared column. (in the SQL that `ref('hub_customer')` renders to)
```

## words an environment variable gave

SQL that a tag writes from the environment is never quoted in a problem: not what `env_var`
returns, not a variable defined from it, not what YAML wrote from it that the tag reads
(`model`, `node`, `graph`, `config.get`), and not any SQL that holds the value of a variable the
project names. The problem is placed on the tag, and says which tag wrote the words it would
have quoted. SQL the person wrote is still quoted, also after such a tag.

`select {{ model.config.docs.node_color }} 1 from x`, with `docs.node_color` set from the
environment. Place `1:8-1:42` (the tag).

```
A comma is missing after the value that `model.config.docs.node_color` renders to.
```

`select {{ config.get('tags')[0] }} 1 from x`, with `tags` set from the environment.

```
A comma is missing after the value that `config.get('tags')[0]` renders to.
```

`select {{ model.tags | join(',') }} 1 from x`, with `tags` set from the environment.

```
A comma is missing after the value that `model.tags | join(',')` renders to.
```

`select {{ var('broken_tok') }} 1 from x`, with the variable defined from the environment.

```
A comma is missing after the value that `var('broken_tok')` renders to.
```

`select {{ env_var('DBT_S2_HOVER_TOKEN') }} 1 from x`.

```
A comma is missing after the value that `env_var('DBT_S2_HOVER_TOKEN')` renders to.
```

`select {{ var('held_via') }} 1 from x`, where nothing says that the variable reads the
environment, but what it renders to is the value of a variable the project names.

```
A comma is missing after the value that `var('held_via')` renders to.
```

The same problem in SQL the person wrote, with no tag, or after such a tag, keeps its words:

```
A comma is missing after `hub_customer_hkey`.
```

A tag that read nothing from the environment keeps its words and says where they come from:

```
A comma is missing after `zz_word`. (in the SQL that `plain_word()` renders to)
```

One of the forms SingleStore refuses (`ilike`, `qualify`, `left join` without `on`, …) in SQL
that a tag wrote from the environment is said without the SQL, as any other problem there.
`where {{ env_var('DBT_S2_HOVER_FORM') }}`, the variable holding `hub_customer_hkey ilike '…'`:

```
SingleStore does not accept the value that `env_var('DBT_S2_HOVER_FORM')` renders to. Write `like`, with `lower()` around both sides if capital letters must not count.
```

## also said

Texts for cases the examples above do not reach. Each fenced block is one whole message.

A parenthesis is not closed and nothing follows it:

```
Expected `)` at the end: the `(` on line 1 is not closed.
```

A near column that more than one input has (at most three inputs are named):

```
No input of this select has a column `hub_customer_hkeyy`. Did you mean `hub_customer_hkey`, from `customers`, `details` or `links`?
```

An unknown table with a model near it. The fix is ``Change to `{{ ref('hub_customer') }}` ``:

```
There is no CTE, model or source named `hub_custmer` here. Did you mean the model `hub_customer`?
```

An unknown table with a source table near it. The fix is ``Change to `{{ source('raw', 'orders') }}` ``:

```
There is no CTE, model or source named `raw.ordrs` here. Did you mean the source `raw.orders`?
```

A block that is not closed, a closing tag without its block, and a comment that is not closed:

```
This `{% for %}` has no `{% endfor %}`.
```

```
This `{% endfor %}` closes nothing.
```

```
This `{#` is not closed.
```

A macro that does not exist, with no name near it (no fix):

```
There is no macro `zzz`.
```

In a scratch file, a `ref` or `source` that names nothing (fix `Change to …` when a name is near):

```
There is no model `hub_custmer`. Did you mean `hub_customer`?
```

```
There is no source table `raw.ordrs`. Did you mean `raw.orders`?
```

In a scratch file, any other Jinja tag (severity `hint`, on the tag; the SQL around it is still
checked):

```
In a scratch file only `ref` and `source` are filled in; this tag is read as a placeholder.
```

The same hint when the file has more such tags: it is said once, on the first of them.

```
In a scratch file only `ref` and `source` are filled in; this tag and 3 more are read as placeholders.
```
