# House style from a terminal: `dbt-s2 style`

Golden texts for `dbt-s2 style` on `server/fixtures/style_vault` (its `dbt_s2.yml` applies).
Tests compare against the text inside each fence. The times are not fixed: the test puts
`<ms>` where they stand (the text) and `0` (the JSON) before it compares.

Nothing is written and nothing is connected. A model with nothing to say is not listed in
the text; in the JSON every model is listed.

## text

`dbt-s2 style --project <copy of style_vault>`: the places the rules were read from, a
blank line, a line per model that has something, a line below it for the places changed
per rule, one for each place left and each place to decide; then the totals, and, when a
model that changes lists a place, a line that says that the lines are those of the model
after its changes.

```
Rules: built in, dbt_s2.yml

models/marts/customer_orders.sql  18 changes by 10 rules · 1 to decide
    changes  imports-first 2, subquery-to-cte 1, final-cte 1, case-over-if 1, not-equal 1, alias-as 8, join-type 1, coalesce 1, function-names 1, comment-remove 1
    decide   line 21   cast-function    whether `cast(… as date)` and `… :> date` are the same thing depends on how the warehouse converts a value that is no date, and dbt S2 has not read that from the warehouse yet: go live once
models/marts/order_blocks.sql  4 changes by 4 rules · 2 left
    changes  imports-first 1, final-cte 1, not-equal 1, coalesce 1
    left     line 9    coalesce         `nvl` is inside a Jinja block (`{% if … %}`), which can render another text
    left     line 13   function-names   `ucase` is written by the macro call `{{ upper_status('o.status') }}`, not in this file
models/marts/order_checks.sql  6 changes by 3 rules · 6 to decide
    changes  imports-first 4, final-cte 1, coalesce 1
    decide   line 12   length-bytes     `length()` counts bytes; `char_length()` counts characters
    decide   line 13   pipes-concat     `||` joins text only when `sql_mode` holds `PIPES_AS_CONCAT`; otherwise it is OR
    decide   line 15   avoid-function   `str_to_date` is on this project's list of functions to avoid: use `to_date`, because its result is a binary type
    decide   line 16   comma-join       tables separated by a comma are a cross join: write `cross join`, or join them with `on`
    decide   line 18   union-distinct   `union` removes duplicate rows: `union all` keeps them, `union distinct` says what `union` does
    decide   line 26   join-using       `using (customer_id)` returns that column once, and `select *` shows it once; `on` names both sides
models/staging/stg_customers.sql  2 changes by 2 rules
    changes  imports-first 1, final-cte 1
models/staging/stg_orders.sql  2 changes by 2 rules
    changes  imports-first 1, final-cte 1

6 models: 5 changed, 1 nothing to change.
Changes: 32 places by 10 rules (not-equal 2, alias-as 8, join-type 1, coalesce 3, function-names 1, comment-remove 1, imports-first 9, subquery-to-cte 1, final-cte 5, case-over-if 1)
Left as it was: 2 (inside a Jinja block 1, written by a macro 1)
To decide: 7 (length-bytes 1, pipes-concat 1, join-using 1, comma-join 1, union-distinct 1, avoid-function 1, cast-function 1)
Time: <ms> ms (<ms> ms to read the project)
Lines are those of each model after its changes: the text --out writes.
```

## text with a problem in dbt_s2.yml

The problems of `dbt_s2.yml` come after the places read, as the problems of `dbt-s2 lint`
do, then a blank line, then the models; they do not stop the run. Here `dbt_s2.yml` has the
line `  final_cte_name: x` under `style:`. The first lines:

```
Rules: built in, dbt_s2.yml

dbt_s2.yml:3:3  warning  style-file
    `final_cte_name` is not a key under `style`. The keys are: final_cte, imports, remove_comments_starting_with, avoid_functions, not_equal, alias_as, join_type, outer_join, cast_style, coalesce, union_distinct, order_direction, count_star, else_null, qualify_columns, final_cte_when, sql_case, layout, function_renames, type_renames, custom_rules.

models/marts/customer_orders.sql  18 changes by 10 rules · 1 to decide
    changes  imports-first 2, subquery-to-cte 1, final-cte 1, case-over-if 1, not-equal 1, alias-as 8, join-type 1, coalesce 1, function-names 1, comment-remove 1
    decide   line 21   cast-function    whether `cast(… as date)` and `… :> date` are the same thing depends on how the warehouse converts a value that is no date, and dbt S2 has not read that from the warehouse yet: go live once
```

## text with a model that does not compile

A model that does not compile is listed, with the reason, and the run goes on. Here
`models/marts/broken.sql` is `select nvl(o.nothing_like_it, 0) x from {{ ref("stg_orders") }} o`.
The first lines after the places read:

```
models/marts/broken.sql  does not compile: it reads a column that is not found, at line 1
models/marts/customer_orders.sql  18 changes by 10 rules · 1 to decide
```

## json

`dbt-s2 style --project <copy of style_vault> --format json`.

```json
{
  "load_problems": [],
  "models": [
    {
      "changed": {
        "alias-as": 8,
        "case-over-if": 1,
        "coalesce": 1,
        "comment-remove": 1,
        "final-cte": 1,
        "function-names": 1,
        "imports-first": 2,
        "join-type": 1,
        "not-equal": 1,
        "subquery-to-cte": 1
      },
      "changed_by_project_rules": {},
      "decide": [
        {
          "line": 21,
          "rule": "cast-function",
          "what": "whether `cast(… as date)` and `… :> date` are the same thing depends on how the warehouse converts a value that is no date, and dbt S2 has not read that from the warehouse yet: go live once"
        }
      ],
      "left": [],
      "ms": 0,
      "outcome": "changed",
      "path": "models/marts/customer_orders.sql",
      "reason": null
    },
    {
      "changed": {},
      "changed_by_project_rules": {},
      "decide": [],
      "left": [],
      "ms": 0,
      "outcome": "nothing",
      "path": "models/marts/hand_imports.sql",
      "reason": null
    },
    {
      "changed": {
        "coalesce": 1,
        "final-cte": 1,
        "imports-first": 1,
        "not-equal": 1
      },
      "changed_by_project_rules": {},
      "decide": [],
      "left": [
        {
          "class": "jinja_block",
          "line": 9,
          "reason": "`nvl` is inside a Jinja block (`{% if … %}`), which can render another text",
          "rule": "coalesce"
        },
        {
          "class": "macro_call",
          "line": 13,
          "reason": "`ucase` is written by the macro call `{{ upper_status('o.status') }}`, not in this file",
          "rule": "function-names"
        }
      ],
      "ms": 0,
      "outcome": "changed",
      "path": "models/marts/order_blocks.sql",
      "reason": null
    },
    {
      "changed": {
        "coalesce": 1,
        "final-cte": 1,
        "imports-first": 4
      },
      "changed_by_project_rules": {},
      "decide": [
        {
          "line": 12,
          "rule": "length-bytes",
          "what": "`length()` counts bytes; `char_length()` counts characters"
        },
        {
          "line": 13,
          "rule": "pipes-concat",
          "what": "`||` joins text only when `sql_mode` holds `PIPES_AS_CONCAT`; otherwise it is OR"
        },
        {
          "line": 15,
          "rule": "avoid-function",
          "what": "`str_to_date` is on this project's list of functions to avoid: use `to_date`, because its result is a binary type"
        },
        {
          "line": 16,
          "rule": "comma-join",
          "what": "tables separated by a comma are a cross join: write `cross join`, or join them with `on`"
        },
        {
          "line": 18,
          "rule": "union-distinct",
          "what": "`union` removes duplicate rows: `union all` keeps them, `union distinct` says what `union` does"
        },
        {
          "line": 26,
          "rule": "join-using",
          "what": "`using (customer_id)` returns that column once, and `select *` shows it once; `on` names both sides"
        }
      ],
      "left": [],
      "ms": 0,
      "outcome": "changed",
      "path": "models/marts/order_checks.sql",
      "reason": null
    },
    {
      "changed": {
        "final-cte": 1,
        "imports-first": 1
      },
      "changed_by_project_rules": {},
      "decide": [],
      "left": [],
      "ms": 0,
      "outcome": "changed",
      "path": "models/staging/stg_customers.sql",
      "reason": null
    },
    {
      "changed": {
        "final-cte": 1,
        "imports-first": 1
      },
      "changed_by_project_rules": {},
      "decide": [],
      "left": [],
      "ms": 0,
      "outcome": "changed",
      "path": "models/staging/stg_orders.sql",
      "reason": null
    }
  ],
  "problems": [],
  "rules_from": ["built in", "dbt_s2.yml"],
  "write_failures": [],
  "totals": {
    "decide": {
      "avoid-function": 1,
      "cast-function": 1,
      "comma-join": 1,
      "join-using": 1,
      "length-bytes": 1,
      "pipes-concat": 1,
      "union-distinct": 1
    },
    "left": {
      "jinja_block": 1,
      "macro_call": 1,
      "not_in_file": 0,
      "proof_failed": 0,
      "rule_refuses": 0
    },
    "load_ms": 0,
    "load_problems": 0,
    "models": {
      "changed": 5,
      "does_not_compile": 0,
      "failed": 0,
      "nothing": 1,
      "nothing_proven": 0
    },
    "ms": 0,
    "places": {
      "alias-as": 8,
      "case-over-if": 1,
      "coalesce": 3,
      "comment-remove": 1,
      "final-cte": 5,
      "function-names": 1,
      "imports-first": 9,
      "join-type": 1,
      "not-equal": 2,
      "subquery-to-cte": 1
    },
    "places_by_project_rules": {}
  }
}
```
