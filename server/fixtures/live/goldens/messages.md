# Live mode: the texts a user reads

Golden texts for M6. Tests compare against these blocks verbatim (the text inside each fence).
Names come from the `live_shop` fixture. Words that never appear in any of them: ADBC, Arrow,
sidecar. The word snapshot appears only where it names a dbt snapshot of the project
(`run-statement-model`), never for what dbt S2 itself stores.

Numbers use a comma for thousands. Times: `0.4 s` below ten seconds, `12 s` from ten, `1 min 05 s`
from sixty. Segments of a result header are joined by ` · `.

## consent-prompt

Modal. Button: `Go live`. Asked once per host, port and user.

```
Go live on 127.0.0.1:3306 as dbt_s2_dev?

Target default of profile live_shop, database dbt_s2_fixture.

dbt S2 only sends read-only statements: the SELECT you preview, check, explain or profile, and column lists from information_schema. It runs your SELECT as written, including any functions it calls. Everything it sends is kept in the statement log.

The password comes from your dbt profile. dbt S2 does not store or show it.
```

## missing-variable

```
Cannot go live: the dbt profile needs SINGLESTORE_PASS, which is not set. dbt S2 reads variables from your shell, .env, .devcontainer/.env and the file in dbtS2.envFile.
```

## missing-variables

```
Cannot go live: the dbt profile needs SINGLESTORE_HOST and SINGLESTORE_PASS, which are not set. dbt S2 reads variables from your shell, .env, .devcontainer/.env and the file in dbtS2.envFile.
```

## missing-variable-cli

`dbt-s2 ping`, `sync` and `preview`. The command line reads the same files as the editor, in
the same order; a file's value wins over the shell's.

```
Cannot go live: the dbt profile needs SINGLESTORE_PASS, which is not set. dbt-s2 reads variables from your shell, then .env and .devcontainer/.env in the current folder and in the project folder, then the file in --env-file.
```

## missing-variables-cli

```
Cannot go live: the dbt profile needs SINGLESTORE_HOST and SINGLESTORE_PASS, which are not set. dbt-s2 reads variables from your shell, then .env and .devcontainer/.env in the current folder and in the project folder, then the file in --env-file.
```

## not-singlestore

```
Cannot go live: target default of profile live_shop is of type postgres. dbt S2 connects to SingleStore only.
```

## cannot-connect

```
Cannot reach 127.0.0.1:3399 (connection refused). dbt S2 stays offline.
```

## access-denied

```
SingleStore refused the login for dbt_s2_dev on 127.0.0.1:3306 (1045). Check the user and password in your dbt profile. dbt S2 stays offline.
```

## string-rules

```
Cannot go live: this session uses sql_mode ANSI_QUOTES, which changes where text values end. dbt S2 cannot promise read-only statements under it.
```

## reading-rules

Every new session sends a fixed check of how the server reads comments and strings; any
other answer than the expected one refuses live mode. The difference shown here is the
one a server reading `--` without a following space as a comment would give.

```
SingleStore at 127.0.0.1:3306 reads comments or strings differently from dbt S2 (dash_comment is 12, expected 5). dbt S2 stays offline.
```

## driver-not-found

```
Cannot go live: the SingleStore driver was not found. Tried:
  /path/to/extensions/dbt-s2/server/lib/dbt/libadbc_driver_singlestore.so
Set dbtS2.live.driverPath to the file, then restart the dbt S2 server.
```

## result-header-model

```
order_payments · default · 37 rows · 0.4 s
```

## result-header-cte-capped

```
paid · order_payments · default · 200 rows, more exist · 1.8 s
```

## result-header-substituted

```
daily_revenue · default · 200 rows, more exist · 2.3 s · 2 tables from the shared build (run), 1 computed on the fly
```

## result-header-incremental

```
orders_incremental · default · incremental run · 12 rows · 0.3 s · last saved version
```

## result-header-empty

```
stg_payments · default · 0 rows · 0.2 s
```

## result-header-cancelled

```
order_payments · default · cancelled after 4.2 s
```

## result-header-time-limit

```
customer_orders · default · stopped after 60 s (time limit)
```

## result-header-size-limit

```
stg_customers · default · 1,204 rows, stopped at 16 MB · 3.1 s
```

## result-header-rejected

```
order_payments · default · failed after 0.3 s
```

## result-header-not-sent

Nothing was sent: the guard refused the statement, or a table it reads was not found.

```
customer_orders · default · not sent
```

## result-header-connection-lost

```
order_payments · default · connection lost after 12 s
```

## upstream-missing

Shown in the Results panel in place of rows. The first line is the problem's message, the
second its command. Until dbt S2 reads from the shared build or computes upstream models on
the fly, a missing upstream table stops the preview.

```
Cannot preview customer_orders: upstream model stg_customers is not built on target default (no table dbt_s2_fixture.stg_customers).
dbt run --select stg_customers
```

## upstream-missing-several

Models in dependency order, in the sentence and in the command.

```
Cannot preview order_payments: 2 upstream models are not built on target default (no tables dbt_s2_fixture.stg_orders, dbt_s2_fixture.stg_payments).
dbt run --select stg_orders stg_payments
```

## seed-missing

A missing seed is named as a seed, with the command that loads it. Several seeds: `N seeds
are not loaded … (no tables …)`; seeds and models together keep the wording of
upstream-missing-several, with `dbt build`.

```
Cannot preview customer_orders: seed regions is not loaded on target default (no table dbt_s2_fixture.regions).
dbt seed --select regions
```

## source-missing

A missing source comes before missing models: no dbt command builds it.

```
Cannot preview stg_orders: source shop.raw_orders was not found (no table dbt_s2_fixture.raw_orders that dbt_s2_dev may read).
```

## preview-time-limit

The problem of a preview whose outcome is `timedOut`.

```
Stopped after 60 s, the time limit in dbtS2.live.timeoutSeconds. The statement was cancelled on the server. Switch Keep alive on in the Results panel to run it without the limit.
```

## queries-all-lanes-taken

The answer, an error, to a preview, a scratch statement or a run that starts while 4 queries run. Nothing is cancelled, and the 4 go on.

```
4 queries are running. Cancel one, or wait for one to end.
```

## queries-rows-not-kept

The answer, an error, to a cell whose rows are no longer kept: the query ran again with its name, was closed, or older rows went to make room.

```
These rows are no longer kept. Run the query again.
```

## preview-size-limit

The problem of a preview that stopped at the byte cap: outcome `rows`, the rows read are shown, `moreRows` is true.

```
Stopped at 16 MB of rows: the page shows the rows read until then.
```

## preview-connection-lost

The problem of a preview whose outcome is `connectionLost`.

```
The connection to 127.0.0.1:3306 was lost while the statement ran.
```

## columns-unknown

A relation a macro asked about whose columns nothing knows. CLI: one line on stderr; language
server: one log line. Once per relation per command.

```
No columns known for dbt_s2_fixture.raw_payments_archive: the YAML lists none. dbt-s2 sync (Sync Catalog in VS Code) reads them from the warehouse.
```

## preview-offline

```
dbt S2 is offline. Go live first: the warehouse is only read while live.
```

## preview-incremental-empty

Above the empty grid, only when the incremental run was previewed. Button: `Preview full refresh`.

```
This is what the next incremental run would add to orders_incremental. Preview the full refresh to see the whole model.
```

## target-changed

Going live names the host, port and user the user accepted; the profile resolved to another
one since.

```
The connection changed since you were asked: it is now 127.0.0.1:3307 as dbt_s2_dev. Go live again to confirm it.
```

## save-not-read

A check, explain, profile or preview asked before its file's save was read waits for it, at
most 5 s. When the save is still not read then, nothing is sent and the request is answered
with this.
`{file}` is the file's path in the project.

```
Not sent: {file} changed since dbt S2 last read the project. Try again once it is read.
```

## save-not-compiling

The same, for a request (a preview too) whose file's save was read and not served because the
project does not compile, or because the project cannot be read at all: it is answered when it
is asked, or as soon as that is known, without waiting out the 5 s. A request whose save is
still to be read waits for that reading. Nothing is ever sent or answered from a reading
older than the save.

```
Not sent: {file} changed since dbt S2 last read the project, and the project does not compile now. Fix what Problems shows, then try again.
```

## live-crash

The answer to a preview, check, scratch run, explain or profile that failed inside dbt S2
itself; the log has the reason, and the next request is answered as usual.

```
dbt S2 failed while answering this request; the log says why.
```

## run-statement-none

Which statement *Run Statement* (and *Explain* in a scratch file) runs: the request carries the
cursor's line and character. The statement the cursor is in runs, from its first word to its
`;`. Outside any statement (a blank line, a comment, after a `;`) the nearest statement above
runs; when there is none above, the first one below. So in `select 'A'; select 'B'` the one
the cursor is in runs, and a cursor on a comment that opens the file runs the first
statement. Only a file without any statement answers, with the sentence below (while a Jinja
tag is open, with `run-statement-open-tag`):

```
There is no SQL statement in this file.
```

## run-statement-open-tag

While a Jinja tag of the file is not closed, no statement can be told apart: that is not a
file without statements.

```
Not run: a Jinja tag in this file is not closed. Close it, then run the statement.
```

## run-statement-not-read

*Run Statement* in a `.sql` file inside the project, before the project has been read: it
cannot be told from a model or a snapshot yet, so nothing is sent. Files outside the project
are not affected. When the project could not be read, the sentence of that failure is
given instead (`dbt S2 could not read the project, so there is no lineage yet. <why>`).

```
dbt S2 is still reading the project; try again when it is ready.
```

## run-statement-model

*Run Statement* runs a statement of a `.sql` file that is no model and no snapshot of the
project: scratch files, analyses, singular tests, files outside the project. For a model or a
snapshot (`{kind}` is `model` or `snapshot`), nothing is sent and it answers:

```
{file} is a {kind} of this project: use Preview Model to see its rows.
```

## run-statement-not-sql

```
{file} is not a SQL file: Run Statement runs statements of .sql files.
```

## scratch-model-not-built

*Run Statement* in a scratch file, when SingleStore says a table does not exist (1146) and the
table is the one a `ref` of the statement was filled in as: the engine's text, then which
model it is and that it is not built on the target of the run. A table the statement names
itself keeps the engine's text alone. The model is `stg_customers` here.

```
Table 'dbt_s2_fixture.stg_customers' doesn't exist (SingleStore 1146). It is the table of model stg_customers, which is not built on target default.
```

## scratch-source-not-found

The same for a `source`, here `shop.raw_regions`.

```
Table 'dbt_s2_fixture.raw_regions' doesn't exist (SingleStore 1146). It is the table of source shop.raw_regions, which was not found on target default.
```

## run-consent-prompt

Modal, before a scratch statement runs on a target (`{target}`) whose host, port and user were
not said yes to yet, for going live or for another target. Button: `Run on {target}`. The yes
is kept, and counts for going live there too.

```
Run on 127.0.0.1:3306 as dbt_s2_dev?

Target {target} of profile live_shop, database dbt_s2_fixture.

dbt S2 opens a read-only connection of its own for this target and sends it only the statements you run from a SQL file. It runs your SELECT as written, including any functions it calls. Everything it sends is kept in the statement log.

The password comes from your dbt profile. dbt S2 does not store or show it.
```

## run-not-said-yes

Shown in the Results panel when the question before a scratch statement on a target
(`run-consent-prompt`) is answered with Cancel or closed. Nothing runs, and until it is
answered the panel does not say that anything runs. The panel puts `dbt S2: ` before it.

```
Not run: you did not say yes to target {target}. Run the statement again to be asked.
```

## refused-statement

Shown in the Results panel in place of rows, with the reason from the guard.

```
Not sent: this is 2 statements. dbt S2 sends one SELECT at a time.
```

## run-selection-none

*Run Selection or File* with a selection that holds no statement (only comments, or only white
space), and nothing runs. Only a caret, with nothing selected, runs the whole file. A file without
any statement answers `run-statement-none`.

```
There is no SQL statement in the selection.
```

## run-selection-unreadable

*Run Selection or File* with a selection whose start or end is not in the text (past the end of its
line, inside a character), as when the file changed under it: nothing runs, not the file either.

```
The selection could not be read. Select again and press Shift+Enter.
```

## run-selection-open-tag

A Jinja tag that the selection opens and does not close.

```
Not run: a Jinja tag in the selection is not closed. Close it, then run the statements.
```

## run-too-many-statements

More than 100 statements in the file (`{file}`, `{count}`): nothing runs. For a selection the
subject is `The selection`.

```
{file} has {count} statements; one run takes at most 100. Select the part to run.
```

## run-cancelled

A statement after the one that was running when *Cancel* was chosen (`{n}`), or a statement
that was not yet sent: it does not run. The one that was running keeps what a single statement
shows when it is cancelled (`result-header-cancelled`).

```
Not run: the run was cancelled at statement {n}.
```

## run-connection-lost

The statements after the one (`{n}`) that the lost connection ended: the run stops there.

```
Not run: the connection was lost at statement {n}.
```

## run-size-limit

The statements after the one that brought the results the run holds to 64 MiB.

```
Not run: this run already holds 64 MiB of results.
```

## run-size-limit-statement

The problem of the statement whose rows were read up to what was left of the run's 64 MiB, and
stopped there. A statement that stops at its own limit says `preview-size-limit`.

```
This run holds 64 MiB of results: this statement's rows stop here.
```

## run-summary

Above the strip of a run of two statements or more, in the header. Parts are joined by ` · `: the
file, the statements, the target, how many statements succeeded (shown even when 0: a statement
that returned no rows succeeded), how many failed, how many were cancelled, how many were not sent
(the guard refused them), how many were not run (the run stopped before them), those four only
when above 0, and the time of the whole run.

```
checks.sql · 6 statements · default · 4 succeeded · 1 failed · 1 not sent · 2.4 s
```

## run-summary-running

While the run goes on, in the same place.

```
checks.sql · statement 3 of 6 · default
```

## run-strip

One entry per statement, in order, numbered from 1: its row count (`1 row`, `1,204 rows`), or
`failed`, `cancelled`, `not sent`, `not run`, `running`, `waiting`. The entries of the run
above; the word says what the colour says. `not sent` is a statement the guard refused; `not run`
is one the run never reached because it stopped (`run-strip-stopped`).

```
1 · 200 rows
2 · 0 rows
3 · failed
4 · not sent
5 · running
6 · waiting
```

## run-strip-stopped

The entries of a run that was cancelled at its second statement: the one that was running, then
the ones the run never reached.

```
1 · 3 rows
2 · cancelled
3 · not run
4 · not run
```

## run-strip-tooltip

The statement's line and its first line, cut at 80 characters; `…` when the cut is made or the
statement goes on after its first line.

```
line 12: select customer_id, count(*)…
```

## diagnostic-unknown-column

On the column reference in the template. Source `dbt S2 (warehouse)`, severity error. A preview
that SingleStore rejects shows the same text in the Results panel.

```
Unknown column 'o.statuss' in 'field list' (SingleStore 1054)
```

## diagnostic-missing-table

On the `source(...)` or `ref(...)` call.

```
Table 'dbt_s2_fixture.raw_regions' doesn't exist (SingleStore 1146)
```

## diagnostic-syntax

On the template line of the text after `near`. The engine's own line number counts lines of the
statement that was sent, so it is left out, and so is "check the manual that corresponds to your
MySQL server version".

```
Syntax error near 'form stg_orders o' (SingleStore 1064)
```

## diagnostic-upstream-on-the-fly

When the name SingleStore refuses is not in the checked model's SQL but in the SQL of an
upstream model computed on the fly: on the `ref(...)` through which that model is read (the
first line when there is none), the engine's text followed by this.

```
Unknown column 'nosuch_up' in 'field list' (SingleStore 1054). It is in stg_customers, which dbt S2 computed on the fly because it is not built.
```

## diagnostic-lineage-differs

On the model's first line. Severity warning.

```
Lineage differs from the warehouse: dbt S2 traced 5 columns, SingleStore returns 6. Not traced: note.
```

## shared-build-not-used

One log line, when the shared build under `dbtS2.live.fallbackTarget` cannot be read. Its
answer, a failure included, is kept until the project is read again in full, `dbt_project.yml`
or a `profiles.yml` is saved in the editor, or the setting changes, so the line is written
once per failure kept, and says when dbt S2 asks again. A `profiles.yml` outside the project
(`~/.dbt`) is not watched: dbt S2: Reindex Project reads it again. The child `dbt-s2
relations` gets 30 s; after that it is stopped and counts as failed. A request cancelled
before the look-up starts or while it runs does not start it or stops it, and logs and keeps
nothing. On the command line the line is printed without its last sentence:

```
The shared build is not used: dbt-s2 relations gave no answer within 30 s and was stopped. Missing upstream models are computed on the fly. dbt S2 asks again when dbt_project.yml or a profiles.yml is saved in the editor, when the project is read again in full (dbt S2: Reindex Project, which also reads a profiles.yml outside the project) or when dbtS2.live.fallbackTarget changes.
```

## upstream-cap

On the first `ref(...)` whose model is missing.

```
Cannot preview daily_revenue: 23 upstream models are not built, and dbt S2 computes at most 20 on the fly. Build them first:
dbt run --select stg_customers stg_orders stg_payments
```

The command lists every missing model in dependency order (three shown here).

## upstream-cte-name-taken

A model computed on the fly becomes the CTE `__s2__<model>`; when the statement already has a
CTE of that name, nothing is sent.

```
Cannot preview customer_orders: it has a CTE named __s2__stg_customers, the name dbt S2 gives stg_customers when it computes it on the fly; rename that CTE.
```

## upstream-cte-name-taken-upstream

The same, when the CTE is in an upstream model's SQL: the sentence names the model that
holds it.

```
Cannot preview customer_orders: upstream model up has a CTE named __s2__up, the name dbt S2 gives up when it computes it on the fly; rename that CTE.
```

## upstream-case

A missing table is the model whose table it spells exactly; without one, the only model whose
table matches it without case. With several such, nothing is sent.

```
Cannot preview customer_orders: dbt_s2_fixture.DUP may be the table of Dup or of dup, whose names differ only in case; write it as one of them spells it.
```

## upstream-cycle

The models computed on the fly stand in the order of the tables each one's compiled SQL reads.
When they read each other's tables, nothing is sent, and the sentence names the models on
that cycle, not the ones that only read it.

```
Cannot preview customer_orders: upstream models aa_mid and zz_base read each other's tables, so they cannot be computed on the fly.
```

## profile-prompt

Modal. Button: `Run and profile`.

```
Profile customer_orders?

This runs the whole query: about 400,000 rows are read and then discarded. It stops after 120 s.
```

## plan-header-unsaved

The header of an explain or a profile, when the editor holds changes that are not saved: the
request says so, the plan is of the saved file, and the header ends as a preview's does.

```
order_payments · default · plan · 0.1 s · last saved version
```

## plan-too-deep

In the Query Plan view, when SingleStore's plan nests more steps than dbt S2 reads.

```
SingleStore's plan could not be read: the plan is more than 1,000 steps deep, the most dbt S2 reads.
```

## plan-too-nested

The same view, when the plan holds a value that nests more brackets than dbt S2 reads, whatever
the value is: it is not counted in steps.

```
SingleStore's plan could not be read: the plan nests more than 2,008 levels of brackets, the most dbt S2 reads.
```

## profile-not-explained

A profile runs only the statement its question described: the answer of an explain carries a
token for the statement it explained, and the profile request carries it back.

```
Not run: a profile runs only a statement that was explained first. Explain it, then profile it.
```

## profile-changed

When the model (or the scratch statement: `{model}` is then `the statement`) resolves to
another statement than the one explained, or the connection is another one, nothing is sent.
The token covers the statement and the connection (target, address, user, database) it was
explained on. A model computed on the fly that changed is among what the model reads.

```
Not run: {model}, what it reads or the connection changed since it was explained. Explain it again, then profile it.
```

## plan-diagram

The diagram of a plan, in an editor tab titled `Query Plan · {model}`. Every card says what
the step does in plain words; the engine's own name for it sits under the words. Tests
compare the first block with the words the diagram uses (`Engine name: words`), the second
with the lines the cards of the recorded plan show, the third with the rest of the diagram's
sentences (`key: text`). A name the first block does not list reads as its CamelCase words
(`QuantumFold` is `Quantum fold`).

```
Gather: Gather rows from the leaves
GatherMerge: Gather sorted rows from the leaves
Repartition: Regroup rows across leaves
Broadcast: Copy rows to every leaf
ColumnStoreScan: Read a columnstore table
TableScan: Read a table
IndexRangeScan: Read a range of an index
IndexSeek: Look rows up in an index
HashJoin: Join rows with a hash table
NestedLoopJoin: Join rows one by one
MergeJoin: Join two sorted inputs
HashTableBuild: Build the hash table
HashTableProbe: Look rows up in the hash table
HashGroupBy: Group rows with a hash table
StreamingGroupBy: Group rows that arrive sorted
ShuffleGroupBy: Group rows (shuffle group by)
Aggregate: Aggregate rows
Distinct: Remove duplicate rows
Project: Choose and compute columns
Filter: Keep the rows that match
Sort: Sort rows
TopSort: Sort rows and keep the first
Top: Keep the first rows
Limit: Keep the first rows
Window: Compute window functions
UnionAll: Stack results
Union: Combine results without duplicates
```

A scan of a step's own result (`TableScan r2`) reads no table: `Read an intermediate result`.
Rows of a profile are counted by the engine; the estimate follows when it is known. A time
reads `{ms} ms`, then its share of every step's time, `less than 1%` below half a percent and
none for a step that took no time. A size reads in bytes below 1,000, then `KB`, `MB`, `GB`.

```
400,000 rows (estimated)
800,000 rows
estimated 400,000
8 ms · 40% of the time
0 ms
999.7 KB sent over the network
189 bytes sent over the network
Moves rows between leaves
inner join
```

```
title: Query Plan · {model}
none: Choose Explain above a model or a scratch SQL statement to see SingleStore's plan here.
explaining: Explaining…
profiling: Profiling…
moves: {n} steps move rows between leaves
moves-one: 1 step moves rows between leaves
profile: Profile…
profile-hint: Run the whole statement and show what each step did
raw: Open raw plan
details: Details of the step
close: Close details
open-model: Open {file}
all-values: Every value SingleStore gave for this step
legend-read: Reads tables
legend-join: Joins
legend-group: Groups
legend-shape: Shapes rows
legend-move: Moves rows between leaves
diagram: Query plan
help: The up, down, left and right keys move between steps: up to the step it feeds, down to a step that feeds it, left and right along a row. Enter shows the step's details.
```

## refusal reasons

What the guard says for each reason, after `Not sent: `. `<…>` is filled in.

| Reason | Text |
|---|---|
| `several_statements` | `this is <n> statements. dbt S2 sends one SELECT at a time.` |
| `empty` | `there is no statement to run.` |
| `not_a_query` | `this statement starts with <KEYWORD>. dbt S2 only sends SELECT.` |
| `data_change_inside_query` | `this query changes data (<KEYWORD> inside it). dbt S2 only sends SELECT.` |
| `writes_result` | `this SELECT writes its result somewhere (INTO). dbt S2 only sends a SELECT that returns rows.` |
| `locks_rows` | `this SELECT locks rows (<CLAUSE>). dbt S2 does not send it.` |
| `unsupported_clause` | `this SELECT uses <CLAUSE>, which dbt S2 does not send.` |
| `executable_comment` | `this SQL contains /*!, a comment that SingleStore and dbt S2 read differently.` |
| `read_differently` | `SingleStore and dbt S2 read this SQL differently at line <n>, column <n> (near <text>). dbt S2 does not send it.` |
| `unreadable` | `dbt S2 could not read this SQL (<parser message>).` |

## ping

`<driver>` and the three durations vary; tests replace them before comparing.

```
Connected to 127.0.0.1:3306 as dbt_s2_dev (target default of profile live_shop)
  database    dbt_s2_fixture
  server      SingleStore 10.10.0
  encryption  off
  sql_mode    STRICT_ALL_TABLES,NO_AUTO_CREATE_USER
  reading     comments and strings are read as expected
  driver      <driver>
  timing      driver 4 ms, connect 1 ms, first query 1 ms
```

The `encryption` line follows the profile's `ssl_mode`: `off` (absent or `disabled`),
`if the server offers it` (`preferred`), `on, certificate not checked` (`required`),
`on, certificate checked` (`verify_ca`, `verify_full`).

## ping-print-sql

```
-- dbt-s2 ping: what would be sent to 127.0.0.1:3306 as dbt_s2_dev. No connection was opened.
select current_user(), @@memsql_version, @@sql_mode, @@data_conversion_compatibility_level;
select 5 -- 7
 as dash_comment, 5 --	7
 as tab_comment, 5 # 7
 as hash_comment, 5 /*/ 7 */ as block_comment, 'a''b\'c' as single_quotes, "a""b\"c" as double_quotes, 1 as `a``b\`;
```
