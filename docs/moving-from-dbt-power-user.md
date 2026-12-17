# Moving from dbt Power User

dbt S2 takes over what dbt Power User did in this project: the `jinja-sql` language, completion,
hover, lineage, compiled SQL, running a query, format on save, and building a model from the
editor. The two keys you know still work: **Ctrl+Enter** shows rows, **Ctrl+'** shows the compiled
SQL. This page says where everything else went, and what is gone.

Every row below is in 0.9.1; its last column says which version brought it. Your terminal and your
tasks build as before; they are untouched. *dbt S2: Get Started* opens a tour of the same ground, which also opens by itself the first time dbt S2 starts.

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
| **Ctrl+Enter**, *Execute dbt SQL* | **Ctrl+Enter**, *Preview Model* (the table button of the editor title): the first 200 rows in the **Results** panel. **Alt+Shift+Enter** previews the CTE under the cursor. Once per session you choose *Go Live* first. A model whose upstream models are not built is previewed all the same: dbt S2 reads them from the shared build in `dbtS2.live.fallbackTarget` or computes them on the fly. | 0.4.0, upstream 0.5.0 |
| Run the selected text | A selection is not run on its own. Preview the CTE under the cursor, or put the statement in a scratch SQL file and press Ctrl+Enter there: *Run Statement at Cursor* runs the statement the cursor is in, from its first word to its `;`. | 0.5.0 |
| **Ctrl+'**, *Compiled dbt Preview* | **Ctrl+'**, *Open Compiled SQL* (a button of the editor title): beside the model, follows what you type, needs no warehouse. *Switch Normal / Full-Refresh Version* shows the other variant. | 0.4.0 |
| *Compile dbt Model*, *Open dbt target folder compiled SQL* | Not needed: every model is compiled as you type. *Open Compiled SQL* shows the result. | 0.4.0 |
| Format on save (`sqlfmt`) | The same `sqlfmt`, on save and with **Shift+Alt+F**. If the result would change more than layout, nothing is written and a message says why. | 0.4.0 |
| The **Lineage** panel | The **Lineage** panel, with every column. *Trace Column* in the Actions view of the activity bar follows one column to its sources and its uses. *Show Column Impact* writes the list for a merge request. | 0.4.0 |
| **Query Results** panel, row limit, export | **Results** panel; the limit is in its header (50, 200, 1,000 or 5,000); *Save as CSV…*, copy as TSV or Markdown. *Open SQL* shows exactly what was sent. | 0.4.0 |
| Query history and bookmarks | *Show Statement Log*: everything dbt S2 sent, as SQL. *Bookmark Query* (the **Bookmark** button of the Results panel) keeps the statement on screen under a name, and *Show Bookmarks* opens, copies, renames or deletes one. A bookmark is yours: it lives in the workspace state of VS Code, not in the repository. | 0.4.0, bookmarks 1.1.0 |
| Completion of models, sources and macros | The same, and also columns with their types, CTEs, functions with their parameters, and the keywords SingleStore accepts at that place. | 0.4.0 |
| Go to a model, source or macro | **F12**, as before. On a column, F12 goes to where it comes from and **Shift+F12** lists what uses it. | 0.4.0 |
| Hover on a model or macro | A card on every name: columns with types, keys, what a macro renders to here. | 0.4.0 |
| Parent and children trees in the side bar | The **Lineage** panel, and *Show Call Hierarchy* on a model. | 0.4.0 |
| *Validate SQL* | Errors appear while you type, on the line of your template. Live, SingleStore itself is asked after each save (`dbtS2.live.checkOnSave`) and by *Check Model Against Warehouse*: what it refuses lands on the line of your template, in its own words and with its number. | 0.4.0, check 0.5.0 |
| *Project Healthcheck* | The lints: key settings SingleStore refuses, chunked rebuilds that lose or repeat rows, YAML columns the SQL no longer returns. | 0.4.0 |
| *Re-parse project* | *Reindex Project*. Rarely needed: dbt S2 follows your saves. | 0.4.0 |
| Packages installed when the project opens | One question when packages are missing, or *Install Packages*. | 0.4.0 |
| *Build dbt Model*, *Run dbt Model*, *Test dbt Model* | *Build Model*, *Run Model*, *Test Model*: in the run menu of the editor title and above the model's first line; *Run Model* and *Test Model* are also buttons of the editor title, beside *Preview Model* and *Open Compiled SQL*, as in dbt Power User. They run your own `dbt` in a terminal you can read. | 0.4.1, buttons 1.2.0 |
| *Build Upstream Models (+model)*, *Build Downstream Models (model+)*, *Build Upstream and Downstream Models (+model+)* | *Build with Upstream*, *Build with Downstream*, *Build with Both* | 0.4.1 |
| *Run Upstream Models*, *Run Downstream Models* | Use the build commands above; there is no run-only variant with neighbours. | 0.4.1 |
| `--full-refresh` in the additional parameters of a run | *Build with Options…* in the run menu: tick Full refresh, and Upstream or Downstream if you want them; it shows the command line before it runs and remembers the boxes. *Show Runs* keeps the full refresh, and Run Again repeats it. | 1.2.0 |
| *Build dbt Project* | *Build Project* | 0.4.1 |
| *Re-run Command*, run history | *Show Runs*: what ran, how it ended, run it again. | 0.4.1 |
| *Apply defer configuration* | The setting `dbtS2.dbt.buildArgs`, for example `["--defer", "--state", "<folder>"]`. To run only what you changed, deferring to a state folder (`dbtS2.state.path`), choose the **Defer** mode in the **Modified** tab of the panel, which shows the command line before it runs. | 0.4.1, the Modified tab: 1.0.0 |
| *Profile CTEs* | *Explain Model* shows SingleStore's plan as a diagram, and as an outline under its row in the Actions view, with the steps that move rows between leaves marked; *Profile Model* runs the query once, after asking, and shows the rows and milliseconds of each step. | 0.5.0 |
| *Generate Documentation YML* | The light bulb in a model: *Describe customer_keys in customer_keys.yml* where the model has no YAML entry, *Add 1 column to customers_current.yml* where its entry lacks columns (in the YAML file too). | 0.4.1 |
| The documentation editor panel | The **Documentation** tab of the panel, or *Show Documentation*: the description of the model in the editor and one row per column, with its type, its tests and whether the YAML still matches the SQL. You type a description and save; dbt S2 writes it into the properties file and touches nothing else there. Nothing is generated for you. | 1.1.0 |
| *View in dbt docs*, *Run Dbt Docs Generate* | *Open dbt Docs* starts `dbt docs serve` on this machine (`dbtS2.docs.port`) and shows dbt's own site in an editor tab; *Generate dbt Docs* runs `dbt docs generate`. | 1.1.0 |
| *Convert to dbt Model* | *Convert to dbt Model*: the tables a query names by hand become `ref()` and `source()` calls where the project has them. In a model it is an edit you preview; scratch SQL is saved as a new model. A place is only written when the model still compiles to the same query, and the tables the project does not have are named, with *Add Missing Sources* one click away. | 1.1.0 |
| Declaring a source by hand | *Add Missing Sources* opens the **Sources** tab: the `source()` calls no YAML declares and the tables written by hand that no model writes, with who reads them, and beside them the YAML that declares the ones you tick, written when you press *Declare*. *Add Source…* does it for one table; so does the light bulb on a table dbt S2 does not know. | 1.1.0, the Sources tab 1.2.1 |
| *Clean dbt Project* | *Clean Project*: `dbt clean`, after a question that names the folders. | 1.1.0 |
| *Copy model name to clipboard* | *Copy Model Name*, in the editor's and the Explorer's context menu. | 1.1.0 |

## What is gone

| In dbt Power User | Instead |
|---|---|
| Generating a base model from a source | Nothing. |
| Descriptions, tests or queries written by AI | Nothing. dbt S2 calls no language model and has no feature that writes from a prompt. |
| Everything else with Altimate in its name, notebooks, comments on docs, the BigQuery cost estimate | Nothing. They need an Altimate account or another warehouse. |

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
