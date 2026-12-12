# House style: the texts a user reads

Golden texts for Refactor File and the style findings. Tests compare against these blocks
verbatim (the text inside each fence). The project is `server/fixtures/style_vault`; the
file that holds its own rules is `style_vault/dbt_s2.yml`. Places are `line`, 1-based, in the
file the user edits.

**The principle:** a change that cannot be proven to keep the model's meaning is not made;
it is named, with the reason. A wording rule is proven on the tree (the compiled SQL before
and after is the same tree once both are put into the house form of that rule). A structure
rule is proven by rendering and tracing the model again with the edit (the same columns, in
the same order, from the same columns of the same inputs).

## rules

The table of the README, of `Explain` and of the setting `dbtS2.lint.disabledRules`: id,
kind, summary. The kind is `wording`, `structure` or `decide`.

```
not-equal            wording    `<>` is written `!=`
alias-as             wording    an alias is introduced with `as`
join-type            wording    `join` is written `inner join`
cast-operator        wording    `cast(x as t)` and `convert(x, t)` are written `x :> t` where `t` is `date`, `datetime` or `time`, from conversion level 7.0 (a `time`: 8.0) and for a value whose type is known and is no decimal with a fraction, float, double or bit, and `x :> varchar(n)` where `t` is `char(n)` and `x` is known to be no float or double
coalesce             wording    `nvl` and `ifnull` are written `coalesce`
function-names       wording    `lcase`, `ucase`, `character_length`, `now()`, `curdate()` and `curtime()` are written `lower`, `upper`, `char_length`, `current_timestamp()`, `current_date()` and `current_time()`
type-names           wording    `dec` and `real` in a cast, and `fixed` and `numeric` after `:>`, are written `decimal` and `double`
outer-join           wording    `left join` is written as the project spells outer joins: with or without `outer`
redundant-else-null  wording    `else null` of a `case` is left out
order-direction      wording    `asc` in an `order by` is written as the project spells it: left out or written
count-star           wording    `count(1)` and `count(*)` are written as the project spells them
keyword-case         wording    SQL keywords are written in the case the project chooses
comment-remove       wording    comments that the project asks to remove are removed
imports-first        structure  every `ref` and `source` is read in an import at the top
subquery-to-cte      structure  a subquery in `from` or `join` becomes a CTE
final-cte            structure  the model ends in `select * from final`
qualify-columns      structure  the columns of a select that reads several inputs carry the name of their input
case-over-if         structure  `if(c, a, b)` is written `case when c then a else b end`
case-over-decode     structure  `decode(x, s1, r1, …)` is written `case x when s1 then r1 … end`
cast-function        decide     `cast(x as t)` and `convert(x, t)` for which no type after `:>` returns the same
length-bytes         decide     `length(x)` counts bytes, where `char_length(x)` counts characters
pipes-concat         decide     `a || b` joins text only under `PIPES_AS_CONCAT`, and is OR otherwise
join-using           decide     `using (…)` returns the joined columns once, where `on` keeps both
comma-join           decide     tables separated by a comma
is-null-operator     decide     `x = null` and `x != null` are never true: `is null` is meant
union-distinct       decide     `union` with neither `all` nor `distinct`
avoid-function       decide     a function that the project asks to avoid
```

## the pair

`models/marts/customer_orders.sql` of `style_vault`, as it is, and as Refactor File writes it
with every rule that is built, the project file of the vault applying
(`remove_comments_starting_with: ["Migrated from:"]`; the imports are CTEs, which is the
default). Text the refactor writes follows the file: its indent unit, the case of its SQL
words, a blank line between CTEs; a block that is moved keeps its layout, every line by the
same amount. The first block is the file, the second its text after. With
`imports.style: macro` (`edit/style/dbt_s2_macro.yml`) the top becomes the call of the project's
macro, as `edit/style/customer_orders.macro.after.sql` has it.

```
{# Migrated from: legacy/customer_orders.sql #}
{{ config(materialized='table') }}

select c.customer_id, c.name customer_name,
       nvl(o.order_count, 0) order_count,
       cast(o.first_order_at as date) first_order_date,
       if(o.order_count > 10, 'loyal', 'new') segment,
       now() loaded_at
from {{ ref('stg_customers') }} c
join (
    select customer_id, count(*) order_count, min(ordered_at) first_order_at
    from {{ ref('stg_orders') }}
    where status <> 'cancelled'
    group by customer_id
) o on o.customer_id = c.customer_id
```

```
{{ config(materialized='table') }}

with stg_customers as (
    select * from {{ ref('stg_customers') }}
),

stg_orders as (
    select * from {{ ref('stg_orders') }}
),

o as (
    select customer_id, count(*) as order_count, min(ordered_at) as first_order_at
    from stg_orders
    where status != 'cancelled'
    group by customer_id
),

final as (
    select c.customer_id, c.name as customer_name,
           coalesce(o.order_count, 0) as order_count,
           cast(o.first_order_at as date) as first_order_date,
           case when o.order_count > 10 then 'loyal' else 'new' end as segment,
           current_timestamp() as loaded_at
    from stg_customers as c
    inner join o on o.customer_id = c.customer_id
)

select * from final
```

## report

The report of *Show Report*, a document as the other reports. Counts per rule, in the order
the rules run (the structure rules, then the wording rules, then `comment-remove`); what was
checked; what was left as it was, and why; what is left for you to decide. A section with
nothing in it is not written. The first is the golden pair above; the second is
`order_checks.sql`, which has things to decide; the third is `order_blocks.sql`, whose two
places are left: one is inside a Jinja block, one is written by a macro.

```
Refactor File · models/marts/customer_orders.sql

Changed (18 places, 10 rules)
  imports-first      2   `ref` and `source` are read in imports at the top
  subquery-to-cte    1   a subquery became the CTE `o`
  final-cte          1   the model ends in `select * from final`
  case-over-if       1   `if()` is now `case`
  not-equal          1   `<>` is now `!=`
  alias-as           8   `as` before an alias
  join-type          1   `join` is now `inner join`
  coalesce           1   `nvl` and `ifnull` are now `coalesce`
  function-names     1   `now()` is now `current_timestamp()`
  comment-remove     1   a comment that the project asks to remove is gone

Checked
  The model returns the same 6 columns, in the same order, from the same columns of the same inputs.
  Types were not checked: dbt S2 is offline.

For you to decide (1, also in Problems)
  line 21   cast-function     `cast(… as date)` is `… :> date` but for a decimal with a fraction, a float, a double or a bit, and the type of this value is not known offline
```

```
Refactor File · models/marts/order_checks.sql

Changed (6 places, 3 rules)
  imports-first      4   `ref` and `source` are read in imports at the top
  final-cte          1   the model ends in `select * from final`
  coalesce           1   `nvl` and `ifnull` are now `coalesce`

Checked
  The model returns the same 5 columns, in the same order, from the same columns of the same inputs.
  Types were not checked: dbt S2 is offline.

For you to decide (6, also in Problems)
  line 12   length-bytes      `length()` counts bytes; `char_length()` counts characters
  line 13   pipes-concat      `||` joins text only when `sql_mode` holds `PIPES_AS_CONCAT`; otherwise it is OR
  line 15   avoid-function    `str_to_date` is on this project's list of functions to avoid: use `to_date`, because its result is a binary type
  line 16   comma-join        tables separated by a comma are a cross join: write `cross join`, or join them with `on`
  line 18   union-distinct    `union` removes duplicate rows: `union all` keeps them, `union distinct` says what `union` does
  line 26   join-using        `using (customer_id)` returns that column once, and `select *` shows it once; `on` names both sides
```

```
Refactor File · models/marts/order_blocks.sql

Changed (4 places, 4 rules)
  imports-first      1   `ref` and `source` are read in imports at the top
  final-cte          1   the model ends in `select * from final`
  not-equal          1   `<>` is now `!=`
  coalesce           1   `nvl` and `ifnull` are now `coalesce`

Checked
  The model returns the same 4 columns, in the same order, from the same columns of the same inputs.
  Types were not checked: dbt S2 is offline.

Left as it was (2)
  line 9    coalesce          `nvl` is inside a Jinja block (`{% if … %}`), which can render another text
  line 13   function-names    `ucase` is written by the macro call `{{ upper_status('o.status') }}`, not in this file
```

A step whose proof fails is dropped and named in the same section, as one line at its first
place: `  line 9    coalesce          the 2 places of this rule were not changed: after the change the SQL did not parse to the same tree`.

## messages

What *Refactor File* says, in order: after the change is applied; the same with things left
to decide; nothing to change; nothing could be proven; the file does not compile; the file is
no model.

```
Refactored customer_orders.sql: 18 changes by 10 rules. It returns the same 6 columns from the same inputs. 1 thing is left for you to decide (Problems).
```

```
Refactored customer_orders.sql: 19 changes by 11 rules. It returns the same 6 columns from the same inputs. 3 things are left for you to decide (Problems).
```

```
customer_orders.sql already follows the house style.
```

```
Nothing was changed in customer_orders.sql: no change could be proven safe.
```

```
customer_orders.sql does not compile: fix that first.
```

```
Refactor File works on a model of the project.
```

One of each count, in the singular.

```
Refactored customer_orders.sql: 1 change by 1 rule. It returns the same 1 column from the same inputs. 1 thing is left for you to decide (Problems).
```

## lens

The lens above the first line of a model with something to change; nothing when there is
nothing.

```
House style · 18 changes
```

```
House style · 1 change
```

## findings

The hints and the information that open files get, with the light bulb's titles. A hint sits
on the word that changes. `order_blocks.sql` has line 4 inside a Jinja block (a finding whose
fix is greyed out, with its reason in the Refactor menu) and line 8 written by a macro (no
finding: nothing in this file can change it).

```
order_blocks.sql 4:5-4:8 hint coalesce `nvl` is written `coalesce`
  Fix: write `coalesce`  (greyed out: `nvl` is inside a Jinja block (`{% if … %}`), which can render another text)
  Fix all coalesce in this file
  Explain coalesce
order_blocks.sql 9:5-9:11 hint coalesce `ifnull` is written `coalesce`
  Fix: write `coalesce`
  Fix all coalesce in this file
  Explain coalesce
order_blocks.sql 11:16-11:18 hint not-equal `<>` is written `!=`
  Fix: write `!=`
  Fix all not-equal in this file
  Explain not-equal
```

```
order_checks.sql 1:1-1:7 hint final-cte the last select is written as the CTE `final`
  Fix: write the last select as the CTE `final`
  Fix all final-cte in this file
  Explain final-cte
order_checks.sql 3:5-3:11 information length-bytes `length()` counts bytes; `char_length()` counts characters
  Use char_length (counts characters)
  Explain length-bytes
order_checks.sql 4:5-4:27 information pipes-concat `||` joins text only when `sql_mode` holds `PIPES_AS_CONCAT`; otherwise it is OR
  Write concat(a, b)
  Explain pipes-concat
order_checks.sql 5:5-5:11 hint coalesce `ifnull` is written `coalesce`
  Fix: write `coalesce`
  Fix all coalesce in this file
  Explain coalesce
order_checks.sql 6:5-6:16 information avoid-function `str_to_date` is on this project's list of functions to avoid: use `to_date`, because its result is a binary type
  Explain avoid-function
order_checks.sql 7:6-7:29 hint imports-first `ref('stg_orders')` is read in an import at the top
  Fix: read the import `stg_orders`
  Fix all imports-first in this file
  Explain imports-first
order_checks.sql 7:34-7:35 information comma-join tables separated by a comma are a cross join: write `cross join`, or join them with `on`
  Write cross join
  Explain comma-join
order_checks.sql 7:36-7:62 hint imports-first `ref('stg_customers')` is read in an import at the top
  Fix: read the import `stg_customers`
  Fix all imports-first in this file
  Explain imports-first
order_checks.sql 9:1-9:6 information union-distinct `union` removes duplicate rows: `union all` keeps them, `union distinct` says what `union` does
  union all (keeps duplicate rows)
  union distinct (says what it does)
  Explain union-distinct
order_checks.sql 16:6-16:29 hint imports-first `ref('stg_orders')` is read in an import at the top
  Fix: read the import `stg_orders`
  Fix all imports-first in this file
  Explain imports-first
order_checks.sql 17:12-17:38 hint imports-first `ref('stg_customers')` is read in an import at the top
  Fix: read the import `stg_customers`
  Fix all imports-first in this file
  Explain imports-first
order_checks.sql 17:44-17:49 information join-using `using (customer_id)` returns that column once, and `select *` shows it once; `on` names both sides
  Write `on`
  Explain join-using
```

## casts

What `cast-function` finds for a cast that has no spelling after `:>` that returns the same
type and the same value, as the live matrix measured it (`s2-live/tests/style_spellings.rs`),
and the edit the light bulb offers, with what changes in its title. `cast-operator` writes
`:>` for `date`, `datetime` and `time` from conversion level 7.0 (a `time`: 8.0), for a value
of a type that was measured and is no decimal with a fraction, float, double or bit; the
other casts to those types are `cast-function`'s, and what they say depends on the level and
on the value, which a column of `t`, whose type nobody knows, does not tell.
`cast(x as char(n))` is `x :> varchar(n)` for every value but a float or a double: `cast` cuts
the text of a number, the operator rounds it. So `cast-operator` writes it when the type of
`x` is known offline and is neither; here `a` is a column of `t`, whose type nobody knows,
so the cast is `cast-function`'s. Where no `:>` type is worth offering the finding says why
and has no fix. `convert(x, t)` is found as `cast(x as t)` is.

```
cast(a as char(10))
  `cast(… as char(10))` is `… :> varchar(10)` but for a float or a double, and the type of this value is not known offline
  Write `:> varchar(10)` (a float or a double is written as another text)
cast(a as char)
  `cast(… as char)` returns a longtext for a text and a varchar for any other value; no type after `:>` does the same
  (no fix)
cast(a as binary(5))
  `cast(… as binary(5))` returns a varbinary padded with zero bytes to 5 bytes; `… :> varbinary(5)` is not padded, and `… :> binary(5)` returns a binary
  (no fix)
cast(a as binary)
  `cast(… as binary)` returns a longblob; `… :> binary` returns one byte of a binary
  (no fix)
cast(a as signed)
  `cast(… as signed)` wraps a text or an unsigned number of 2^63 or more around to a negative number; `… :> bigint` gives the largest bigint
  Write `:> bigint` (a value of 2^63 or more gives the largest bigint)
cast(a as unsigned integer)
  `cast(… as unsigned integer)` wraps a negative number around to a huge one and cuts a float or a double of 2^63 or more off at 2^63 - 1; `… :> bigint unsigned` gives 0 for a negative number and keeps a float or a double of 2^63 or more
  Write `:> bigint unsigned` (a negative number gives 0, and a float or a double of 2^63 or more is no longer cut off at 2^63 - 1)
cast(a as decimal(10, 2))
  `cast(… as decimal(10, 2))` keeps the largest value that fits when a value is too large; `… :> decimal(10, 2)` does the same below conversion level 8.0 and is an error (SingleStore 2312) from 8.0 on
  Write `:> decimal(10, 2)` (from conversion level 8.0 on, a value that is too large is an error)
cast(a as numeric(10, 2))
  SingleStore refuses `cast(… as numeric(10, 2))`, so the model does not run as it is; `… :> decimal(10, 2)` is what it takes
  Write `:> decimal(10, 2)` (SingleStore refuses `cast(… as numeric(10, 2))`)
cast(a as double)
  SingleStore refuses `cast(… as double)`, so the model does not run as it is; `… :> double` is what it takes
  Write `:> double` (SingleStore refuses `cast(… as double)`)
cast(a as real)
  SingleStore refuses `cast(… as real)`, so the model does not run as it is; `… :> double` is what it takes
  Write `:> double` (SingleStore refuses `cast(… as real)`)
cast(a as int)
  SingleStore refuses `cast(… as int)`, so the model does not run as it is; `… :> int` is what it takes
  Write `:> int` (SingleStore refuses `cast(… as int)`)
cast(a as varchar(5))
  SingleStore refuses `cast(… as varchar(5))`, so the model does not run as it is; `… :> varchar(5)` is what it takes
  Write `:> varchar(5)` (SingleStore refuses `cast(… as varchar(5))`)
cast(a as char(10000))
  SingleStore refuses `cast(… as char(10000))` above 8192 characters, so the model does not run as it is; `… :> varchar(10000)` is what it takes
  Write `:> varchar(10000)` (SingleStore refuses `cast(… as char(10000))` above 8192 characters)
```

## project file

`dbt_s2.yml` with one mistake of each kind (`server/fixtures/edit/style/dbt_s2_mistakes.yml`):
each is a problem on its own line of that file, and the rest of the file applies. The first
block lists them as `line:column-column  text`; the second is the file that is right
(`dbt_s2_complete.yml`) with the settings it reads.

```
2:1-2:5  `styl` is not a key of dbt_s2.yml. The keys are: extends, rules, style. Did you mean `style`?
5:3-5:6  `off` is written under `rules:`, one line per rule: `comma-join: off`.
6:14-6:15  `style.final_cte` must be a name of letters, digits and `_`; here it is a number.
8:12-8:16  `style.imports.style` must be `cte` or `macro`; here it is `view`.
9:12-9:27  `style.imports.macro` must be a name of letters, digits and `_`; here it is a list.
10:11-10:28  `style.imports.call` must have one line that is `{entries}`; here it has none.
12:12-12:24  `{models}` is not a place of `style.imports.entries.ref`. Its place is: {model}.
13:7-13:11  `refs` is not a key under `style.imports.entries`. The keys are: ref, source. Did you mean `ref`?
14:7-14:13  `ref_as` is not a key under `style.imports.entries`. The keys are: ref, source.
15:15-15:16  `style.imports.entries.source` must be a text; here it is a number.
16:34-16:50  `style.remove_comments_starting_with` must be a list of texts; here it is a text.
20:7-20:13  `reason` is not a key of an `avoid_functions` entry. The keys are: name, use, because.
21:7-21:19  An `avoid_functions` entry needs a `name`.
22:3-22:14  `unknown_key` is not a key under `style`. The keys are: final_cte, imports, remove_comments_starting_with, avoid_functions, not_equal, alias_as, join_type, outer_join, cast_style, coalesce, union_distinct, order_direction, count_star, else_null, qualify_columns, final_cte_when, sql_case, layout, function_renames, type_renames, custom_rules.
```

What the right file reads:

```
rules: union-distinct off
final_cte: final
imports.style: macro
imports.macro: import_inputs
imports.call: {{ import_inputs( [ {entries} ] ) }}
imports.entries.ref: {"input": "{model}"}
imports.entries.source: {"input": "{table}", "source": "{source}"}
remove_comments_starting_with: Migrated from:
avoid_functions: str_to_date use to_date because its result is a binary type
```

## nothing in the file

A model that already follows the style, a file that is no model, and a model the project does
not compile are answered with the messages above and no report. *Show Report* is offered
with `Nothing was changed …`: when no change could be proven safe, and when places were
left or are for you to decide (section "nothing changed, left or to decide").

## report of a project's decision

`order_checks.sql` when the project file says `rules: {length-bytes: fix, pipes-concat: fix,
comma-join: fix}`: Refactor File makes the fix of each decided rule, as a step after the
structure rules and before the wording rules, proven as the light bulb's fix is. The report
lists them apart from the other changes, each with the case in which it changes what the
model returns; the message counts them as changes. What the project has not decided is
still for you to decide. The second block is the message.

```
Refactor File · models/marts/order_checks.sql

Changed (1 place, 1 rule)
  coalesce           1   `nvl` and `ifnull` are now `coalesce`

By the project's decision (these change what the model returns in the cases named)
  length-bytes       1   counts characters, not bytes
  pipes-concat       1   joins text also where `sql_mode` lacks `PIPES_AS_CONCAT`
  comma-join         1   the same rows: no right, full or natural join, and no `using`, follows the comma

Checked
  The model returns the same 5 columns, in the same order, from the same columns of the same inputs.
  Types were not checked: dbt S2 is offline.

For you to decide (3, also in Problems)
  line 6    avoid-function    `str_to_date` is on this project's list of functions to avoid: use `to_date`, because its result is a binary type
  line 9    union-distinct    `union` removes duplicate rows: `union all` keeps them, `union distinct` says what `union` does
  line 17   join-using        `using (customer_id)` returns that column once, and `select *` shows it once; `on` names both sides
```

```
Refactored order_checks.sql: 4 changes by 4 rules. It returns the same 5 columns from the same inputs. 3 things are left for you to decide (Problems).
```

## nothing changed, left or to decide

What *Refactor File* says when it changes nothing but places were left as they were or are for
you to decide, with *Show Report*: three left and two to decide; one of each; only to decide.
A part that is 0 is left out; with neither, the model already follows the house style.

```
Nothing was changed in customer_orders.sql: 3 places are left as they were, 2 are for you to decide.
```

```
Nothing was changed in customer_orders.sql: 1 place is left as it was, 1 is for you to decide.
```

```
Nothing was changed in customer_orders.sql: 2 places are for you to decide.
```
