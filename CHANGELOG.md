# Changelog

## 0.9.5

*Go offline* ends dbt S2's sessions on the warehouse:

- **After *Go offline*, no session of dbt S2 is left on the warehouse.** Until now its connections stayed open there, idle, until the window was closed or reloaded, and each *Go live* opened new ones (the known problem named under 0.9.4). The same goes for the connection to a target a scratch file ran on, and for a session dbt S2 closes after ten idle minutes.
- **The SingleStore driver that comes with dbt S2 is built with one change: it keeps no idle connections.** The library the driver is built on handed a released connection back to a pool that kept it open, and never closed the pool. The change is `scripts/driver-patches/0001-keep-no-idle-connections.patch`, and its text is in the driver's `LICENSES.txt`. It costs one more connection handshake when a session opens and when a statement is cancelled. A driver you name in `dbtS2.live.driverPath`, or one found in `/usr/local/lib/dbt`, is used as it is and keeps the old behaviour.

Running a scratch statement on another target:

- **Nothing is said to run before you have answered `Run on <host>:<port> as <user>?`.** The Results panel keeps what it showed until you say yes. While dbt S2 finds out where the target connects, the status bar says `dbt S2: reading the project under target <target>`. After a no: `Not run: you did not say yes to target <target>. Run the statement again to be asked.`
- **A target the profile does not have is refused in one line**: `Not run: target <target> not found in profile <profile>`, instead of dbt's whole compile error. A `dbtS2.live.fallbackTarget` that does not exist is named the same way.
- A target whose look-up failed or timed out is looked up again at the next run; it used to fail until the project was read again in full.

## 0.9.4

SQL files of the project run, each on a target you choose:

- **A `.sql` file of the project outside its model, test, snapshot, analysis and macro folders is scratch SQL** (for example `queries/orders.sql`): it gets Alt+Enter and Ctrl+Enter, the *Run* lens and the run button in the editor title, instead of dbt's build and run buttons.
- **A scratch SQL file runs on the editor's target until you choose another one for it.** Click the target in the status bar, run *dbt S2: Choose Target for This SQL File*, or take *Run Statement on Target…* from the run button's menu, which asks for the target and then runs. The picker lists the targets of the project's profile, and *Other target…* takes any name; *Editor's target* goes back. The choice is kept per file.
- **The statement runs over a read-only connection of that target's own**, with `ref` filled in with the model's table under the chosen target, and the header of the result names the target. The editor, completion, previews, checks and dbt builds stay on the editor's target.
- **You are asked before a target is used**: `Run on <host>:<port> as <user>?`, the first time for a host, port and user, kept like the answer for going live. Running on a target needs live mode: while offline, nothing is sent to any target.
- Two limits: `source()` keeps the editor's names on another target, and *Explain* of a scratch statement still runs on the editor's target.
- A known problem, also in earlier versions: *Go offline* stops dbt S2 from sending anything, but its connections stay open on the warehouse, idle, until the window is closed or reloaded, and each *Go live* opens new ones.

The Lineage panel:

- **A column of the model's `primary_key` carries a key.** dbt `constraints:` of type `primary_key` are not read.
- **A name too long for its card slides sideways while the pointer is over it**, and back when the pointer leaves: a card's title, a column name, the model name in the toolbar.
- ***Transformations* in the toolbar hides the labels on the lines** (copied, renamed, aggregated, ...), and the graph is laid out again without them, so only the lineage is drawn.

The server:

- The dbt engine inside it is the rebased `feat/backfill-hardening-pr` of the fork (`13fc7614`), on 72 newer commits of dbt.

## 0.9.3

A column rename starts where you rename it and follows the column downstream:

- **Nothing upstream of the rename is edited.** The new name begins in the model, CTE or subquery whose column you name: F2 on an item of its select, `<model>.<column>` on the command line, or F2 on a read in `where`, `on` or an expression, which picks the nearest model or CTE that returns what is read (no longer the model where the name was first written, through `select *`). There the column is written `c as new`. When it reaches that select through `*`, the `*` is written out as its columns, this one as `c as new`, in a preview group of its own; a `*` whose columns are not known, or that a macro writes, is refused: `` The * at {file}:{line}:{column} has to be written out to rename {name}. {reason} ``
- **Downstream follows, all the way.** Every read of the column reads the new name; a select item that only copies it, and a `select *`, pass the new name on, so that model's column is renamed too, with its YAML entries, keys, constraints, `relationships` fields and the models that read it. An item with an `as` of its own keeps its name. A rename no longer writes `new as old`. *Gets the new name* lists every column that is renamed and how (`named here`, `the * is written out`, `reads it with select *`, `copies it`); *look at* lists only places in models the rename reaches.
- **An item without `as` whose name is its own text** (`upper(c)`, `c is null`, `cast(c as char)`, `c || 'x'`) keeps that name with an `as`; where no `as` can be added: `` The item at {file}:{line}:{column} returns a column named by its own text, which the rename changes, and no AS can be added there: write AS on it first. `` A `join … using (c)` where both sides are renamed becomes `using (new)`.
- Renaming back gives the files you started from, except that a `*` written out stays written out.

The query plan diagram draws every arrow alike: one width and one arrowhead, whatever the rows (they stand on the cards). Moving rows between leaves stays orange and dashed.

The language server:

- **A panic in one request no longer breaks the requests after it.** The engine's locks recover after a panic, where before every hover, completion and check failed until the server restarted. A thread that cannot be started is no longer a panic: lineage runs on the thread that asked, `sqlfmt` answers that it could not start, and the command line says so and exits with 1.
- Errors of the language server are typed; the texts are the same, except that "The project is not read yet, so the warehouse columns were kept for later." loses a run of spaces in its middle. A plan, scratch run or check whose answer cannot be sent is an error instead of an empty answer.

## 0.9.2

Procedure, function and pipeline files, second round:

- **Go to definition and find references** on a parameter, a variable and the variable of a loop (within their routine), and on a procedure or function that a file of the workspace creates: its definitions and every `CALL`, call, `INTO PROCEDURE` of a pipeline and `DROP`, in the files as typed. A call in a model goes to its definition too.
- **Rename** of a parameter, a variable or the variable of a loop within its routine, applied at once; and of a procedure or function across the workspace's procedure files and pipelines (its definition and every call), after the editor's preview. Each change is read again with its edits before it is offered. A name in a query that reads a table is renamed only when every table is known with its columns and none has a column of that name; a select item of an `ECHO` that is only the name gains `AS` and the old name; a word that names a table, a column being defined, an alias, a CTE or a routine by its place (`DROP TABLE tmp`, `FROM t tmp`, `ALTER TABLE t ADD COLUMN tmp`) is never taken for the name, in a rename, a reference or a card; a name that a select list gives to a column without `AS` (`SELECT 1 tmp`) stops the rename, with `` tmp at file:3:43 names a column that a query returns without AS: write AS before it first. `` It is refused, with a sentence that says why, when the statement has an error, the name is written in a text or in quotes, may be a column, is a name the routine has, or is called in a model, a macro or YAML.
- **Plain sentences for a broken procedure, function or pipeline file.** A statement of a body with no `;` is `` A `;` is missing after `1`. ``; a body or an `IF` or loop that the text ends inside is `` Expected `END` at the end: the `BEGIN` on line 2 is not closed. `` (with the opener as a related place); a text that never ends is `` This `'` starts a text that never ends. Write a closing `'` where it ends. ``; a statement that goes on where `DELIMITER //` says it ends is `` Expected `//` before `CREATE`: after `DELIMITER //` on line 1, a statement ends at `//`. ``. A last statement that never reaches the `//` of a `DELIMITER` line is a warning, where there was no problem. Other breaks, and the same breaks in a model or a scratch statement, keep the parser's words.

A word before a string is read as SingleStore reads it:

- **`date '2026-01-01'`, `timestamp '…'`, `n'…'` and `_utf8mb4'…'` are a column and its alias**, as on SingleStore (`Unknown column 'date'`), so lineage and hover follow the column, and the output column is named by the string. In a `where` or before `as` they are a syntax error, as they are on SingleStore. `_binary 'x'` stays a character set introducer. A formatter that writes `N'x'` as `n'x'` is no longer refused, as the case of a name does not count.

Fixes after the break-it of 8 December:

- **Running dbt on a model whose name dbt reads as a selection** (`stg_*`, `tag:x`, `@x`, `a[b]`, `x.sql`) selects the model by the spelling dbt reads as exactly that name (`stg_[*]`, `fqn:tag:x`, `fqn:@x`, `a[[]b]`, `fqn:x.sql`), and the command line shows it. A name with a space, a comma or a `+` is refused with a sentence that says why: dbt has no selector for it.
- **A scratch statement that reads a model or source that is not built** says which it is, after the engine's text: `` Table 'dbt_s2_fixture.stg_customers' doesn't exist (SingleStore 1146). It is the table of model stg_customers, which is not built on target default. ``
- **A procedure file with a byte order mark** reads as the file without it: no false `expected an SQL statement, found DELIMITER`.
- **sqlfmt's `RecursionError` and `Could not parse SQL at position …`** come after a plain reason of dbt S2's, then `sqlfmt said:` and its first line.
- **`--` starts a comment only before a space, a control character or the end**, as in SingleStore: `select 2 --1; select 78` is two statements for the outline, folds and colours, and a non-breaking or wide space after `--` is no comment.

Values from the environment, a second look:

- **A problem never quotes what Jinja wrote from the environment.** On broken SQL it says the value that the tag renders to, such as ``A comma is missing after the value that `env_var('…')` renders to.``; SQL you wrote keeps its words.
- **Printed settings that come from the environment are hidden**: a model or macro that prints `model.config…`, `config.get(…)`, `model.tags` or `graph` values says "as written" when some YAML of the project reads the environment.
- **The extension tells the server which variables it set** (from `.env` files and `dbtS2.env`, names only, never values). When a project names a variable by a computed name, the server looks for those, the ones the project names by a literal, and the variables of your shell whose name holds PASS, PWD, TOKEN, SECRET, KEY, CREDENTIAL, AUTH or CERT, instead of the whole environment.

Rename of a column that models read through `select *`, checked on a real project:

- **The YAML entry of a model that passes a column on with `select *` follows the rename** when its contract lists `constraints:` with `columns:` before its own `columns:`. The entry kept the old name and the column went undocumented. The `columns` of a constraint are renamed too, as those of an index are.
- **A column that `as` names inside a CTE is renamed in the last select that reads it by name** (`select * from final where k <> ''`, `order by k`, a join, a macro that writes the read), with the model's column. The rename was refused with ``After the rename, k at … would not be a column of anything the select reads.``
- **A subquery without a name** (`select * from (select …, row_number() over (…) as rn from x) where rn = 1`) keeps its names when a column it reads is renamed: the item gains `as <old name>`, and the select around it reads what it read. The rename was refused.
- **A `final` that a macro writes** (`with final as ({{ build_lagged_hash_diff_cte(…) }}) select * from final`): the column is renamed where the file names it with `as`, and the call whose arguments name it is listed under *change by hand*. It was refused with ``… would not return what it returned before``.
- **A column that a union reads from two models** is proven when only one of them is renamed.
- **The refusals that stay say why**: ``After the rename, {model} would return two columns named {name}, the second at {file}:{line}:{column}.`` and, for a `*` over a join with `using`, ``{model} returns {name} once through a * over the join using ({name}) at {file}:{line}:{column}: after the rename the join needs on, and {model} would return two columns.``

A visual query plan, and the command line keeps its exit codes:

- **Explain and Profile open a diagram** beside the code (Query Plan · <model>): one card per step of SingleStore's plan in plain words, with its table, estimated and actual rows, the time with its share, the bytes sent; the steps that move rows between leaves stand out; a card opens every value the engine gave. The outline tree stays.
- **Rename follows a column through `select *`**, a CTE alias read later, an unnamed subquery, a macro-written final CTE and a union, and renames the columns a contract's constraints list; the refusals that remain say which model, where and why.
- **`dbt-s2` exits with 0, 1, 2, 3 or 130** (done, not done, usage, cannot connect, interrupted); Ctrl-C ends a run with 130.

## 0.9.1

dbt S2 is on the Visual Studio Code Marketplace, and its package no longer carries the server:

- **Install it with `code --install-extension jimvekemans.dbt-s2`**, or from the Extensions view. The publisher is `jimvekemans`, so the extension id changes from `dbt-s2.dbt-s2`: uninstall the old one first. The package is for Linux on x86-64 and under 1 MB; it also works in dev containers, WSL and Remote-SSH, where the extension runs on the Linux side.
- **The server is downloaded when it first starts, and the SingleStore driver when you first go live.** The status bar says `dbt S2 · downloading server` while it happens, once after an install or an update. Each file is checked against the sha256 that the extension carries (of the download, and of the file it unpacks to) before it is put in place; a file that does not match is discarded, with `<file> arrived damaged: its checksum does not match`. The files are kept in the extension's own storage, and those of an older version are removed.
- **Two settings and a command.** `dbtS2.server.autoDownload` (default true) turns the downloads off, and then *dbt S2: Download Server and SingleStore Driver* fetches them on demand. `dbtS2.server.downloadBaseUrl` points the downloads at a mirror of the release files. Both are machine settings, so a cloned repository cannot set them.
- The bundled `.vsix`, with the server and the driver inside, is still built (`scripts/package.sh --mode bundled`) for a computer that cannot reach GitHub.
- The SQL parser is taken from its pinned git revision, so the server builds without a local checkout of it. The package holds `LICENSE.txt` and `THIRD-PARTY-NOTICES.txt`.

## 0.9.0

The SingleStore dialect, after the SQL is read:

- **Ten forms that SingleStore refuses are an error**, on the form itself, with a sentence that says what to write instead: `with rollup`, `ilike`, `qualify`, `->`, `->>`, `create or replace table`, `create or replace view`, `top`, `fetch` and a `left join` without `on`. For example, `` SingleStore does not accept `ilike`. Write `like`, with `lower()` around both sides if capital letters must not count. `` The same words in a form SingleStore accepts (`group by rollup (…)`, `like`, `column::key`, `limit`) are no problem; text that a macro or a tag writes is checked as the model renders, on the call that wrote it, with `` (in the SQL that `call` renders to) `` after the sentence.
- **Outline, hover and completion for a file that creates a procedure, a function or a pipeline.** The outline lists parameters, variables and the blocks and statements of the body, or a pipeline's source, options and target table; a broken body hides nothing else in the file. Hover has a card for a parameter, a variable and a loop variable, for a call of a procedure or function that another file of the project creates (its signature, and the file), and for a pipeline's target table. Completion in a body offers the names in scope, nearest first, and inside a query what a model's query gets there; in a pipeline it offers the words that fit and the columns of the target table.
- **A pipeline's `CONFIG` and `CREDENTIALS` are never shown**, not in the outline, a card or a list. A problem inside one says which clause it is and nothing of its text: `` `CONFIG` does not read as written. Its text is not shown here, because it may hold a secret. ``
- The SQL parser is checked against 1,031 statements and SingleStore's own verdicts on them (those that name a file, a user or the cluster are read from its documentation instead). What it still reads differently is listed as "not closed in the alpha" in `server/fixtures/dialect/differences.txt`, and summarised under *Known limits* in the README.

Documentation: the README has a tour of eight screenshots and more known limits, and *Moving from dbt Power User* names, for each row of what the team used, the end-to-end step that proves it, or says that none does yet.

## 0.5.0

Live mode, new:

- **Missing upstream models no longer stop a preview.** dbt S2 reads their tables under `dbtS2.live.fallbackTarget` (for example the team's nightly build `run`) and computes every other missing model on the fly, at most 20. The header says which: `2 tables from the shared build (run), 1 computed on the fly`. Past 20: `Cannot preview daily_revenue: 23 upstream models are not built, and dbt S2 computes at most 20 on the fly. Build them first:` and the `dbt run --select …` line. A missing source or seed still stops the preview. `dbt-s2 preview` takes `--fallback-target` and `--inline-limit`; `dbt-s2 relations` lists where each model lives under a target.
- **Check on save.** After each save of a model, and with *Check Model Against Warehouse*, SingleStore is asked whether it accepts the SQL. Its error lands on the line of the template, in its own words and with its number: `Unknown column 'o.statuss' in 'field list' (SingleStore 1054)`. A model it accepts shows SingleStore's types first in hover; `Lineage differs from the warehouse: …` warns when SingleStore returns other columns than dbt S2 traced. `dbtS2.live.checkOnSave` turns it off; `dbt-s2 check` does the same from a terminal.
- **Scratch SQL runs.** Alt+Enter or Ctrl+Enter in a scratch SQL file, or *Run* above a statement, runs the statement at the cursor with `ref` and `source` filled in; *Run Statement at Cursor* in the Command Palette.
- **Explain and Profile.** *Explain* (above a model and above each scratch statement) shows SingleStore's plan in the new **Query Plan** view, with the steps that move rows between leaves marked; *Open Raw Plan* shows SingleStore's own plan. *Profile Model* asks first (`Run and profile`), runs the query once and shows the rows and milliseconds of each step. `dbt-s2 explain` and `dbt-s2 profile --yes` do the same from a terminal.
- **A request asked before its save is read waits for it**, at most 5 seconds. Then: `Not sent: <file> changed since dbt S2 last read the project. Try again once it is read.` When the project does not compile now, the answer is immediate and says so.
- The plan header of a model with unsaved changes ends `last saved version`.
- Two settings, both of scope `resource`, so a repository's `.vscode/settings.json` can set them: `dbtS2.live.fallbackTarget` and `dbtS2.live.checkOnSave`.

Cards and problems:

- Values from the environment stay out more widely: a setting is decided field by field, and one that holds the value of an environment variable the project reads is not shown, whoever set it. Names (relation, schema, database, alias, `target.*`) are always shown.

## 0.4.2

Safety:

- **A repository's `.env` can no longer set `PATH` or a name that starts with `LD_`** for the programs dbt S2 starts: only your shell sets those. The output channel names each one that was left out, never its value.
- **A repository's `.vscode/settings.json` can no longer send every dbt run to a target of its choosing unasked.** When the workspace puts `--target` or `-t` in `dbtS2.dbt.buildArgs`, dbt S2 asks before the first dbt command in that folder, and again for another target. The question before *Build Project* names the target the build will use.
- **Values from the environment stay out of cards and problems.** What Jinja reads with `env_var()` is not shown, whether it reaches a card as a setting, a declared type, a description or the text a file passes on after its first read; names (relation, schema, database, alias, `target.*`) are shown as dbt resolves them.

Fixes:

- A file saved with a byte order mark no longer loses its first word to "not SQL here" and every hover with it, no longer blocks every rename, and a change in it lands where the editor shows it.
- The Lineage tab could be missing from the panel after the first preview.
- Running dbt: a results file of another run is not this run's; the list of runs keeps `dbt <verb> --select <selection>` and no settings; a run that selected nothing is no failure; a failed unit test is counted and placed like a failed test; Build Model on a macro, a singular test or an analysis is refused; `dbtS2.dbt.path` may be a bare program name, looked up on `PATH`.
- Rename never overwrites or half-writes a file of the project; only a rename cancels a rename; the places it leaves are shown, and a file rename that changes no `ref` says so.
- A new file in a folder of models stops being scratch once the project has read it. A character wider than one byte inside a Jinja tag no longer makes the server fail while it reads the tag.
- From a terminal, a chain of 10,000 operators, an empty model, a write error and a closed pipe no longer end a command badly.

## 0.4.1

Changing code:

- **Rename (F2)** of a column, a CTE, an alias, a model or a macro, changed only where it means that thing. Every model the rename touches is rendered and traced again with the edits first; what cannot be proven is refused with the reason and the place. A rename across files opens VS Code's preview, with the places that cannot be changed listed beside the edits (*change by hand*, *look at*); YAML follows by key. `dbt-s2 rename --dry-run` shows the proven edits from a terminal.
- **Renaming a model file** in the explorer updates every `ref` to it.
- **Light bulb:** *Expand `*` to N columns*, adding the table name to columns, and adding columns or an entry to the model's YAML; *Refactor* lists them all, the ones that cannot be done greyed out with their reason.

Running dbt:

- **Build Model, Build with Upstream, Build with Downstream, Build with Both, Run Model, Test Model and Build Project**, in the run menu of a model, in the Command Palette and as *Build* above the first line. dbt S2 composes the command line and runs your own `dbt` as a VS Code task in a terminal you can read and stop.
- **The outcome lands on the model:** a lens (`built in 12.4 s · 14:02`, `failed after 2.1 s · 14:02`, `skipped: stg_orders failed`), the engine's error on the line of the template it names, a failed test on its line in the YAML. *Show Runs* lists the last 20 runs with *Run Again*.
- Two settings: `dbtS2.dbt.path` and `dbtS2.dbt.buildArgs`.

Fixes from the review of 6 December:

- A card never shows the value of an environment variable, and text of the repository or the engine in a card is escaped.
- A wide character before the word being typed no longer stops completion; a source's name is found wherever its YAML entry writes it; expanding a `*` keeps what stands between `select` and the star.
