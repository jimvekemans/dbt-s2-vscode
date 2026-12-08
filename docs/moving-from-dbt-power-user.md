# Moving from dbt Power User

dbt S2 takes over what dbt Power User did in this project: the `jinja-sql` language, completion,
hover, lineage, compiled SQL, running a query, format on save, and building a model from the
editor. The two keys you know still work: **Ctrl+Enter** shows rows, **Ctrl+'** shows the compiled
SQL. This page says where everything else went, and what is gone.

Every row below is in 0.9.0; its last column says which version brought it. Your terminal and your
tasks build as before; they are untouched.

## The edits (once per repository)

In `.vscode/settings.json`, or the `settings` block of `devcontainer.json`:

```jsonc
"[jinja-sql]": {
    "editor.defaultFormatter": "jimvekemans.dbt-s2",   // was "innoverio.vscode-dbt-power-user"
    "editor.formatOnSave": true
},
"files.associations": { "*.sql": "jinja-sql" }    // may stay; dbt S2 brings the language itself
```

The same file can also set two things for the whole team: `dbtS2.live.fallbackTarget` (the shared
build, for example `"run"`, read for upstream models that are not built on your target) and
`dbtS2.live.checkOnSave` (on by default).

Remove every setting that starts with `dbt.`: dbt S2 reads none of them (the table at the end names
the ones that have a successor). In `devcontainer.json`, take `innoverio.vscode-dbt-power-user`
out of the extensions list and install dbt S2 as the [README](../README.md#install) says.

Do not keep both: the two would answer the same keys, and lists and formatting may double. When
dbt S2 finds dbt Power User enabled, the tooltip of its status bar entry says so.

## What you did, and what you do now

| In dbt Power User | In dbt S2 | From |
|---|---|---|
| **Ctrl+Enter**, *Execute dbt SQL* | **Ctrl+Enter**, *Preview Model*: the first 200 rows in the **Results** panel. **Alt+Shift+Enter** previews the CTE under the cursor. Once per session you choose *Go Live* first. A model whose upstream models are not built is previewed all the same: dbt S2 reads them from the shared build in `dbtS2.live.fallbackTarget` or computes them on the fly. | 0.4.0, upstream 0.5.0 |
| Run the selected text | A selection is not run on its own. Preview the CTE under the cursor, or put the statement in a scratch SQL file and press Ctrl+Enter there: *Run Statement at Cursor* runs the statement the cursor is in, from its first word to its `;`. | 0.5.0 |
| **Ctrl+'**, *Compiled dbt Preview* | **Ctrl+'**, *Open Compiled SQL*: beside the model, follows what you type, needs no warehouse. *Switch Normal / Full-Refresh Version* shows the other variant. | 0.4.0 |
| *Compile dbt Model*, *Open dbt target folder compiled SQL* | Not needed: every model is compiled as you type. *Open Compiled SQL* shows the result. | 0.4.0 |
| Format on save (`sqlfmt`) | The same `sqlfmt`, on save and with **Shift+Alt+F**. If the result would change more than layout, nothing is written and a message says why. | 0.4.0 |
| The **Lineage** panel | The **Lineage** panel, with every column. **Column Trace** in the activity bar follows one column to its sources and its uses. *Show Column Impact* writes the list for a merge request. | 0.4.0 |
| **Query Results** panel, row limit, export | **Results** panel; the limit is in its header (50, 200, 1,000 or 5,000); *Save as CSV…*, copy as TSV or Markdown. *Open SQL* shows exactly what was sent. | 0.4.0 |
| Query history and bookmarks | *Show Statement Log*: everything dbt S2 sent, as SQL. No bookmarks. | 0.4.0 |
| Completion of models, sources and macros | The same, and also columns with their types, CTEs, functions with their parameters, and the keywords SingleStore accepts at that place. | 0.4.0 |
| Go to a model, source or macro | **F12**, as before. On a column, F12 goes to where it comes from and **Shift+F12** lists what uses it. | 0.4.0 |
| Hover on a model or macro | A card on every name: columns with types, keys, what a macro renders to here. | 0.4.0 |
| Parent and children trees in the side bar | The **Lineage** panel, and *Show Call Hierarchy* on a model. | 0.4.0 |
| *Validate SQL* | Errors appear while you type, on the line of your template. Live, SingleStore itself is asked after each save (`dbtS2.live.checkOnSave`) and by *Check Model Against Warehouse*: what it refuses lands on the line of your template, in its own words and with its number. | 0.4.0, check 0.5.0 |
| *Project Healthcheck* | The lints: key settings SingleStore refuses, chunked rebuilds that lose or repeat rows, YAML columns the SQL no longer returns. | 0.4.0 |
| *Re-parse project* | *Reindex Project*. Rarely needed: dbt S2 follows your saves. | 0.4.0 |
| Packages installed when the project opens | One question when packages are missing, or *Install Packages*. | 0.4.0 |
| *Build dbt Model*, *Run dbt Model*, *Test dbt Model* | *Build Model*, *Run Model*, *Test Model*: in the run menu of the editor title and above the model's first line. They run your own `dbt` in a terminal you can read. | 0.4.1 |
| *Build Upstream Models (+model)*, *Build Downstream Models (model+)*, *Build Upstream and Downstream Models (+model+)* | *Build with Upstream*, *Build with Downstream*, *Build with Both* | 0.4.1 |
| *Run Upstream Models*, *Run Downstream Models* | Use the build commands above; there is no run-only variant with neighbours. | 0.4.1 |
| *Build dbt Project* | *Build Project* | 0.4.1 |
| *Re-run Command*, run history | *Show Runs*: what ran, how it ended, run it again. | 0.4.1 |
| *Apply defer configuration* | The setting `dbtS2.dbt.buildArgs`, for example `["--defer", "--state", "<folder>"]`. | 0.4.1 |
| *Profile CTEs* | *Explain Model* shows SingleStore's plan in the **Query Plan** view, with the steps that move rows between leaves marked; *Profile Model* runs the query once, after asking, and shows the rows and milliseconds of each step. | 0.5.0 |
| *Generate Documentation YML* | The light bulb in a model: *Describe customer_keys in customer_keys.yml* where the model has no YAML entry, *Add 1 column to customers_current.yml* where its entry lacks columns (in the YAML file too). | 0.4.1 |

## What is gone

| In dbt Power User | Instead |
|---|---|
| The documentation editor panel, *View in dbt docs*, *Run Dbt Docs Generate* | Edit the YAML; the lint `yaml-column` says where it no longer matches the SQL. `dbt docs generate` in the terminal. |
| *Convert to dbt Model*, generating a base model from a source | Nothing. |
| *Clean dbt Project* | `dbt clean` in the terminal. |
| *Copy model name to clipboard* | Nothing. |
| Everything with Altimate in its name, notebooks, comments on docs, the BigQuery cost estimate | Nothing. They need an Altimate account or another warehouse. |

## What works differently

- **dbt S2 cannot change your warehouse.** Its own connection is read-only: it sends a single
  SELECT, its plan or its profile, or a read of the catalogue, and refuses anything else before
  it is sent. Building is your `dbt`, in a terminal, started by you.
- **It compiles with the dbt this project runs** (the v2 engine), not with a Python dbt beside it.
  The compiled SQL you see is the SQL a run sends.
- **It works without a connection.** Lineage, completion, errors and compiled SQL need no
  warehouse. *Go Live* adds rows, the engine's types and the engine's own verdict.
- **The list opens as you type** in `jinja-sql`, also inside quotes and where Copilot runs: dbt S2
  sets `editor.quickSuggestions` for the language. Your own setting for it still wins.
- **A preview shows 200 rows** by default, where dbt Power User showed 500.
- **`.sql` files outside a dbt project** stay plain SQL. Inside a project they are `jinja-sql`,
  whether or not `files.associations` says so (`dbtS2.language.auto`).

## Settings that have a successor

| dbt Power User | dbt S2 |
|---|---|
| `dbt.queryLimit` | `dbtS2.live.rowLimit` |
| `dbt.lineage.defaultExpansion` | `dbtS2.lineage.depth` |
| `dbt.sqlFmtPath`, `dbt.sqlFmtAdditionalParams` | `dbtS2.format.sqlfmtPath`, `dbtS2.format.sqlfmtArgs`; with neither set, the `sqlfmt` on your `PATH` and its own configuration |
| `dbt.buildModelCommandAdditionalParams`, `dbt.runModelCommandAdditionalParams`, `dbt.deferConfigPerProject` | `dbtS2.dbt.buildArgs` |
| `dbt.dbtPythonPathOverride`, `dbt.dbtIntegration` | None needed. To build, dbt S2 calls `dbt` from your `PATH`, or `dbtS2.dbt.path` |
| `dbt.queryTemplate` | None. The statement is fixed and *Open SQL* shows it |

Every other `dbt.*` setting has no meaning in dbt S2.

## What proves each row

The end-to-end run (`scripts/e2e.sh`) opens a real VS Code, drives dbt S2 in it and checks what it shows. Below, for each row of what the team used from dbt Power User, the steps that prove it, written *scenario* and the step's name as `extension/e2e/suite.cjs` has it, and what no step proves yet. Every step named passed in the run of 8 December.

- **The `jinja-sql` language itself: file association, colours, brackets, snippets.** `language`: "language 1: customer_orders opens as jinja-sql, dark and light" and "language 2: the macro import_chunked, dark and light" (Jinja SQL with no `files.associations`, in both default themes); "language 3: typing {{ closes the tag, ref + Tab writes the call" (brackets, and the `ref` snippet); "language 6: a plain .sql file outside the project's folders stays sql". *No step yet:* `"*.sql": "jinja-sql"` in a settings file, since the scenario runs without it; the snippets other than `ref`.
- **Completion of models, macros, sources, docs blocks; go to definition; hover.** `completion`: "completion from: the golden list in the golden order" (models and CTEs), "completion ref: the golden list in the golden order", "completion source: the golden list in the golden order", "completion jinja: the golden list in the golden order" (macros), "completion signature-macro (import_chunked): the signature and its active parameter". Definition: `mini`: "mini_vault: f12 to the column, made by a macro call" and "mini_vault: f12 on the macro call, to the macro"; `reading`: "reading links: ref( ) and source( ) open what they name". Hover: `mini`: "mini_vault: hover on the macro call"; `reading`: "reading hover: every card of hovers.md that names a place in lint_vault". *No step yet:* completion of docs blocks, and a link from a `doc()` call.
- **Format on save through `sqlfmt`.** `format`: "format 1: Format Document writes sqlfmt's layout", "format 2: format on save writes the same", "format 3: a result with another word is refused, by hand as a notification", "format 4: refused on save, in the status bar only, until the file formats". *No step yet:* the team's own `sqlfmt` (the scenario runs stand-ins that the script writes), and the key Shift+Alt+F (the step runs the command).
- **Lineage panel with column lineage.** `mini`: "Lineage panel follows the editor", "mini_vault: lineage column path of customer_name", "mini_vault: trace of rn" (Column Trace) and "mini_vault: impact of customer_name" (Show Column Impact).
- **Compiled SQL (Ctrl+').** `language`: "language 4: Ctrl+' opens the compiled SQL beside"; `mini`: "compiled SQL beside the model follows a save"; `typing`: "typing 4: the compiled SQL follows typing".
- **Execute query (Ctrl+Enter), result grid, row limit.** `live`: "4 order_payments: code lenses, Alt+Enter shows rows" (the grid and the default limit of 200), "5 the trace icon of a column header opens Column Trace on that column", "6 Enter on a cell opens the detail pane", "7 cursor in CTE paid, Alt+Shift+Enter previews paid", "14 scratch SQL: Ctrl+Enter runs the SELECT under the cursor"; `language`: "language 7: Ctrl+Enter offline: the Results panel offers Go Live". *No step yet:* Ctrl+Enter on a model while live (the step presses Alt+Enter), another row limit, *Save as CSV…* and the copies as TSV and Markdown.
- **Run, build and test a model; upstream, downstream, both; build project; run history.** `running`: "running 1: Build with Upstream on after_broken fails on broken_orders, with the problem and the lenses", "running 2: Test Model on stg_orders gives the two test problems", "running 3: Ctrl+C in the task's terminal stops dbt during slow_table" (Build Model), "running 4: Show Runs lists the three runs, newest first". *No step yet:* Run Model, Build with Downstream, Build with Both, Build Project, and *Run Again*.
- **Defer to production (`--defer --state`).** `running`: "running 1: Build with Upstream on after_broken fails on broken_orders, with the problem and the lenses" and "running 5: a target in the workspace's build arguments is asked about once" put arguments in `dbtS2.dbt.buildArgs`, so the setting reaches the command. *No step yet:* `--defer --state`, and reading a missing upstream model from `dbtS2.live.fallbackTarget`, the shared build.
- **Model tests, parent and children trees.** `running`: "running 2: Test Model on stg_orders gives the two test problems"; `reading`: "reading model graph: Show Call Hierarchy, read by and reads"; `mini`: "Lineage panel follows the editor".
- **Generate documentation YAML.** *No step yet.* The nearest is `rename`: "rename 2: the light bulb offers Expand `*`", which shows the light bulb at a model's `*`, not the YAML actions (*Describe … in … .yml*, *Add … column to … .yml*).
- **Validate SQL, profile CTEs, project health check.** Validate: `live`: "13 check on save: an unknown column lands on its line of the template". Explain: `live`: "15 Explain: the plan of customer_orders in Query Plan, flagged steps first" and "15b Explain with unsaved changes: the header says the plan is of the saved version". Health check: `lint`: "lint 1: the chunk-join warning on line 16 and the chunk lens" to "lint 6: reading sat_order in full clears the warning and changes the lens". *No step yet:* Profile Model (the question and *Run and profile*), and the command *Check Model Against Warehouse*.
- **Convert SQL to a model, generate a model from a source.** Not in the alpha, so nothing to prove.
- **Documentation editor panel, dbt docs links, Altimate AI, notebooks, comments, BigQuery cost.** Not in the alpha, so nothing to prove.
