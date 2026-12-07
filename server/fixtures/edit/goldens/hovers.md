# Hover: the card under the mouse

Golden cards for hover (L3). Tests compare against these blocks verbatim, after removing link
targets: `[name]` here is a link to where that name is defined. A block is the text between two
lines of four backticks, because a card can hold a three-backtick `sql` block of its own. Names
come from the `lint_vault` fixture, whose source columns carry types. Unless a case says otherwise
the file is `models/marts/customer_orders.sql`. The same card is shown in the panel beside a
completion item.

Rules that hold for every card:

1. **The first line says what the thing is:** its name in bold, then at most three facts
   separated by ` · `. A person who reads only that line knows what they are pointing at.
2. **Then the one thing they most likely came for:** a column's origin, a table's columns and
   keys, a function's parameters, what a macro renders to here. Never more than twelve lines. A
   list of columns (of a table, a CTE, a `*`) stops at twelve, because a list that is complete
   answers "does it have this column?" and a cut one cannot; every other list stops at five. A
   list that stops says how many more there are.
3. **Every model, source, column and file named is a link.**
4. **Nothing is guessed.** A type that is not known is left out of the first line, and the card
   of a column says so once. A row count or a key of a real table appears only when it was read
   from the warehouse, with its age.
5. **The same card before and after saving,** and on every place the thing is named: its
   definition, a use, the YAML, a completion item.
6. **No card is better than a card that says nothing.** Plain SQL words (`select`, `from`, `and`)
   have none. Words whose meaning is SingleStore's own do.

## column

Line 44, `total_amount`: a column this model returns.

````
**total_amount** · aggregated · decimal(40,2)

```sql
sum(amount)
```

Comes from
- [raw.sat_order.amount]

Feeds no columns downstream
````

Line 26, `amount` in `orders.amount`: a column read from an input. The line "Read from" is new;
it is left out when the input is itself the source the column comes from.

````
**amount** · copied · decimal(18,2)

Read from [orders], which takes it from [sat_order.amount]

Comes from
- [raw.sat_order.amount]
````

Line 45, `last_order_ts`: three lines of expression at most, then ` …`.

````
**last_order_ts** · aggregated · datetime(6)

```sql
max(case when order_rank = 1 then order_ts end)
```

Comes from
- [raw.sat_order.order_ts]

Feeds no columns downstream
````

A column whose type is not known (line 31 `order_rank` would be one if `row_number` were not in
the function catalogue):

````
**order_rank** · window

```sql
row_number() over (
    partition by customers.hub_customer_hkey
    order by orders.order_ts desc …
```

Type not known offline.
````

A name no input has (line 26 typed as `orders.amont`, not saved): the card is the diagnostic's own
sentence, so the two never disagree. It is given only while the problem itself is not shown (it
waits under the cursor, or errors while typing are off): the editor puts a shown problem's
sentence in the hover already, and the same sentence never stands there twice.

````
`orders` has no column `amont`. Did you mean `amount`?
````

## star

Line 2, the `*` of `select * from {{ ref('hub_customer') }}`.

````
**\*** · 3 columns of [hub_customer]

hub_customer_hkey, customer_bk, dv_load_ts
````

In `models/staging/stg_orders_stream.sql`, the `*` over a source without declared columns:

````
**\*** · every column of [raw.orders_stream]

Its columns are not declared, so the columns of this model are not known either.
Declare them in [models/sources.yml], or go live to read them from the warehouse.
````

## cte

Line 34, `links` after `join` (the same card on line 9, where it is defined).

````
**links** · CTE · 4 columns

link_customer_order_hkey, hub_customer_hkey, hub_order_hkey, dv_load_ts

Reads [link_customer_order] · read by [joined]
````

Line 46, `joined` after `from`: read by the last select of the file.

````
**joined** · CTE · 7 columns

hub_customer_hkey, customer_bk, customer_name, country_name, amount, order_ts, order_rank

Reads [customers], [details], [links], [orders], [countries] · read by the final select
````

## alias

`models/marts/dim_customer.sql`, line 2, `customers` in `customers.hub_customer_hkey`: a name
given with `as`. The card is the card of what it stands for, and says so first.

````
**customers** · stands for [hub_customer] · table in analytics

hub_customer_hkey char(32), customer_bk varchar(40), dv_load_ts datetime(6)
````

## model

Line 2, `hub_customer` inside `{{ ref('hub_customer') }}`. The same card on the model's name in
its YAML entry and on its table name in a scratch file.

````
**hub_customer** · table in analytics · 3 columns

hub_customer_hkey char(32), customer_bk varchar(40), dv_load_ts datetime(6)

Shard key hub_customer_hkey · primary key hub_customer_hkey
Read by 6 models · [models/raw_vault/hub_customer.sql]
````

The model being edited (the name `customer_orders` in `models/marts/_marts.yml`): what a rebuild
does is part of what it is.

````
**customer_orders** · table in analytics · 7 columns

hub_customer_hkey char(32), customer_bk varchar(40), customer_name varchar(120), country_name varchar(80), order_count bigint, total_amount decimal(40,2), last_order_ts datetime(6)

Shard key hub_customer_hkey · rebuilt in 4 chunks, then swapped in
Not read by any model · [models/marts/customer_orders.sql]
````

Live, after a sync, one line is added under the keys (the number and the time are the
warehouse's; the wording is fixed):

````
In the warehouse: about 12,400 rows · read today at 09:12
````

## source

`models/raw_vault/sat_order.sql`, line 1, inside `{{ source('raw', 'sat_order') }}`.

````
**raw.sat_order** · source table in raw_vault · 3 columns

hub_order_hkey char(32), amount decimal(18,2), order_ts datetime(6)

Read by 1 model · [models/sources.yml]
````

`models/staging/stg_orders_stream.sql`, inside `{{ source('raw', 'orders_stream') }}`.

````
**raw.orders_stream** · source table in raw_vault · columns not declared

Declare its columns in [models/sources.yml], or go live to read them from the warehouse.

Read by 1 model · [models/sources.yml]
````

## function

Line 44, `sum`.

````
**sum**(value) · aggregate function

Adds up the values of each group. NULL when no value of the group is set.
Here it returns decimal(40,2).

[SingleStore: SUM]
````

Line 28, `row_number`.

````
**row_number**() over (…) · window function

Numbers the rows of each partition 1, 2, 3 in the order given.
Returns bigint.

[SingleStore: ROW_NUMBER]
````

A function whose parameters nobody named yet (a scratch file, `select nullif(a, 0) …`): what was
measured is all the card claims.

````
**nullif**(value 1, value 2) · function

Takes 2 arguments (measured on SingleStore 10.10).
````

A name before `(` that the catalogue does not hold has no card.

## type

A scratch file, `select cast(amount as decimal(18,2)) from analytics.sat_order`: the type.

````
**decimal(18,2)** · exact number

18 digits in all, 2 of them after the point.
````

`datetime(6)`:

````
**datetime(6)** · date and time

To the microsecond. No time zone: the value is stored as written.
````

`char(32)`:

````
**char(32)** · text of a fixed length

Always 32 characters; shorter values are padded with spaces.
````

## singlestore-words

Words and signs whose meaning is SingleStore's own. A scratch file, `select amount :> decimal(18,2)`:
the sign `:>`.

````
**:>** · cast

`value :> type` converts like `cast(value as type)`.
A number with decimals is rounded, not cut.
`value !:> type` gives the type's default instead of an error when the value does not fit.

[SingleStore: CAST or CONVERT]
````

`select payload::customer::$name`: the sign `::$`.

````
**::$** · read a key of a JSON value as text

`::key` gives JSON, `::$key` text, `::%key` a number.
A text comes without its quotes.

[SingleStore: JSON_EXTRACT\_\<type>]
````

## macro

Line 3, `chunk_where` in `{{ chunk_where('hub_customer_hkey') }}`: a macro of the adapter. What it
renders to here is taken from the compile of the text on screen.

````
**chunk_where**(column) · macro · dbt (SingleStore)

Renders to

```sql
{rendered}
```
````

A macro of the project, on its name in a call `{{ import_chunked('sat_order', 'hub_order_hkey') }}`:
its leading comment is its description.

````
**import_chunked**(model_name, chunk_key) · macro · [macros/import_chunked.sql]

An import CTE with a chunk filter, the way a project wraps the chunk macros.

Renders to

```sql
sat_order as (
    select * from `analytics`.`sat_order`
    {rendered} …
```
````

`{rendered}` stands for what the adapter's chunk macro renders in the fixture; the test takes it
from the compile, the rest of the card is fixed.

A macro call at or after the place where the file reads the environment (`env_var`, or a `var`
set from it): what it rendered could hold what was read, so it is not shown.

````
**pick_column**(name) · macro · [macros/pick_column.sql]

What it renders to is not shown: the environment is read here or earlier in this file.
````

When the call names the variable (`{{ get_env('S2_TOKEN') }}`), the sentence names it too.

````
**get_env**(name) · macro · [macros/get_env.sql]

What it renders to is not shown: the environment variable `S2_TOKEN` is read here or earlier in this file.
````

## variable

`{{ var('first_day') }}` in a model, with `vars: {first_day: '2020-01-01'}` in `dbt_project.yml`.

````
**first_day** · project variable · '2020-01-01'

Set in [dbt_project.yml]
````

A variable nobody sets, in a call that gives a default (`var('first_day', '2020-01-01')`):

````
**first_day** · project variable · not set, so '2020-01-01'

The default of this call is used. Set it for every model under `vars:` in [dbt_project.yml].
````

A variable nobody sets and with no default in the call:

````
**first_day** · project variable · not set

dbt stops with an error when it compiles this, unless the call gives a default: `var('first_day', 'a value')`.
````

## setting

`models/marts/_marts.yml`, the key `shard_key` under `customer_orders` (the same card on the key
inside a `{{ config(…) }}` call).

````
**shard_key** · table setting · SingleStore

The columns rows are distributed by. A join or GROUP BY on exactly these columns stays on one partition.
Here: hub_customer_hkey
````

The key `chunks`:

````
**chunks** · rebuild setting · this dbt

A full rebuild runs in this many parts, each for one slice of the chunk key.
Here: 4 · see [Show Chunk Plan]
````

The key `full_refresh_strategy`:

````
**full_refresh_strategy** · rebuild setting · this dbt

How a full rebuild replaces the table. `swap` builds a new table and exchanges the two at the end, so readers never see it empty.
Here: swap
````

A key dbt S2 has no words for has no card.

A setting that a `config()` call, `dbt_project.yml` or a properties file writes from the
environment (`tags: ["{{ env_var('S2_TAG') }}"]`) shows the text that set it, not what the
environment gave:

````
**tags** · setting · dbt

Names to select models by: `dbt run --select tag:nightly`.
Here, as written: {{ env_var('S2_TAG') }}
````

When that text is not at hand (a `config()` built from a variable, a dict or a macro that reads the environment), the card says so:

````
**tags** · setting · dbt

Names to select models by: `dbt run --select tag:nightly`.
Here: not shown. This file reads the environment, and the value may come from it.
````

## described

When the YAML describes a model, a source table or a column, the card says so right under the
first line: the first paragraph of the description, at most 160 characters, cut at a word with
` …`. The test builds these two from facts it writes itself.

````
**dim_customer** · table in analytics · 3 columns

One row per customer, with the name and segment as they are today.

hub_customer_hkey char(32), customer_name varchar(120), segment varchar(20)

Read by 2 models · [models/marts/dim_customer.sql]
````

````
**segment** · copied · varchar(20)

The market segment sales assigned; empty for customers older than 2019.

Read from [details], which takes it from [sat_customer.segment]

Comes from
- [raw.sat_customer.segment]
````

`{{ env_var('S2_HOST') }}`: whether it is set where the editor runs. Its value is never shown;
it may be a secret.

````
**S2_HOST** · environment variable · set
````

````
**S2_HOST** · environment variable · not set

dbt stops with an error when it compiles this, unless the call gives a default.
````

## long lists

The fixture has no table this wide, so the test builds these two from facts it writes itself.
A table with fourteen columns: twelve, then how many more.

````
**sat_wide** · table in analytics · 14 columns

c01 int, c02 int, c03 int, c04 int, c05 int, c06 int, c07 int, c08 int, c09 int, c10 int, c11 int, c12 int, +2 more

Not read by any model · [models/raw_vault/sat_wide.sql]
````

A column that comes from seven columns: five, then how many more.

````
**full_key** · computed · varchar(70)

```sql
concat(a, b, c, d, e, f, g)
```

Comes from
- [raw.wide.a]
- [raw.wide.b]
- [raw.wide.c]
- [raw.wide.d]
- [raw.wide.e]
- +2 more

Feeds no columns downstream
````

## while typing

A card answered from before the last change, because the Jinja of the file is not complete, ends
with this line:

````
_From before your last change: the Jinja of this file is not complete._
````

because its SQL does not read yet (a parenthesis still open, a clause half typed):

````
_From before your last change: the SQL of this file is not complete._
````

and while the project is being read again after a save:

````
_From before your last change: the project is being read again._
````

## To verify when this is built

Facts in the cards that I wrote from reading the fixture, not from running it. The agent that
builds L3 checks each against the real output and tells me what differs; the golden is corrected
with my review, never silently.

- Types: they need `data_type` on the columns of `models/sources.yml` (hub keys `char(32)`,
  `customer_bk varchar(40)`, `dv_load_ts datetime(6)`, `customer_name varchar(120)`,
  `country_code char(2)`, `segment varchar(20)`, `amount decimal(18,2)`, `order_ts datetime(6)`,
  `country_name varchar(80)`); `sum` over `decimal(18,2)` giving `decimal(40,2)` and `count(*)`
  giving `bigint` are to be measured on the engine; `max(case … end)` keeping its argument's type
  needs the rule "same type as its argument".
- "Read by N models" comes from the graph (a call of `import_chunked` counts as a read).
- The wording of `:>`, `!:>` and the JSON signs against SingleStore's documentation; the link
  texts name the documentation page.
- The fixture has no `var`; the variable cards need one added in a fixture of their own.
- What `swap` does, against the fork's own description of `full_refresh_strategy`.
