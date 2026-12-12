# The rules of a project: the texts a user reads

Golden texts for *dbt S2: Show Rules*, *dbt S2: Create dbt_s2.yml*, `dbt-s2 rules`, the end
of *Explain Rule* and the message when a setting changes nothing. Tests compare against the
text inside each fence. The project is `server/fixtures/style_vault`.

Each rule takes its state from the most specific place that names it; each value of the
house style, whole, too. The places, the least specific first: built in, your user
settings, the project file (`dbt_s2.yml`), the workspace's settings, the folder's settings
(a workspace of several folders), the command line (`dbt-s2 lint --skip` and `--only`).

## the places of shop

The project file is `server/fixtures/edit/rules/shop_dbt_s2.yml`, the user settings
`shop_user_settings.json`, the workspace's settings `shop_workspace_settings.json`. They
disagree in places: the file turns `join-type` off and `alias-as` on, decides `length-bytes`
and names `select-star`, misspells a rule on line 5; the user turns `select-star` off; the
workspace turns `alias-as` off and asks `fix` of `select-star`, which has none.

## show rules

*dbt S2: Show Rules* for `style_vault` with the places of shop: a Markdown document. A `|`
of a text is written `\|` inside a table.

```
# Rules of style_vault

Each rule takes its state from the most specific place that names it:
built in, then your user settings, then dbt_s2.yml, then the workspace's settings.

## Style rules that Refactor File writes

| Rule | State | Named by | What it is |
|---|---|---|---|
| not-equal | on | built in | `<>` is written `!=` |
| alias-as | off | the workspace's settings | an alias is introduced with `as`. dbt_s2.yml, line 4, says on. |
| join-type | off | dbt_s2.yml, line 3 | `join` is written `inner join` |
| cast-operator | on | built in | `cast(x as t)` and `convert(x, t)` are written `x :> t` where `t` is `date`, `datetime` or `time`, from conversion level 7.0 (a `time`: 8.0) and for a value whose type is known and is no decimal with a fraction, float, double or bit, and `x :> varchar(n)` where `t` is `char(n)` and `x` is known to be no float or double |
| coalesce | on | built in | `nvl` and `ifnull` are written `coalesce` |
| function-names | on | built in | `lcase`, `ucase`, `character_length`, `now()`, `curdate()` and `curtime()` are written `lower`, `upper`, `char_length`, `current_timestamp()`, `current_date()` and `current_time()` |
| type-names | on | built in | `dec` and `real` in a cast, and `fixed` and `numeric` after `:>`, are written `decimal` and `double` |
| outer-join | on | built in | `left join` is written as the project spells outer joins: with or without `outer` |
| redundant-else-null | on | built in | `else null` of a `case` is left out |
| order-direction | off | built in | `asc` in an `order by` is written as the project spells it: left out or written |
| count-star | off | built in | `count(1)` and `count(*)` are written as the project spells them |
| keyword-case | off | built in | SQL keywords are written in the case the project chooses |
| comment-remove | on | built in | comments that the project asks to remove are removed |
| imports-first | on | built in | every `ref` and `source` is read in an import at the top |
| subquery-to-cte | on | built in | a subquery in `from` or `join` becomes a CTE |
| final-cte | on | built in | the model ends in `select * from final` |
| qualify-columns | on | built in | the columns of a select that reads several inputs carry the name of their input |
| case-over-if | on | built in | `if(c, a, b)` is written `case when c then a else b end` |
| case-over-decode | on | built in | `decode(x, s1, r1, …)` is written `case x when s1 then r1 … end` |

## Style rules to decide

| Rule | State | Named by | What it is |
|---|---|---|---|
| cast-function | on | built in | `cast(x as t)` and `convert(x, t)` for which no type after `:>` returns the same |
| length-bytes | fix | dbt_s2.yml, line 6 | `length(x)` counts bytes, where `char_length(x)` counts characters |
| pipes-concat | on | built in | `a \|\| b` joins text only under `PIPES_AS_CONCAT`, and is OR otherwise |
| join-using | on | built in | `using (…)` returns the joined columns once, where `on` keeps both |
| comma-join | on | built in | tables separated by a comma |
| is-null-operator | on | built in | `x = null` and `x != null` are never true: `is null` is meant |
| union-distinct | on | built in | `union` with neither `all` nor `distinct` |
| avoid-function | on | built in | a function that the project asks to avoid |

## Checks

| Rule | State | Named by | What it is |
|---|---|---|---|
| chunk-join | on | built in | a join between two chunk-filtered inputs that does not match their filter columns |
| chunk-repeat | on | built in | rows that every chunk of a rebuild returns again |
| chunk-group | on | built in | a GROUP BY, DISTINCT or aggregate that leaves out the chunk key |
| chunk-window | on | built in | a window that is not partitioned by the chunk key |
| chunk-limit | on | built in | a LIMIT in a chunked rebuild |
| chunk-no-key | on | built in | chunks with nothing to split on |
| chunk-output | on | built in | chunks that split the result instead of the inputs |
| key-column | on | built in | a key setting that names a column the model does not return |
| table-keys | on | built in | key settings that SingleStore refuses together |
| shard-key | on | built in | a shard key that the joins on the table do not use |
| yaml-column | on | built in | a column the YAML lists and the SQL does not return |
| contract-column | on | built in | an enforced contract whose columns differ from the SQL |
| select-star | on | dbt_s2.yml, line 7 | a star over a table whose columns are not known. Your user settings say off. |

## Values of the house style

| Value | In force | Named by |
|---|---|---|
| final_cte | `final` | built in |
| imports | the macro `import_inputs` | dbt_s2.yml, line 11 |
| remove_comments_starting_with | `Migrated from:` | dbt_s2.yml, line 25 |
| avoid_functions | `str_to_date` | dbt_s2.yml, line 27 |

## Style packs

A pack is a preset or a file that `extends:` names; what the file itself names wins over it.

| Pack | What it is | Extended by |
|---|---|---|
| singlestore | the House style as SingleStore reads best | not extended |
| dbt-labs | the style guide of dbt Labs | not extended |
| ansi-sql | spellings that every database reads | not extended |
| minimal | only the rules that cannot change a result | not extended |

## Problems

- dbt_s2.yml, line 5: no rule is named `alias-ass`. Did you mean `alias-as`?
- The workspace's settings: `select-star` has no fix to decide: write `on` or `off`.

To change a rule: the light bulb on one of its findings, `dbtS2.rules` in the settings, or `rules:` in dbt_s2.yml.
```

## create

*dbt S2: Create dbt_s2.yml* in `style_vault` without a project file, where nothing is set
but `"dbtS2.rules": {"join-type": "off"}` in the workspace's settings: the file it writes.
Every rule and every value as it is in force, so that what applied until then stands in
the file. A comment ends at column 100: a summary that is longer is cut at a word with `…`
(the whole text is in *Explain Rule*); what a place other than built in said is kept.

```
# dbt S2: the checks and the house style of this project.
# A rule is on, off or, for a rule to decide, fix. The more specific place wins:
# built in, then your user settings, then this file, then the workspace's settings.
# "dbt S2: Show Rules" says what is in force and where it comes from.
# To start from a style pack: extends: [dbt-labs] (singlestore, dbt-labs, ansi-sql, minimal),
# or a relative path to a file of this repository that ends in .yml.
rules:
  # Style rules that Refactor File writes. Each change is proven to return the same.
  not-equal: on             # `<>` is written `!=`
  alias-as: on              # an alias is introduced with `as`
  join-type: off            # `join` is written `inner join` (was off in the workspace's settings)
  cast-operator: on         # `cast(x as t)` and `convert(x, t)` are written `x :> t` where `t` is …
  coalesce: on              # `nvl` and `ifnull` are written `coalesce`
  function-names: on        # `lcase`, `ucase`, `character_length`, `now()`, `curdate()` and …
  type-names: on            # `dec` and `real` in a cast, and `fixed` and `numeric` after `:>`, …
  outer-join: on            # `left join` is written as the project spells outer joins: with or …
  redundant-else-null: on   # `else null` of a `case` is left out
  order-direction: off      # `asc` in an `order by` is written as the project spells it: left out …
  count-star: off           # `count(1)` and `count(*)` are written as the project spells them
  keyword-case: off         # SQL keywords are written in the case the project chooses
  comment-remove: on        # comments that the project asks to remove are removed
  imports-first: on         # every `ref` and `source` is read in an import at the top
  subquery-to-cte: on       # a subquery in `from` or `join` becomes a CTE
  final-cte: on             # the model ends in `select * from final`
  qualify-columns: on       # the columns of a select that reads several inputs carry the name of …
  case-over-if: on          # `if(c, a, b)` is written `case when c then a else b end`
  case-over-decode: on      # `decode(x, s1, r1, …)` is written `case x when s1 then r1 … end`

  # Style rules to decide. `fix` lets Refactor File make the fix; it changes what a
  # model returns in the cases that Explain Rule names.
  cast-function: on         # `cast(x as t)` and `convert(x, t)` for which no type after `:>` …
  length-bytes: on          # `length(x)` counts bytes, where `char_length(x)` counts characters
  pipes-concat: on          # `a || b` joins text only under `PIPES_AS_CONCAT`, and is OR otherwise
  join-using: on            # `using (…)` returns the joined columns once, where `on` keeps both
  comma-join: on            # tables separated by a comma
  is-null-operator: on      # `x = null` and `x != null` are never true: `is null` is meant
  union-distinct: on        # `union` with neither `all` nor `distinct`
  avoid-function: on        # a function that the project asks to avoid

  # Checks.
  chunk-join: on            # a join between two chunk-filtered inputs that does not match their …
  chunk-repeat: on          # rows that every chunk of a rebuild returns again
  chunk-group: on           # a GROUP BY, DISTINCT or aggregate that leaves out the chunk key
  chunk-window: on          # a window that is not partitioned by the chunk key
  chunk-limit: on           # a LIMIT in a chunked rebuild
  chunk-no-key: on          # chunks with nothing to split on
  chunk-output: on          # chunks that split the result instead of the inputs
  key-column: on            # a key setting that names a column the model does not return
  table-keys: on            # key settings that SingleStore refuses together
  shard-key: on             # a shard key that the joins on the table do not use
  yaml-column: on           # a column the YAML lists and the SQL does not return
  contract-column: on       # an enforced contract whose columns differ from the SQL
  select-star: on           # a star over a table whose columns are not known

style:
  final_cte: final          # the name of the last CTE
  imports:
    style: cte              # cte, or macro with `macro`, `call` and `entries`
  remove_comments_starting_with: []
  avoid_functions: []
```

## create with values

The same, where the user settings name `"dbtS2.style.finalCte": "last"` and
`"dbtS2.style.removeCommentsStartingWith": ["Migrated from:", "it's old"]` and the workspace's
settings the imports of shop: the `style` part of the file it writes. A text is written in
single quotes, or in double quotes when it holds one.

```
style:
  final_cte: last           # the name of the last CTE (was set in your user settings)
  imports:                  # (was set in the workspace's settings)
    style: macro            # cte, or macro with `macro`, `call` and `entries`
    macro: import_inputs
    call: "{{\n    import_inputs(\n        [\n            {entries}\n        ]\n    )\n}}\n"
    entries:
      ref: '{"input": "{model}"}'
      source: '{"input": "{table}", "source": "{source}"}'
  remove_comments_starting_with:  # (was set in your user settings)
    - 'Migrated from:'
    - "it's old"
  avoid_functions: []
```

## dbt-s2 rules

`dbt-s2 rules --project <copy of style_vault>` where the copy holds the project file of shop
as `dbt_s2.yml` and the workspace's settings of shop as `.vscode/settings.json`. The command
line reads no user settings. Plain columns: rule, state, place, what it is (and what a less
specific place said).

```
Rules: built in, dbt_s2.yml, .vscode/settings.json

Each rule takes its state from the most specific place that names it:
built in, then dbt_s2.yml, then the workspace's settings.

Style rules that Refactor File writes
  not-equal            on   built in                  `<>` is written `!=`
  alias-as             off  the workspace's settings  an alias is introduced with `as`. dbt_s2.yml, line 4, says on.
  join-type            off  dbt_s2.yml, line 3        `join` is written `inner join`
  cast-operator        on   built in                  `cast(x as t)` and `convert(x, t)` are written `x :> t` where `t` is `date`, `datetime` or `time`, from conversion level 7.0 (a `time`: 8.0) and for a value whose type is known and is no decimal with a fraction, float, double or bit, and `x :> varchar(n)` where `t` is `char(n)` and `x` is known to be no float or double
  coalesce             on   built in                  `nvl` and `ifnull` are written `coalesce`
  function-names       on   built in                  `lcase`, `ucase`, `character_length`, `now()`, `curdate()` and `curtime()` are written `lower`, `upper`, `char_length`, `current_timestamp()`, `current_date()` and `current_time()`
  type-names           on   built in                  `dec` and `real` in a cast, and `fixed` and `numeric` after `:>`, are written `decimal` and `double`
  outer-join           on   built in                  `left join` is written as the project spells outer joins: with or without `outer`
  redundant-else-null  on   built in                  `else null` of a `case` is left out
  order-direction      off  built in                  `asc` in an `order by` is written as the project spells it: left out or written
  count-star           off  built in                  `count(1)` and `count(*)` are written as the project spells them
  keyword-case         off  built in                  SQL keywords are written in the case the project chooses
  comment-remove       on   built in                  comments that the project asks to remove are removed
  imports-first        on   built in                  every `ref` and `source` is read in an import at the top
  subquery-to-cte      on   built in                  a subquery in `from` or `join` becomes a CTE
  final-cte            on   built in                  the model ends in `select * from final`
  qualify-columns      on   built in                  the columns of a select that reads several inputs carry the name of their input
  case-over-if         on   built in                  `if(c, a, b)` is written `case when c then a else b end`
  case-over-decode     on   built in                  `decode(x, s1, r1, …)` is written `case x when s1 then r1 … end`

Style rules to decide
  cast-function        on   built in                  `cast(x as t)` and `convert(x, t)` for which no type after `:>` returns the same
  length-bytes         fix  dbt_s2.yml, line 6        `length(x)` counts bytes, where `char_length(x)` counts characters
  pipes-concat         on   built in                  `a || b` joins text only under `PIPES_AS_CONCAT`, and is OR otherwise
  join-using           on   built in                  `using (…)` returns the joined columns once, where `on` keeps both
  comma-join           on   built in                  tables separated by a comma
  is-null-operator     on   built in                  `x = null` and `x != null` are never true: `is null` is meant
  union-distinct       on   built in                  `union` with neither `all` nor `distinct`
  avoid-function       on   built in                  a function that the project asks to avoid

Checks
  chunk-join           on   built in                  a join between two chunk-filtered inputs that does not match their filter columns
  chunk-repeat         on   built in                  rows that every chunk of a rebuild returns again
  chunk-group          on   built in                  a GROUP BY, DISTINCT or aggregate that leaves out the chunk key
  chunk-window         on   built in                  a window that is not partitioned by the chunk key
  chunk-limit          on   built in                  a LIMIT in a chunked rebuild
  chunk-no-key         on   built in                  chunks with nothing to split on
  chunk-output         on   built in                  chunks that split the result instead of the inputs
  key-column           on   built in                  a key setting that names a column the model does not return
  table-keys           on   built in                  key settings that SingleStore refuses together
  shard-key            on   built in                  a shard key that the joins on the table do not use
  yaml-column          on   built in                  a column the YAML lists and the SQL does not return
  contract-column      on   built in                  an enforced contract whose columns differ from the SQL
  select-star          on   dbt_s2.yml, line 7        a star over a table whose columns are not known

Values of the house style
  final_cte                      `final`                    built in
  imports                        the macro `import_inputs`  dbt_s2.yml, line 11
  remove_comments_starting_with  `Migrated from:`           dbt_s2.yml, line 25
  avoid_functions                `str_to_date`              dbt_s2.yml, line 27

Style packs
  singlestore          the House style as SingleStore reads best    not extended
  dbt-labs             the style guide of dbt Labs                  not extended
  ansi-sql             spellings that every database reads          not extended
  minimal              only the rules that cannot change a result   not extended

Problems
  dbt_s2.yml, line 5: no rule is named `alias-ass`. Did you mean `alias-as`?
  The workspace's settings: `select-star` has no fix to decide: write `on` or `off`.

To change a rule: `rules:` in dbt_s2.yml, or `dbtS2.rules` in the settings.
```

## dbt-s2 rules json

`dbt-s2 rules --project <the same copy> --format json`. The test compares the JSON, not
its layout; here one rule per line. Every rule is listed, in the order above; a place is
`built_in`, `user_settings`, `project_file`, `workspace_settings`, `folder_settings` or
`command_line`; `line` is the line in the project file, else `null`. `others`: the less
specific places that said something else. A value of the first four is in force as the project
file writes it; any other is the line the text shows. `extends` and `custom_rules` list the packs
and the rules the project defines (none here).

```json
{
  "rules_from": ["built in", "dbt_s2.yml", ".vscode/settings.json"],
  "rules": [
    {"rule": "not-equal", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "alias-as", "group": "written", "state": "off", "named_by": {"place": "workspace_settings", "line": null}, "others": [{"place": "project_file", "line": 4, "state": "on"}]},
    {"rule": "join-type", "group": "written", "state": "off", "named_by": {"place": "project_file", "line": 3}, "others": []},
    {"rule": "cast-operator", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "coalesce", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "function-names", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "type-names", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "outer-join", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "redundant-else-null", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "order-direction", "group": "written", "state": "off", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "count-star", "group": "written", "state": "off", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "keyword-case", "group": "written", "state": "off", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "comment-remove", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "imports-first", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "subquery-to-cte", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "final-cte", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "qualify-columns", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "case-over-if", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "case-over-decode", "group": "written", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "cast-function", "group": "decide", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "length-bytes", "group": "decide", "state": "fix", "named_by": {"place": "project_file", "line": 6}, "others": []},
    {"rule": "pipes-concat", "group": "decide", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "join-using", "group": "decide", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "comma-join", "group": "decide", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "is-null-operator", "group": "decide", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "union-distinct", "group": "decide", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "avoid-function", "group": "decide", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "chunk-join", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "chunk-repeat", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "chunk-group", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "chunk-window", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "chunk-limit", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "chunk-no-key", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "chunk-output", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "key-column", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "table-keys", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "shard-key", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "yaml-column", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "contract-column", "group": "check", "state": "on", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"rule": "select-star", "group": "check", "state": "on", "named_by": {"place": "project_file", "line": 7}, "others": []}
  ],
  "values": [
    {"value": "final_cte", "in_force": "final", "named_by": {"place": "built_in", "line": null}, "others": []},
    {"value": "imports", "in_force": {"style": "macro", "macro": "import_inputs", "call": "{{\n    import_inputs(\n        [\n            {entries}\n        ]\n    )\n}}\n", "entries": {"ref": "{\"input\": \"{model}\"}", "source": "{\"input\": \"{table}\", \"source\": \"{source}\"}"}}, "named_by": {"place": "project_file", "line": 11}, "others": []},
    {"value": "remove_comments_starting_with", "in_force": ["Migrated from:"], "named_by": {"place": "project_file", "line": 25}, "others": []},
    {"value": "avoid_functions", "in_force": [{"name": "str_to_date", "use": "to_date", "because": "its result is a binary type"}], "named_by": {"place": "project_file", "line": 27}, "others": []},
    {"in_force": "`!=`", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "not_equal"},
    {"in_force": "columns explicit, tables explicit", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "alias_as"},
    {"in_force": "explicit", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "join_type"},
    {"in_force": "implicit", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "outer_join"},
    {"in_force": "operator", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "cast_style"},
    {"in_force": "coalesce", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "coalesce"},
    {"in_force": "none", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "union_distinct"},
    {"in_force": "implicit", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "order_direction"},
    {"in_force": "star", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "count_star"},
    {"in_force": "implicit", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "else_null"},
    {"in_force": "scope multi_input, order_by ignore", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "qualify_columns"},
    {"in_force": "always", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "final_cte_when"},
    {"in_force": "keywords follow-file, functions follow-file, types follow-file", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "sql_case"},
    {"in_force": "indent follow-file, commas follow-file", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "layout"},
    {"in_force": "none", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "function_renames"},
    {"in_force": "none", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "type_renames"},
    {"in_force": "none", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "custom_rules"},
    {"in_force": "none", "named_by": {"line": null, "place": "built_in"}, "others": [], "value": "extends"}
  ],
  "extends": [],
  "custom_rules": [],
  "problems": [
    {"place": "project_file", "file": "dbt_s2.yml", "line": 5, "column": 3, "message": "no rule is named `alias-ass`. Did you mean `alias-as`?"},
    {"place": "workspace_settings", "file": ".vscode/settings.json", "line": null, "column": null, "message": "`select-star` has no fix to decide: write `on` or `off`."}
  ]
}
```

## the first lines of lint and style

`dbt-s2 lint` and `dbt-s2 style` say which places they read in their first line, and in
JSON as `rules_from`. The project file and the settings file are named as read, the
settings file from the project folder; `--skip` and `--only` are the command line.

```
Rules: built in
```

```
Rules: built in, dbt_s2.yml, .vscode/settings.json, the command line
```

## explain

*Explain Rule* ends with the rule's state in the project and the place that named it, with
the places of shop: `select-star`, `alias-as`, `not-equal`.

```
In style_vault, `select-star` is on: dbt_s2.yml, line 7, names it. Your user settings say off.
```

```
In style_vault, `alias-as` is off: the workspace's settings name it. dbt_s2.yml, line 4, says on.
```

```
In style_vault, `not-equal` is on, as built in: no place names it.
```

## a setting that changes nothing

Said once per change, with *Show Rules*: someone sets a rule or a value in a place, and a
more specific place names it.

```
`select-star` stays on in style_vault: dbt_s2.yml names it, and the project file wins over your user settings.
```

```
`final_cte` stays as it is in style_vault: the workspace's settings name it, and they win over dbt_s2.yml.
```

## the project file's problems

`dbt_s2.yml` in its new form, with one mistake of each kind of `rules:` and the two keys
that went (`server/fixtures/edit/rules/mistakes_dbt_s2.yml`), as
`line:column-line:column  text`.

```
3:3-3:16  no rule is named `union-distint`. Did you mean `union-distinct`?
4:3-4:18  no rule is named `nothing-like-it`. The rules are listed by dbt S2: Show Rules.
5:14-5:19  `rules.not-equal` must be `on`, `off` or `fix`; here it is `maybe`.
6:16-6:19  `select-star` has no fix to decide: write `on` or `off`.
7:13-7:16  `coalesce` has no fix to decide: write `on` or `off`.
8:3-8:12  `join-type` is named a second time: dbt S2 reads line 2.
10:3-10:6  `off` is written under `rules:`, one line per rule: `union-distinct: off`.
11:3-11:10  `decided` is written under `rules:`, one line per rule: `length-bytes: fix`.
```

## a second project file

A folder with `dbt_s2.yml` and `dbt-s2.yaml`: the first is read, the other gets this problem
on its first line.

```
not read: dbt S2 reads `dbt_s2.yml` of this folder
```
