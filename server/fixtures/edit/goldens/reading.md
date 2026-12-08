# Reading a model: colours, folding, selection, symbols, highlights, links, hints, the model graph

Golden answers for the reading aids of L3 that are not hover (hover has `hovers.md`). Names come
from the `lint_vault` fixture; unless a case says otherwise the file is
`models/marts/customer_orders.sql`. Positions are `line:column-line:column`, 1-based, end
exclusive. Lines alone (`20-36`) are whole lines.

Three rules hold for all of them.

1. **They answer while you type.** Folding and the colours of Jinja never need SQL that reads
   completely. What needs the names of the file (colours of names, highlights, selection) answers
   from the last text that read, moved with the text, and says nothing about the part that changed.
2. **Nothing is a guess.** A name gets a colour, a link or a hint only when dbt S2 knows what it
   is. A name it knows nothing about keeps the plain colour of the grammar, which is how an
   unknown name looks different from a known one.
3. **At least what the editor did alone.** VS Code folds by indentation and selects by word when
   no extension answers. dbt S2 answers, so it must offer every fold a well-indented model had
   before, and more.
4. **A comment starts where SingleStore starts it.** `--` starts one only before a space, a
   control character (a tab, a line end) or the end of the text; `--1` and `--` before a
   non-breaking or wide space are two minus signs. So `select 2 --1; select 78` is two statements,
   and the second is read, folded and coloured as one.

## colours

The grammar colours keywords, strings, numbers, comments and the Jinja delimiters. On top of that
dbt S2 says what each **name** is. It uses VS Code's standard kinds, so every theme has a colour
for them.

```
what it is                                                      kind       marks
a CTE where it is defined                                       class      declaration
a table alias where it is defined                               class      declaration
a CTE, model, source or table where it is read                  class
the name before a dot (customers.)                              class
a model or source name inside ref( ) and source( )              class
a column                                                        property
a column alias where it is defined (as order_rank)              property   declaration
a function of SingleStore                                       function   defaultLibrary
a macro of the project or of a package it installs              macro
a macro of dbt or of the SingleStore adapter (ref, chunk_where) macro      defaultLibrary
a macro where it is defined ({% macro x( %})                    macro      declaration
a parameter of a macro where it is defined                      parameter  declaration
a Jinja variable where it is set ({% set x %}, {% for x in %})  variable   declaration
a Jinja variable where it is read (this, x)                     variable
a parameter name in a call (materialized=)                      parameter
a type in a cast                                                type
```

No kind at all: a column no input has, a table that is no CTE, model or source, and the text of a
string inside a Jinja tag other than the names above.

In a call with a dot (`adapter.dispatch(`) the name before the dot is a `variable` when the
template sets it or dbt provides it, and the name called is a `macro`. A method of a variable the
template set (`col.name.upper()`) has no kind.

A column whose name is also a keyword (`date`, `key`, `value`, `status`) is a `property` like any
other column; that is the case the grammar alone gets wrong.

Line 1, `with customers as (`:

```
1:6-1:15    class     declaration
```

Line 2, `    select * from {{ ref('hub_customer') }}`:

```
2:22-2:25   macro     defaultLibrary
2:27-2:39   class
```

Line 3, `    {{ chunk_where('hub_customer_hkey') }}`:

```
3:8-3:19    macro     defaultLibrary
```

Line 22, `        customers.hub_customer_hkey,`:

```
22:9-22:18  class
22:19-22:36 property
```

Line 28, `        row_number() over (`, and line 31, `        ) as order_rank`:

```
28:9-28:19  function  defaultLibrary
31:14-31:24 property  declaration
```

Line 45, `    max(case when order_rank = 1 then order_ts end) as last_order_ts`:

```
45:5-45:8   function  defaultLibrary
45:19-45:29 property
45:39-45:47 property
45:56-45:69 property  declaration
```

In `models/marts/dim_customer.sql`, line 6, `from {{ ref('hub_customer') }} as customers`:

```
6:9-6:12    macro     defaultLibrary
6:14-6:26   class
6:35-6:44   class     declaration
```

In `macros/import_chunked.sql`, lines 2 to 5. The SQL around the tags of a macro file has no
kinds: what it means is only known where the macro is called.

```
2:10-2:24   macro      declaration
2:25-2:35   parameter  declaration
2:37-2:46   parameter  declaration
3:4-3:14    variable
4:22-4:25   macro      defaultLibrary
4:26-4:36   variable
5:8-5:19    macro      defaultLibrary
5:20-5:29   variable
```

## folding

What folds, each from its first line to the last line it hides (the line with the closing
parenthesis or tag stays visible):

- a CTE, a subquery and any other parentheses that span more than one line;
- a clause (`select`, `from` with its joins, `where`, `group by`, `having`, `order by`) that hides
  at least two lines; a clause ends before a Jinja block that opens after the clause began, so
  no fold crosses a tag it does not hold;
- a `case` up to the line before its `end`;
- a Jinja block (`if`, `for`, `macro`, `set`, `call`, `filter`, `raw`, `test`, `snapshot`,
  `materialization`) up to the line before its closing tag; `elif` and `else` end one part and
  start the next;
- a Jinja expression or comment tag that spans more than one line (`{{ config(` … `) }}`);
- a run of comment lines, and a block comment (these have the kind `comment`);
- in a file with more than one statement, each statement.

`models/marts/customer_orders.sql`, in order:

```
1-3     customers
5-7     details
9-12    links
14-15   orders
17-18   countries
20-36   joined
21-31   select
28-30   over ( )
32-36   from
38-45   select
```

`server/fixtures/edit/format/before.sql` (a `config` over two lines and an `if` block):

```
1-2     config
4-6     customers
10-13   select
14-16   from
17-18   if
```

Folding reads the words and brackets of the text, never its meaning, so a file that is half
typed folds the same as a finished one, up to the first bracket that is not closed.

## selection

Expand Selection (Shift+Alt+Right) grows by what the text means. With the cursor in the first
`hub_customer_hkey` of line 34, each press gives:

```
34:25-34:42   the column name
34:19-34:42   links.hub_customer_hkey
34:19-34:72   the condition
34:5-34:72    the join
32:5-36:73    the from clause with its joins
21:5-36:73    the select of joined
20:1-37:2     the CTE joined
1:1-47:69     the statement
```

In text that does not read as SQL yet, the steps are: the word, the parentheses around it (each
pair in turn), the statement.

VS Code adds steps of its own (the part of a name between underscores, and each step again with
its indentation); dbt S2 turns both off for `jinja-sql`, so each press gives one of these steps.

## symbols

Go to Symbol in Workspace (Ctrl+T). Models, sources, seeds, snapshots and the project's macros
are found by any part of their name; a source table also by `source.table` (`raw.hub`). Columns
are searched only when the text has a dot: `model.column`. Order: a name that starts with the
text before one that only contains it; then models, sources, seeds, snapshots, macros, columns
(the columns of models before those of sources, seeds and snapshots); then by name. At most 200
answers. That order is the server's; the picker sorts the answers by its own score. Each row
says in words what it is (model, source, macro, column) beside the file.

`hub_cust`:

```
hub_customer          model    models/raw_vault/hub_customer.sql
raw.hub_customer      source   models/sources.yml:8
```

`chunk`:

```
import_chunked        macro    macros/import_chunked.sql:2
```

`sat_c.seg` (columns named like `seg` of models and sources named like `sat_c`):

```
sat_customer.segment      column   models/raw_vault/sat_customer.sql
raw.sat_customer.segment  column   models/sources.yml:24
```

## highlights

The cursor on a name marks every place of the same thing in the file: where it is defined
(`write`) and where it is used (`read`).

On `customers`, line 1:

```
1:6-1:15     write
22:9-22:18   read
23:9-23:18   read
29:26-29:35  read
32:10-32:19  read
33:49-33:58  read
34:45-34:54  read
```

On `order_rank`, line 45. The column is used in the last select and defined in the CTE `joined`:

```
31:14-31:24  write
45:19-45:29  read
```

On a name inside `ref( )`: every `ref` of that model in the file. On a macro call: every call of
that macro in the file.

## links

Ctrl+click, with the underline that shows it. The tooltip is what opens.

`ref('hub_customer')` on line 2: the name, `2:27-2:39`.

```
Open models/raw_vault/hub_customer.sql
```

`{{ source('raw', 'hub_customer') }}` in `models/raw_vault/hub_customer.sql`, line 1: two links.
The source name, `1:67-1:70`, and the table name, `1:74-1:86`:

```
Open models/sources.yml, line 4
```

```
Open models/sources.yml, line 8
```

A `ref` or `source` that names nothing has no link (it has an error instead). `{{ doc('x') }}`
links to the line of its `{% docs x %}` block.

## hints

After a `*` whose columns are known, in small type: how many columns it stands for. The tooltip
lists them, one per line. Setting `dbtS2.inlayHints.starColumns` (on by default) turns it off.

Line 2 (`select * from {{ ref('hub_customer') }}`), after `2:13`:

```
3 columns
```

Its tooltip:

```
hub_customer_hkey
customer_bk
dv_load_ts
```

Line 6 (`sat_customer`): `5 columns`. Line 10 (`link_customer_order`): `4 columns`. Line 15
(`sat_order`): `3 columns`. Line 18 (`ref_country`): `2 columns`. A star over one column says
`1 column`.

`models/staging/stg_orders_stream.sql`, line 1 (`select * from` a source that declares no
columns): no hint.

## model graph

Show Call Hierarchy on a model, from anywhere in its file or on a `ref` of it. VS Code calls the
two directions "incoming calls" and "outgoing calls"; for a model they are **read by** and
**reads**.

The item for `hub_customer`:

```
hub_customer   models/raw_vault/hub_customer.sql
```

Incoming (the models that read it), by name; each opens at its `ref`:

```
all_keys                 models/marts/all_keys.sql:2
customer_orders          models/marts/customer_orders.sql:2
customer_orders_lost     models/marts/customer_orders_lost.sql:2
customers_with_orders    models/marts/customers_with_orders.sql:2
dim_customer             models/marts/dim_customer.sql:6
orders_per_customer_bk   models/marts/orders_per_customer_bk.sql:2
```

Outgoing (what it reads); opens at the `source` call:

```
raw.hub_customer         models/sources.yml:8
```

## To verify when this is built

- The colour kinds in two themes (Dark Modern and Light Modern), as screenshots, with no other
  Jinja or dbt extension installed: a CTE, a column and a function must be three different
  colours in both, and a model name inside `ref( )` must not look like an ordinary string.
- That VS Code keeps the provider's folds when the SQL is half typed, and that the fold list of
  `customer_orders.sql` holds every fold indentation gave before (it was checked by hand).
- Workspace symbols at real size: at most 100 ms for a search over about 1,900 models.
