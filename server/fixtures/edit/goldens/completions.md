# Completion: the lists a user reads

Golden lists for completion and signature help (L2). Tests compare against these blocks verbatim
(the text inside each fence). Names come from the `lint_vault` fixture, whose source columns carry
types for this purpose. Unless a case says otherwise the file is
`models/marts/customer_orders.sql`, changed in the editor and **not saved**; `▮` is the cursor.

One line per item: `label | grey text | what is inserted`. The third part is left out when the
label itself is inserted; `$1`, `$2` are the places the cursor visits.

Rules that hold for every list:

1. **Groups come in a fixed order; inside a group, the likeliest first.** CTEs: the ones the text
   above the cursor has not read yet, in the order they are defined, then the ones already read,
   nearest first. (In the real project that puts the wanted CTE first after `join` twice as
   often as nearest-first did.) Inputs: in the order of the FROM. Everything else: most used
   first, counting the other models of the project, not the file being edited. Ties go by name.
   One thing goes before every group: where a table is typed inside a CTE, a model or source
   table **named like that CTE**: the same name first, then a name whose words contain the
   CTE's words in a row or the other way round (`customer` and `hub_customer`, not `cust`).
   Models before sources, then by use. In the real project two import CTEs in three are named
   exactly like the model they read, and one in six in the second way.
2. **A name is offered only where it can be written.** A CTE defined below the cursor is not
   offered. The model being edited is not offered to itself. A keyword is offered only when the
   statement can continue with it.
3. **A column is written the way it must be.** Bare when one input has it, with its input when
   more than one does, in backticks when it needs them.
4. **Nothing is offered** inside a string, a comment or a number, except inside the quotes of
   `ref(`, `source(`, `var(` and a `config(` value.
5. The list opens by itself after `from`, `join`, `on`, `by`, a dot, an opening quote inside
   `ref(`, `source(`, `var(`, and after `{{ `. Everywhere else it opens on typing or Ctrl+Space.
6. Grey text says what a thing is in at most four words; a setting, which has no kind to name,
   gets one short phrase instead. Types are SingleStore's own spelling; a column whose type is
   not known shows its input alone.
7. **A seed or a snapshot is read like a model.** It is offered wherever models are, through
   `ref`, with `seed` or `snapshot` as its grey text.
8. **An input whose columns are not all known offers the ones that are,** and never pretends
   to be complete (section `not-all-columns-known`).

## from

After line 19 a new CTE is typed: `recent as (`, `    select * from ▮`, `),`.

The CTEs above, in the order they are defined, because nothing has read them yet; then models
by use; then sources. No model is named like `recent`, so nothing goes before the CTEs.

```
customers | CTE · 3 columns
details | CTE · 5 columns
links | CTE · 4 columns
orders | CTE · 3 columns
countries | CTE · 2 columns
sat_order | model | {{ ref('sat_order') }}
hub_customer | model | {{ ref('hub_customer') }}
link_customer_order | model | {{ ref('link_customer_order') }}
sat_customer | model | {{ ref('sat_customer') }}
ref_country | model | {{ ref('ref_country') }}
all_keys | model | {{ ref('all_keys') }}
customer_orders_lost | model | {{ ref('customer_orders_lost') }}
customers_with_orders | model | {{ ref('customers_with_orders') }}
dim_customer | model | {{ ref('dim_customer') }}
dim_order | model | {{ ref('dim_order') }}
fct_order_contract | model | {{ ref('fct_order_contract') }}
order_amounts | model | {{ ref('order_amounts') }}
order_facts | model | {{ ref('order_facts') }}
orders_per_country | model | {{ ref('orders_per_country') }}
orders_per_customer_bk | model | {{ ref('orders_per_customer_bk') }}
ref_segment | model | {{ ref('ref_segment') }}
stg_orders_stream | model | {{ ref('stg_orders_stream') }}
raw.countries | source | {{ source('raw', 'countries') }}
raw.hub_customer | source | {{ source('raw', 'hub_customer') }}
raw.link_customer_order | source | {{ source('raw', 'link_customer_order') }}
raw.orders_stream | source | {{ source('raw', 'orders_stream') }}
raw.sat_customer | source | {{ source('raw', 'sat_customer') }}
raw.sat_order | source | {{ source('raw', 'sat_order') }}
```

The panel beside the list shows the card of the item: the same card as its hover, word for
word (`hovers.md`, sections `model`, `source`, `cte`, `column`, `function`, `macro`, `setting`).

After line 19 a new CTE is typed with the name of a model: `link_customer_order as (`,
`    select * from ▮`, `),`. What is named like the CTE leads; the rest follows as above,
without repeating it.

```
link_customer_order | model | {{ ref('link_customer_order') }}
raw.link_customer_order | source | {{ source('raw', 'link_customer_order') }}
customers | CTE · 3 columns
details | CTE · 5 columns
```

The same position in a scratch file (no Jinja there): the models insert their table names, the
grey text stays.

```
sat_order | model | analytics.sat_order
```

After `join` the order is the same, and there it decides most. After line 19 a new CTE is
typed: `pairs as (`, `    select customers.customer_bk`, `    from customers`, `    join ▮`,
`),`. `customers` is read already, so it comes after the CTEs that are not; the models and
sources follow as above.

```
details | CTE · 5 columns
links | CTE · 4 columns
orders | CTE · 3 columns
countries | CTE · 2 columns
customers | CTE · 3 columns
```

## join-condition

After line 19 a new CTE is typed: `pairs as (`, `    select customers.customer_bk, links.hub_order_hkey`,
`    from customers`, `    join links on ▮`, `),`.

First the condition other models use between the two tables, written with the joined input on
the left; then the columns of the joined input, then of the others.

```
links.hub_customer_hkey = customers.hub_customer_hkey | join used in 3 other models
links.link_customer_order_hkey | char(32) · links
links.hub_customer_hkey | char(32) · links
links.hub_order_hkey | char(32) · links
links.dv_load_ts | datetime(6) · links
customers.hub_customer_hkey | char(32) · customers
customers.customer_bk | varchar(40) · customers
customers.dv_load_ts | datetime(6) · customers
```

When no model joins the two tables, the first line is a pair of key columns with the same name
(a name in a key setting, or ending in `_hkey`, `_key`, `_id`, `_bk`), with this grey text:

```
same key column in both
```

## column-of-input

Line 26 is retyped as `        links.▮,`.

The input's columns in the order the input returns them.

```
link_customer_order_hkey | char(32)
hub_customer_hkey | char(32)
hub_order_hkey | char(32)
dv_load_ts | datetime(6)
```

Its card is the hover card of the column (`hovers.md`, section `column`).

## select-item

A new line 28 is typed inside `joined`, before `row_number()`: `        ▮`.

Columns input by input in the order of the FROM; then the inputs; then functions, most called in
the project first; then the words the statement can continue with.

```
customers.hub_customer_hkey | char(32) · customers
customer_bk | varchar(40) · customers
customers.dv_load_ts | datetime(6) · customers
details.hub_customer_hkey | char(32) · details
customer_name | varchar(120) · details
details.country_code | char(2) · details
segment | varchar(20) · details
details.dv_load_ts | datetime(6) · details
link_customer_order_hkey | char(32) · links
links.hub_customer_hkey | char(32) · links
links.hub_order_hkey | char(32) · links
links.dv_load_ts | datetime(6) · links
orders.hub_order_hkey | char(32) · orders
amount | decimal(18,2) · orders
order_ts | datetime(6) · orders
countries.country_code | char(2) · countries
country_name | varchar(80) · countries
customers | CTE · 3 columns
details | CTE · 5 columns
links | CTE · 4 columns
orders | CTE · 3 columns
countries | CTE · 2 columns
count | aggregate function | count($1)
max | aggregate function | max($1)
sum | aggregate function | sum($1)
rank | window function | rank() over ($1)
row_number | window function | row_number() over ($1)
```

After these come every other function of the catalogue by name, then:

```
case | keyword | case when $1 then $2 end
cast | keyword | cast($1 as $2)
exists | keyword | exists ($1)
false | keyword
interval | keyword
not | keyword
null | keyword
true | keyword
```

Directly after `select` the list also has `distinct | keyword`, between `cast` and `exists`.

## after-from

Line 46 of the saved file, cursor after `from joined ▮` (line 47 removed).

The words the statement can continue with, most likely first; then nothing else.

```
where | keyword
group by | keyword
order by | keyword
limit | keyword
join | keyword
left join | keyword
inner join | keyword
cross join | keyword
right join | keyword
full outer join | keyword
having | keyword
union all | keyword
union | keyword
```

## group-by

Line 47 is retyped as `group by ▮`.

```
hub_customer_hkey, customer_bk, customer_name, country_name | every column that is not aggregated
hub_customer_hkey | char(32) · joined
customer_bk | varchar(40) · joined
customer_name | varchar(120) · joined
country_name | varchar(80) · joined
amount | decimal(18,2) · joined
order_ts | datetime(6) · joined
order_rank | bigint · joined
all | keyword
```

## all-columns

Line 2 is retyped as `    select ▮ from {{ ref('hub_customer') }}`.

```
hub_customer_hkey, customer_bk, dv_load_ts | all 3 columns of hub_customer
hub_customer_hkey | char(32) · hub_customer
customer_bk | varchar(40) · hub_customer
dv_load_ts | datetime(6) · hub_customer
* | every column, also future ones
```

After these: `hub_customer` as an input, the functions and the words, as in `select-item`.

## not-all-columns-known

Offline, a source that lists no columns, or only some, has columns nobody declared. The ones the
project's saved files read from it are known to exist, so they are offered: declared columns
first, in the order of the YAML, then the ones only read, most read first, each with
`read by N models` after its input. The same holds for a model that selects `*` from such a
source. Once the columns were read from the warehouse (live), the list is the real one and this
section does not apply.

Fixture `live_shop`. `models/marts/order_payments.sql`, line 7 retyped as `    select ▮`; line 8
reads `stg_payments`, which selects `*` from a source that lists no columns.

```
paid_amount | stg_payments · read by 2 models
order_id | stg_payments · read by 1 model
paid_at | stg_payments · read by 1 model
payment_id | stg_payments · read by 1 model
* | every column, also future ones
```

There is no item for all columns, because nobody knows them all. After these: `stg_payments` as an
input, saying `columns not all known` where a count would stand; then the functions and the
words, as in `select-item`.

`models/staging/stg_orders.sql`, lines 2 to 6 retyped as `    ▮`; the source lists three of the
columns this file reads.

```
order_id | raw_orders
customer_id | raw_orders
amount | raw_orders
ordered_at | raw_orders · read by 1 model
status | raw_orders · read by 1 model
* | every column, also future ones
```

## ref

Line 2 is retyped as `    select * from {{ ref('▮') }}`.

Models by use, then by name; the grey text is how the model is built.

```
sat_order | table
hub_customer | table
link_customer_order | table
sat_customer | table
ref_country | reference table
all_keys | table
customer_orders_lost | table
customers_with_orders | table
dim_customer | table
dim_order | table
fct_order_contract | table
order_amounts | incremental
order_facts | incremental
orders_per_country | table
orders_per_customer_bk | table
ref_segment | reference table
stg_orders_stream | view
```

## source

Line 2 is retyped as `    select * from {{ source('▮') }}`.

```
raw | 6 tables
```

Then as `    select * from {{ source('raw', '▮') }}`.

```
countries | 2 columns
hub_customer | 3 columns
link_customer_order | 4 columns
orders_stream | columns not declared
sat_customer | 5 columns
sat_order | 3 columns
```

## jinja

Line 3 is retyped as `    {{ ▮ }}`.

`ref` and `source`; the macros this project calls, most called first; what dbt gives every
model; then every other macro by name. A macro shows its parameters after its name.

```
ref | model | ref('$1')
source | source table | source('$1', '$2')
chunk_where(column) | macro · dbt | chunk_where($1)
chunk_and(column) | macro · dbt | chunk_and($1)
import_chunked(model_name, chunk_key) | macro · macros/import_chunked.sql | import_chunked($1)
config | settings of this model | config($1)
var | project variable | var('$1')
is_incremental() | true on an incremental run
this | the table this model builds
target | the connection in use
env_var | environment variable | env_var('$1')
```

Macros that dbt calls itself are not offered: materializations, tests, and the per-adapter
versions of a macro (`default__…`, `singlestore__…`).

## jinja-tag

After line 11 two lines are typed: `    {% if is_incremental() %}` and `    {% ▮ %}` (the editor
closed the tag itself).

The tag that closes the open block, then what can stand inside it, then the tags that open one.

```
endif | closes the if on line 12
elif | another condition | elif $1
else | when no condition holds
if | condition | if $1
for | loop | for $1 in $2
set | variable | set $1 = $2
do | a call without output | do $1
macro | new macro | macro $1($2)
call | a call with a body | call $1
filter | a filter over a block | filter $1
raw | text Jinja leaves alone
```

When the tag is not closed yet (`    {% ▮` at the end of the line), ` %}` is added to what is
inserted. With no block open, the list starts at `if`. In a `for`, `else` is offered and `elif`
is not.

Inside a tag, after its word (`{% if ▮ %}`, `{% elif ▮ %}`, `{% set x = ▮ %}`, `{% do ▮ %}`,
`{% for x in ▮ %}`), the list is the one of section `jinja`; the quotes of `ref(`, `source(` and
`var(` work in every tag.

## config

A new first line is typed: `{{ config(▮) }}`.

How it is built; the table on SingleStore; how it is rebuilt; incremental runs; the rest by name.

```
materialized | view, table, incremental, ephemeral | materialized='$1'
shard_key | columns rows are distributed by | shard_key=[$1]
sort_key | columns the columnstore is sorted by | sort_key=[$1]
primary_key | columns of the primary key | primary_key=[$1]
unique_table_key | columns of a unique key | unique_table_key=[$1]
full_refresh_strategy | how a full rebuild replaces the table | full_refresh_strategy='$1'
chunks | rebuild in this many parts | chunks=$1
chunk_output_by | column that splits the result | chunk_output_by='$1'
unique_key | columns an incremental run matches on | unique_key=[$1]
incremental_strategy | how an incremental run writes | incremental_strategy='$1'
```

Inside the brackets of a setting that takes columns (`shard_key=[▮]`), the columns the model
returns, each inserted with its quotes; inside quotes (`shard_key=['▮']`) without them:

```
hub_customer_hkey | char(32) | 'hub_customer_hkey'
customer_bk | varchar(40) | 'customer_bk'
customer_name | varchar(120) | 'customer_name'
country_name | varchar(80) | 'country_name'
order_count | bigint | 'order_count'
total_amount | decimal(40,2) | 'total_amount'
last_order_ts | datetime(6) | 'last_order_ts'
```

Inside the quotes of `materialized='▮'`:

```
view
table
incremental
ephemeral
```

## yaml-columns

File `models/marts/_marts.yml`. Under the entry of `customer_orders`, `    columns:` and
`      - name: ▮` are typed.

The columns the model returns that the YAML does not list yet, in the model's order.

```
hub_customer_hkey | char(32)
customer_bk | varchar(40)
customer_name | varchar(120)
country_name | varchar(80)
order_count | bigint
total_amount | decimal(40,2)
last_order_ts | datetime(6)
```

When every column is listed, the list is empty. The editor then shows its own "No suggestions";
`dbt-s2 complete` says why:

```
Every column of customer_orders is listed.
```

## signature-function

Line 45 is retyped up to `    max(date_format(order_ts, ▮`. The second parameter is the active one.

```
date_format(date, format)
Formats a date or time as text, by a pattern such as '%Y-%m-%d'.
```

A function whose parameters nobody named yet shows how many it takes:

```
nullif(value 1, value 2)
```

A function that takes any number shows that:

```
coalesce(value, …)
Returns the first value that is not NULL.
```

## signature-macro

Line 3 is retyped up to `    {{ import_chunked('sat_order', ▮`. The second parameter is the active one.

```
import_chunked(model_name, chunk_key)
An import CTE with a chunk filter, the way a project wraps the chunk macros.
macros/import_chunked.sql
```
