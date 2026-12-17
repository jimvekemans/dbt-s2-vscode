# dbt S2

Column-level lineage for dbt v2 projects on SingleStore, inside VS Code. It works offline; an opt-in, read-only live mode adds the warehouse's real columns, row previews, SingleStore's own verdict on a model's SQL and the plan of a query.

**Getting started.** The first time dbt S2 starts on a computer, VS Code opens a tour, *Get started with dbt S2*, in six steps, each a sentence, a picture and one button, from what a model compiles to up to where to read more. It opens once and not again after an update; *dbt S2: Get Started* in the Command Palette opens it at any time, and `dbtS2.gettingStarted.openOnFirstStart: false` in your user settings keeps it from opening by itself.

Put the cursor on a column in a model and:

- **F12** jumps one hop upstream: to the select item, macro call or source column it comes from.
- **Shift+F12** lists every downstream use, including the models that only filter or join on it.
- **Hover** says what the column is, how it is made (copied, renamed, computed, aggregated, window), the expression (macros already expanded), where it comes from and what it feeds.
- **Actions** (activity bar) lists what dbt S2 can do with the file in the editor, the project and the warehouse, one click each: no Command Palette needed.
- **Trace Column**, a row of it, walks the column under the cursor up to its sources and down to its uses, and follows the cursor while it is open.
- **Lineage** (panel) draws the active model with one hop on each side; pick a column to see only its path.
- **Show Column Impact** (editor context menu) writes a report of everything downstream, grouped by layer and split into "value flows into" and "used to filter or join", ready to paste into a merge request.
- **Open Compiled SQL** shows what the model compiles to, beside it, and follows your saves.

Diagnostics appear where dbt or the SQL parser fails: Jinja errors at the template location, SQL errors at the mapped location or on the macro call that produced them. They appear while you type, before you save (see [Writing models](#writing-models)).

While you write (see [Writing models](#writing-models)): completion of tables, columns, CTEs, functions and `ref`/`source`/macro names, signature help, a card under the mouse on everything, colours that tell a CTE from a column from a function, folding, Expand Selection by what the SQL means, Go to Symbol across the project, the model graph as a call hierarchy, and Format Document with your project's `sqlfmt`, checked so that it changes nothing but the layout.

**Lints** (see [Lints](#lints)) find what a build would only tell you later, or never: key settings SingleStore refuses, chunked rebuilds that lose or repeat rows, YAML columns the SQL no longer returns. A model that is rebuilt in chunks says above its first line what each chunk reads.

**House style** (see [House style](#house-style)): *Refactor File* writes a model in your project's own style, each change proven first. The style is set in `dbt_s2.yml` or in the settings, from a preset or from a file of the repository, and a rule of your own is a pattern of SQL and what to write in its place, with no code.

**What changed** (see [What changed](#what-changed)): the Modified tab of the panel lists the models, seeds, snapshots, sources and singular tests that changed since a checkpoint, upstream first, and runs them, all together or as a chain, with the exact `dbt` command lines shown before you run.

While live (see [Live mode](#live-mode)):

- **Sync Catalog from Warehouse** reads the real columns of your sources, so columns the YAML does not list are traced too, and reports where YAML and warehouse differ.
- **Alt+Enter** previews the model, **Alt+Shift+Enter** the CTE at the cursor: the first rows in the Results panel, with the engine's types, a Cancel that stops the query on the warehouse, and *Open SQL* for exactly what was sent. A model whose upstream models are not built is previewed all the same: dbt S2 reads them from a shared build or computes them on the fly.
- **Check on save** asks SingleStore whether it accepts the model's SQL. When it does not, its own error appears on the line of the template, for example `Unknown column 'o.statuss' in 'field list' (SingleStore 1054)`.
- **Alt+Enter** or **Ctrl+Enter** in a scratch SQL file runs the statement at the cursor, with `ref` and `source` filled in, on the editor's target or another target of your profile, chosen per file. **Shift+Enter** runs the selection, or the whole file when nothing is selected, one statement after another, and the Results panel reports each statement.
- **Explain** draws SingleStore's plan as a diagram of cards beside the code, the answer at the top and the tables it reads at the bottom, with the steps that move rows between leaves standing out, and lists it as an outline under the *Explain* row of the Actions view; **Profile** runs the query once, after asking, and adds the rows and the time of each step to the cards.

The extension starts a language server, `dbt-s2`, written in Rust. It embeds the dbt v2 engine, compiles the project without a warehouse, parses every model with a SingleStore SQL parser and traces each output column.

## A tour

Screenshots of the editor on the fixture projects that the end-to-end run opens.

**Getting started.** The getting-started tour opens the first time dbt S2 starts; *dbt S2: Get Started* opens it again. Its six steps are listed on the left, and the picture of the open step on the right.

![The getting-started tour opens the first time dbt S2 starts; dbt S2: Get Started opens it again.](docs/images/tour-getting-started.png)

Every step is a title that says what you get, one sentence, one button and one picture. Here the step *Run only what you changed* has its sentence, a picture of the Modified tab and a button that shows the tab.

![Every step has a sentence, a button and a picture; this one shows the Modified tab.](docs/images/tour-getting-started-step.png)

**Hover.** The card of `total_amount` says it is aggregated, gives its type, its expression and where it comes from (`raw.sat_order.amount`), and that nothing downstream reads it.

![Hover on total_amount in customer_orders.sql](docs/images/tour-hover.png)

**Completion.** After `from`, the list holds the model's own CTEs with their column counts, then the models of the project, and a model is written as `{{ ref('…') }}`.

![The completion list after from](docs/images/tour-completion.png)

**Lineage.** With `customer_name` picked in the Lineage panel, only the path of that column is drawn: here a column of the source table `raw.sat_customer_details`, copied unchanged into the model that reads it. A column of the model's `primary_key` carries a key, a name too long for its card slides sideways while the pointer is over it, and *Transformations* in the panel's toolbar hides the labels on the lines (copied, renamed, aggregated, ...) so that only the lineage is drawn. A click on a label opens the model where that transformation is written: the select item that computes the column, or the filter or join that uses it, selected in the editor.

![The Lineage panel with the path of customer_name](docs/images/tour-lineage.png)

**A lint problem.** A join between two inputs of a chunked rebuild that does not match the columns they are filtered on is underlined with what would go wrong (a rebuild misses rows that belong together) and the two places it refers to.

![The chunk-join warning on the join of customer_orders_lost.sql](docs/images/tour-lint.png)

**Rename.** F2 on `hub_customer_hkey` opens VS Code's preview with the 28 proven edits in 12 files, and lists the place to change by hand and the place to look at beside them.

![The refactor preview of renaming hub_customer_hkey](docs/images/tour-rename.png)

**House style.** The lens above `customer_orders.sql` says `House style · 18 changes`; a click opens the preview with the file before and after, and nothing is written until *Apply*.

![The refactor preview of Refactor File on customer_orders.sql](docs/images/tour-house-style.png)

**More rules.** The rule `is-null-operator` finds `= null`, which is never true, as information on the comparison, and the light bulb offers `is null`; the light bulb also has *Explain* and *Turn off*.

![The new is-null-operator rule finds `= null`, which is never true, and offers `is null`.](docs/images/tour-rules-is-null-operator.png)

**Rules of your own.** A rule that the project defines in `dbt_s2.yml` is shown where the built-in ones are: underlined, in Problems, and in the light bulb with its fix. Here `date-trunc-day` offers `date(...)`, and the find-only rule `no-current-user` is a problem without a fix.

![A rule you define in dbt_s2.yml shows up where the built-in ones do: underlined, in Problems, and in the light bulb with its fix.](docs/images/tour-rules-quick-fix.png)

*Explain Rule* says what a rule of your own finds and writes, how it is proven, and why, in the words of its `because`.

![Explain Rule says what a rule of your own finds, writes and why, in its author's words.](docs/images/tour-rules-explain.png)

*Refactor File* applies the project's rules and the built-in ones in one proven preview.

![Refactor File applies the project's own rules and the new built-in rules in one proven preview.](docs/images/tour-rules-refactor-preview.png)

The report lists what the rules of your own wrote under *By project-defined rules*, with the rest of what changed, what was left and why, and what is for you to decide.

![The report lists the rewrites of your own rules under By project-defined rules.](docs/images/tour-rules-refactor-report.png)

**Show Rules.** *Show Rules* lists the rules the project defines and, under *Style packs*, the presets and the files that `dbt_s2.yml` extends.

![Show Rules lists the style packs a project extends and the rules it defines.](docs/images/tour-rules-show-rules.png)

**A mistake in `dbt_s2.yml`.** A missing file in `extends:`, a mistyped preset and an unfinished pattern are underlined on their own lines, with a warning each in Problems; the rest of the file still applies.

![A bad extends entry or pattern is a warning on its own line; the rest of the file still applies.](docs/images/tour-rules-bad-extends.png)

**What changed.** The Modified tab lists what changed since a checkpoint, upstream first, with why (here a source's properties, SQL and a macro that a model calls). One row of controls says what the button will do: *Since* picks the checkpoint, *Mode* is *None*, *Defer* or *Clone*, *Run* is *Modified* (the listed nodes) or *Chain*, and the button is named for the verb and the count (*Build 5 modified*), with the verb chooser attached. The state folder's manifest is on the right, with a button that chooses another folder and one that opens the command.

![The Modified tab lists what changed since a checkpoint, upstream first; one row of controls says what the button will do.](docs/images/tour-modified.png)

The command is hidden until you ask for it with the button on the right of the toolbar, and it is remembered. It shows the exact `dbt` command lines of the chosen *Run*, *Mode* and verb, with a copy button; with *Clone* and *Chain* they are two numbered steps, the `dbt clone` of the direct parents of the chain, then the build.

![The command drawer with Mode Clone and Run Chain: the clone step, then the build.](docs/images/tour-modified-command.png)

Before the first checkpoint, on a branch with no base branch, the tab says how to start, with one button: *Create Checkpoint*.

![Without a checkpoint or a base branch the tab says how to start.](docs/images/tour-modified-no-checkpoint.png)

On a clean tree the tab compares with the merge-base of your base branch.

![On a clean tree the tab compares with the merge-base of your base branch.](docs/images/tour-modified-nothing-changed.png)

**Live preview.** Alt+Enter previews the model: its first rows with the engine's types in the Results panel, headed by what ran, and the same preview sits above each CTE.

![The Results panel after previewing order_payments](docs/images/tour-preview.png)

**Check on save.** A mistyped column gets SingleStore's own error on the line of the template, `Unknown column 'c.regionn' in 'field list' (SingleStore 1054)`, beside dbt S2's own problem, which names the nearest column, `region`.

![The two problems of a mistyped column in the Problems panel](docs/images/tour-check-on-save.png)

**Explain.** SingleStore's plan opens as a diagram in a tab beside the code, titled `Query Plan · customer_orders`: one card for each step, with what it does in plain words, the table it reads and the rows SingleStore expects. The two steps that move rows between leaves (here a copy of a table to every leaf, and a regrouping of rows) are dashed and carry a banner; a click on a card shows its details, with the sentence that says why and every value SingleStore gave for the step. The Query Plan view keeps the plan as an outline, which starts with how many steps move rows between leaves (here 2).

![The diagram of the plan of customer_orders, with the details of a regrouping step](docs/images/tour-explain.png)

## Install

The package is built for Linux on x86-64 (glibc 2.34 or newer: Debian 12, Ubuntu 22.04, RHEL/UBI 9 and 10). It also works in a dev container, in WSL and over Remote-SSH, from a desktop of any system: the extension runs on the Linux side. The Marketplace package names no platform, so that VS Code on Windows or macOS finds it, offers its updates and does not call it *no longer available*; in a window of its own on Windows, macOS, Linux on ARM or a Linux with musl (Alpine) or a glibc older than 2.34, dbt S2 downloads nothing, the status bar reads `dbt S2 · needs Linux x86-64`, and a message says where it runs instead. `dbtS2.server.path` naming a `dbt-s2` built for that machine still works.

Install it from the Visual Studio Code Marketplace: search for *dbt S2* in the Extensions view, or run

```sh
code --install-extension jimvekemans.dbt-s2
```

Before 0.9.1 the extension was installed from a `.vsix` as `dbt-s2.dbt-s2`; uninstall that one first (`code --uninstall-extension dbt-s2.dbt-s2`). Inside a devcontainer, install it in the container (the Extensions view offers *Install in Dev Container*).

**What is downloaded, when, and how it is checked.** The package is under 1 MB and holds neither the server nor the SingleStore driver. The server (`dbt-s2`) is downloaded the first time a project starts, once after an install or an update; the status bar says `dbt S2 · downloading server` meanwhile. The driver is downloaded the first time you go live, after you accept the prompt that names the connection. Both come from the releases of `github.com/jimvekemans/dbt-s2` over https, or from the mirror named in `dbtS2.server.downloadBaseUrl`. The package carries the sha256 of each file, of the download and of the file it unpacks to, and its length. A download is unpacked to a temporary file, checked, and only then put in place under the extension's own storage; a file that does not match is discarded, and the message names it: `dbt-s2-linux-x64.gz arrived damaged: its checksum does not match`. A mirror cannot hand the request on from https to plain `http`, at most five redirects are followed, and a download that runs on past twice the length of the file (and 64 KiB) is stopped and refused as too long. Files of an older version are removed. A server download that fails shows `dbt S2 · server not found`, with the reason in the tooltip and the log; *dbt S2: Download Server and SingleStore Driver* (also in the status bar menu) tries again, and fetches both at any time.

**For a computer that cannot reach GitHub,** build the package that carries the server and the driver (`scripts/package.sh --mode bundled`, see [Build, test and package](#build-test-and-package)) and install the `.vsix` from the command line or from the Extensions view (`...` menu, *Install from VSIX...*):

```sh
code --install-extension dbt-s2-linux-x64-1.2.3.vsix
```

It needs no download. Another way: `dbtS2.server.autoDownload: false` with `dbtS2.server.path` and `dbtS2.live.driverPath` naming copies you have.

Open a folder that holds a `dbt_project.yml`. The status bar shows `dbt S2 · reading`, then `dbt S2 · <n> models · <share> certain · offline`: the share of columns traced with certainty. Click it for target, reindex, coverage report, log and *Go live*.

If the project declares packages that are not in `dbt_packages`, one notification offers to install them (the same download as `dbt deps`). Apart from that and the downloads above, dbt S2 uses the network only in live mode.

## The getting-started tour

*Get started with dbt S2* is a VS Code walkthrough that opens by itself the first time dbt S2 starts on a computer, once and not again after an update. *dbt S2: Get Started* in the Command Palette opens it at any time, and `dbtS2.gettingStarted.openOnFirstStart: false` in your user settings keeps it from opening by itself (a workspace cannot set that). Each step is a title, one sentence, one button and one picture; the steps tick off as you use them.

| Step | The button |
|---|---|
| *See what a model compiles to* | *Show compiled SQL* |
| *Trace a column back to its source* | *Trace a column* |
| *Fix your SQL style, with proof* | *Refactor this model* |
| *Run only what you changed*: the Modified tab | *Show the Modified tab* |
| *Make the rules yours*: `dbt_s2.yml` | *Open dbt_s2.yml* |
| *Go further*: live mode, the command line | *Open the guide*, which is this page |

The first three buttons open a model beside the tour first (the one you last had open, else the project's most telling one; for the trace the cursor goes on its first column), so they work from the tour page. No button needs a warehouse: connecting a live SingleStore, the Results, the query plan and the `dbt-s2` command are in this page, which the last step links.

## Writing models

dbt S2 brings the `jinja-sql` language: the `.sql` files of a project's models, macros, tests, analyses and snapshots open as Jinja SQL (`dbtS2.language.auto`), with Jinja in its own colours, bracket and comment rules, and snippets for `ref`, `source`, `config`, `if`, `for`, `macro` and `set`. It replaces dbt Power User; *Moving from dbt Power User* (`docs/moving-from-dbt-power-user.md` in the repository) says where each of its commands went.

- **Errors as you type.** The text on screen is compiled by the embedded engine on each pause and checked: Jinja errors on the template line, SQL errors where the compiled SQL maps back to, unknown tables and columns with the nearest name, functions SingleStore refuses or calls with a number of arguments it never takes. A problem at the cursor waits until you move on. `dbtS2.diagnostics.asYouType: false` checks on save only.
- **Completion.** After `from` and `join` the models (inserted as `{{ ref('…') }}`), sources and CTEs; after a dot the columns of that input; in a select list the columns of every input, ranked by how this project uses them; functions with their arguments, keywords the statement can take next, and inside `ref('`, `source('`, `var('`, `config(` the names that fit. The list opens by itself where a name must come next, and Ctrl+Space always asks. **Signature help** marks the argument you are in, for SingleStore's functions and for macros. In a model's YAML file, under `columns:`, the list holds the columns the SQL returns that the YAML does not list yet.
- **Hover** on a column (how it is made, its type, where it comes from and what it feeds), a `*` (what it stands for), a CTE, an alias, a model or source (how it is built, its keys, who reads it), a function (what it returns here, with a link to SingleStore's page), a type, SingleStore's own signs such as `:>` and `::$`, a macro (what this call renders to), `var()`, `env_var()` (set or not, never its value), and the settings of a `config()` call or a model's YAML; in a YAML file also on a model's or a source table's name and on its columns. Every model, source and column named in a card is a link.
- **Values from the environment stay out of cards and problems.** What Jinja reads with `env_var()` is never shown: a card gives the text as written (`{{ env_var('…') }}`) or says that the value is not shown, and no problem quotes it. That holds for settings, declared types and descriptions set from the environment too, and for what a file passes on after its first read. Names are shown as dbt resolves them (database, schema, table, `target.*`), and so is what a model is built as. The compiled SQL that you open yourself shows what dbt compiles, values included.
- **Reading aids.** Colours for CTEs, columns, functions, models and macros; folding of CTEs, `config()` calls and Jinja blocks; Expand Selection (Shift+Alt+Right) by what the SQL means: the name, the qualified name, the condition, the join, the clause, the CTE, the statement; every place of the name under the cursor; `ref( )` and `source( )` open what they name; after a `*` how many columns it stands for (`dbtS2.inlayHints.starColumns`); the outline and breadcrumbs by CTE and column.
- **Go to Symbol in Workspace** (Ctrl+T) finds models, sources, seeds, snapshots and macros by any part of their name, and a column as `model.column`.
- **Show Call Hierarchy** on a model (or on its name in `ref( )`) lists the models that read it and the ones it reads.
- **Format Document** and format on save run your project's `sqlfmt` (from `PATH`, or `dbtS2.format.sqlfmtPath` with `dbtS2.format.sqlfmtArgs`) and write its result only when it changes nothing but the layout: white space, line breaks, the case of SQL words, wrapped comments. A result that would change a name is refused with the reason, as a notification when you format by hand and in the status bar when you save; a save never waits longer than 3 seconds for it.
- **Scratch SQL.** An untitled SQL editor, a `.sql` file of the project that is no model, or any other `.sql` file (beside a project, among several projects, or outside the workspace folders) gets completion, hover and errors against the project's tables, with `ref` and `source` filled in. The tables are those of one project: the one whose folder the file shares the longest path with, and the first in the window when two are equally near. The status bar's tooltip names it: `Scratch SQL: names come from the project shop.` While live it also runs (see [Live mode](#live-mode)).

## Changing code safely

**Rename (F2)** a column, a CTE, an alias, a model or a macro, and dbt S2 changes it where it means that thing and nowhere else: in a data vault `hub_customer_hkey` stands in every table, and only the hub's column and what follows it are renamed when you rename the hub's. A rename of a column starts where you rename it: the new name begins in the model, CTE or subquery whose column you name, nothing upstream of it is edited (a `select *` that returns the column is written out as its columns, this one as `c as new`), and the rename follows the column downstream, all the way: every read of it, every column that only copies it or passes it on with `select *`, and the YAML, keys and models that read them; an item with an `as` of its own keeps its name. Before anything is offered, every model the rename touches is rendered and traced again with the edits; each must return the columns it returned before, read from where it read them before, with only the renamed ones under their new name. A rename across files opens VS Code's preview first, with the places it cannot change listed beside the edits (*change by hand*: a use inside a macro's output; *look at*: the old name as text, in a description); after it, one message says how many such places are left, and *Show* goes to each. YAML follows by key: column entries, key settings, test arguments, `relationships` fields. A model or macro rename is found by name, not proven, and says so. What cannot be proven is refused with the reason and the place.

**Refactor File** writes a model in the project's house style, each change proven first (see [House style](#house-style)).

Renaming a model file in the explorer updates every `ref` to it. The light bulb offers *Expand `*` to N columns*, adding the table name to columns, and adding columns or an entry to the model's YAML; *Refactor* lists them all, the ones that cannot be done greyed out with their reason.

## House style

A model that came over from another system has `nvl`, `cast( as )`, `<>` and aliases without `as`. Above its first line a lens says `House style · 18 changes`; **Refactor File** (*dbt S2: Refactor File*, from the lens, the editor's context menu of a model, the Command Palette, or the *Refactor* menu of the light bulb) shows VS Code's Refactor Preview with the file before and after, writes nothing before *Apply*, and one undo takes it back. A message then says what was done, `Refactored customer_orders.sql: 18 changes by 10 rules. It returns the same 6 columns from the same inputs. 1 thing is left for you to decide (Problems).`, and *Show Report* lists what changed per rule, what was left as it was and why, and what is left for you to decide.

**A change that cannot be proven to keep the model's meaning is not made; it is named, with the reason.** The rules are of three kinds, and *Explain <rule>* (the light bulb on a finding, or *dbt S2: Explain Rule*) says what each one does, why, and when it leaves a place.

- **Wording rules** write one of two spellings of the same thing in the other. Each step is proven on the tree: the compiled SQL before and after must be the same query once both spellings are written one way, and a step that differs in anything else is dropped and named. Before a pair was made a rule, SingleStore was asked (`server/crates/s2-live/tests/style_spellings.rs`): the two returned the same type and the same value for every pair of types of the matrix.
- **Structure rules** change the shape of the query. For `imports-first`, `subquery-to-cte`, `final-cte` and `qualify-columns` the first proof is on the tree: each step says what it introduced (an import, a CTE made of a subquery, the CTE `final` or a rename to it, a qualifier), and the compiled SQL after it, with that undone, must be the query it was, so a step that loses a `where`, a `distinct` or a `limit`, or changes a join, is dropped (`after the change the SQL is not the same query once the new CTEs are put back`). Then each step renders the model again with the change and traces it, against the file as it is: it must return the same columns, in the same order, each read from the same columns of the same inputs, in every render of the model (an incremental model has two). They run first, in this order: `imports-first`, `subquery-to-cte`, `final-cte`, `qualify-columns`, `case-over-if`, `case-over-decode`; then the fixes the project has decided; then [the rules the project defines](#writing-your-own-rules-without-code); then the wording rules; then `comment-remove`.
- **A step that rewrites an expression** (`case-over-if`, `case-over-decode`, a fix of a rule to decide) is proven on the tree first, as a wording rule is (`if` and `decode` written as their `case`, `length` as `char_length`, `a || b` as `concat(a, b)`, a cast as its `:>`, a comma join as `cross join`, `using` as its `on`), and then by its columns: the columns alone would not see swapped results, a lost `decode` pair or another join condition. Such a step can change the type of a column, so `case-over-if` and `case-over-decode` are made offline only when every result's type is known and of a type SingleStore was asked about, and `if` never for a decimal beside an integer (`case` gives the decimal another precision); otherwise the place is left with `its result types are not known offline; go live and SingleStore checks it`.
- **Rules to decide** only find: the other spelling may mean something else. They are information in *Problems*, and the light bulb offers the one-edit fix with a title that says what changes in meaning. Refactor File makes such a fix only for a rule the project has decided (`length-bytes: fix` under `rules:` in `dbt_s2.yml`; a rule with one fix: `cast-function`, `length-bytes`, `pipes-concat`, `join-using`, `comma-join`): its places are hints then, and the report lists them apart, `By the project's decision (these change what the model returns in the cases named)`, each with its case (`length-bytes  2  counts characters, not bytes`).

**Types on SingleStore.** When dbt S2 is live, Refactor File asks SingleStore for the names and types of the model's columns before and after, with the check dbt S2 already sends (a guarded `select`, inputs that are not built read on the fly), and waits 10 seconds at most. A column whose type changed drops the step of `case-over-if`, `case-over-decode` or a decided rule that did it, with the column and both types (`SingleStore gives the column a the type longtext where it gave bigint`), and the refactor runs again without it. The report says `SingleStore gives every column the same type as before.`, `Types were not checked: dbt S2 is offline.`, or why the check could not run (`Types were not checked: an input is not built on this target.`); a check that cannot run never blocks the refactor, it only leaves the steps that waited for it. Offline nothing is asked.

The rows say what each rule does by default; the options further down turn the direction of `not-equal`, `alias-as`, `join-type`, `outer-join`, `cast-operator`, `coalesce`, `redundant-else-null`, `order-direction` and `count-star` around, and choose what `union-distinct` offers.

| Rule | Rewrites | Leaves |
|---|---|---|
| `not-equal` | `<>` to `!=` | |
| `alias-as` | an alias of a column or a table without `as` to one with | |
| `join-type` | `join` to `inner join` | `left join`, `cross join`, … |
| `cast-operator` | `cast(x as t)` and `convert(x, t)` to `x :> t` for `date`, `datetime` and `time`, from conversion level 7.0 (a `time`: 8.0) and for a value whose type is known and is no decimal with a fraction, float, double or bit (`select @@data_conversion_compatibility_level` shows the level; dbt S2 reads it when it is live), and `cast(x as char(n))` to `x :> varchar(n)` (up to 8192) when the type of `x` is known offline and is no float or double; parentheses around `x` unless it is a name, a literal, a call or in parentheses already | `convert(x using …)`; a type that Jinja writes; every other cast, which is `cast-function`'s |
| `coalesce` | `nvl(a, b)` and `ifnull(a, b)` to `coalesce(a, b)` | |
| `function-names` | `lcase`, `ucase` to `lower`, `upper`; `character_length` to `char_length`; `now()`, `curdate()`, `curtime()` to `current_timestamp()`, `current_date()`, `current_time()` (an argument is kept: `now(6)`); a bare `current_timestamp`, `current_date`, `current_time` gets `()` | |
| `type-names` | in a cast: `dec` to `decimal`, `real` to `double`; after `:>` also `numeric` and `fixed` | `numeric` and `fixed` inside `cast` and `convert`: SingleStore refuses them there |
| `outer-join` | `left`, `right` and `full` joins to the spelling of `style.outer_join`: `left join` (the default) or `left outer join`, in both directions | a join that Jinja or a macro writes |
| `redundant-else-null` | `else null` at the end of a `case` is left out (`style.else_null: explicit` writes it instead) | |
| `order-direction` | `asc` in an `order by` is left out (`style.order_direction: explicit` writes it); `desc` is never touched | |
| `count-star` | `count(1)` to `count(*)`, or the other way with `style.count_star: one` | `count(x)` of a column, which skips nulls, and `count(distinct …)` |
| `keyword-case` | SQL keywords in the case of `style.sql_case.keywords` (`lower` or `upper`) | text in a string or a comment; what Jinja or a macro writes |
| `comment-remove` | a comment, in SQL or in Jinja (`{# … #}`), that starts with a text of `remove_comments_starting_with`, with its line when nothing else is on it | everything when the project names no text |
| `imports-first` (structure) | every `ref` and `source` is read in an import at the top, and the body reads the import's name: one CTE per input, `<name> as (select * from {{ ref('<name>') }})`, in the order of first use (`imports.style: cte`, the default); or one call of the project's macro, `{{ import_inputs([…]) }}`, with an entry for each input (`macro`). An alias in the body stays an alias: `from stg_customers as c`. What a call of the macro already imports is read from the rendered model. In the macro style, an import CTE written by hand (its whole body `select * from {{ ref(…) }}`) becomes an entry of the call, and its reads keep its name as their alias: `from stg_orders as o`; the import CTEs of the macro may carry `with (materialize = off)` after `select`, and dbt S2 still takes them for `select * from` their relation | a `ref` inside a Jinja block or in the SQL of a macro call; a `ref` with a package or a version; two inputs that would get one name; a name that another CTE or table has; `{{ this }}` (the model itself, never an import); with the macro style, a call that is not a list written out, that has something before it, that neither a `,` nor a `select` follows, that trims white space with `-` or that the model has twice: the call is left alone, and so are that model's `ref`s; an import CTE written by hand whose call name is taken, that holds a comment, whose `select` has an option other than `with (materialize = off)`, or that Jinja writes in part |
| `subquery-to-cte` (structure) | a subquery in `from` or `join` that reads nothing from outside itself becomes a CTE named as its alias, written after the imports and before the CTE or the select that reads it; the lines of the subquery move by the same amount | a subquery that reads from outside itself (also `lateral`), that has no alias or an alias with columns, whose name is taken, that is written by a macro call or stands inside a Jinja block |
| `final-cte` (structure) | the last select (a whole `union` too) becomes the CTE `final` (`final_cte` in the project file names it) and the model ends in `select * from final`; a model that ends in `select * from <another CTE>` gets that CTE renamed, with every read of it. A last select that holds a Jinja block is wrapped with the block inside, when both ends of the wrapped text are the file's own text outside a block | `order by` without `limit` on the last select (the order would no longer be promised); a name that is taken; SQL that one macro call writes; a last select that starts inside a Jinja block |
| `qualify-columns` (structure) | in a select that reads more than one input, every column carries the name or the alias of its input | a column whose input is not known for certain (`status` could come from `orders` or `payments`); a name beside an input whose columns are not all known (a source without declared columns), or read in a subquery where it may belong to the query around it; a name in `group by` or `having` that is also an alias of the select; a column inside a Jinja block or written by a macro call; names in `order by` are not qualified |
| `case-over-if` (structure) | `if(c, a, b)` to `case when c then a else b end` | a decimal beside an integer; results whose types are not known offline, unless dbt S2 is live |
| `case-over-decode` (structure) | `decode(x, s1, r1, …[, d])` to `case x when s1 then r1 … [else d] end` | a search value that is no literal other than NULL (`decode` matches NULL with NULL, `case` does not); results whose types are not known offline, unless dbt S2 is live |
| `cast-function` (decide) | finds a `cast` or `convert` for which no type after `:>` is known to return the same, and says what differs for it: `char(n)` of a float, a double or a value of unknown type (`:> varchar(n)` writes a float or a double as another text); `decimal` (`cast` keeps the largest value that fits, `:>` does the same below conversion level 8.0 and stops with an error from 8.0 on); `signed` (wraps a value that does not fit); `unsigned` (wraps a negative number, and cuts a float or a double of 2^63 or more off); `date`, `datetime` and `time` below their conversion level or of a value that is a decimal with a fraction, a float, a double, a bit or of a type not known offline; `binary(n)` (padded with zero bytes); `char` and `binary` without a length (a longtext and a longblob); the types SingleStore refuses in a cast (`double`, `int`, `varchar(n)`, …: the model does not run as it is) | fix: *Write `:> t'`*, its title naming what changes; none for `binary` and for `char` or `binary` without a length |
| `length-bytes` (decide) | finds `length(x)`: it counts bytes, `char_length(x)` counts characters | fix: *Use char_length (counts characters)* |
| `pipes-concat` (decide) | finds `a \|\| b`: it joins text only when the session's `sql_mode` holds `PIPES_AS_CONCAT`, otherwise it is OR | fix: *Write concat(a, b)* |
| `join-using` (decide) | finds `using (…)` | fix: *Write `on`*, when the model still returns the same columns |
| `comma-join` (decide) | finds tables separated by a comma | fix: *Write cross join*, offered where the rows stay the same: no `right join`, `full join`, `natural join` or join with `using` follows a comma of the `from` (there the finding says why and has no fix) |
| `is-null-operator` (decide) | finds `x = null` and `x != null`, which are never true, and says so | fix: *Write `is null`* or *`is not null`*; none for `null = x` |
| `union-distinct` (decide) | finds `union` with neither `all` nor `distinct` | fixes: *union all (keeps duplicate rows)*, *union distinct (says what it does)*; with `style.union_distinct` set, only the one the project chose |
| `avoid-function` (decide) | finds a function of the project's `avoid_functions`, with the project's own reason and replacement | none |

A place that is written by a macro, or inside a Jinja block (`{% if %}`), is left with the reason, and so are places the file does not write. Text the refactor writes follows the file: the case of its SQL words (lower when it has none), its indent unit (four spaces when it has none), leading or trailing commas between CTEs, and a blank line between CTEs; a model whose every line ends in `\r\n` gets `\r\n` from the rules (a file that mixes both is written as before). A block of text that is moved or wrapped moves as it is, every line by the same amount; laying it out is the formatter's work. A model that reads an ephemeral model is left as it is by the structure rules: dbt puts that model's SQL into it.

**The findings.** A model that is open gets a hint where a wording or structure rule would change something, and information where the author decides. The light bulb on a finding offers *Fix: …*, *Fix all <rule> in this file* (for a rule that rewrites, and for a rule to decide only once the project decided it with `fix`: otherwise each place is yours to decide, and a request for all of them is refused with that sentence), *Explain <rule>*, *Turn off <rule> for this project (dbt_s2.yml)* and *Turn off <rule> in this workspace's settings*; a fix that cannot be made here (inside a Jinja block, for instance) is greyed out in the *Refactor* menu with its reason. Every fix is proven as the file refactor is. The setting `dbtS2.style.enabled` (default true) turns the findings and the lens off; *Refactor File* works either way. A rule is switched off for the project in `dbt_s2.yml`, for you in `dbtS2.rules` (see [The rules of a project](#the-rules-of-a-project)), and for one model with `meta: {dbt_s2: {allow: [coalesce]}}`.

**The project file** `dbt_s2.yml`, next to `dbt_project.yml`, holds what the project's own style asks for: the state of its rules under `rules:` and the values of the house style under `style:`. Everything in it is optional, and a change takes effect on save, without a restart.

```yaml
# The checks and the house style of this project for dbt S2.
rules:
  union-distinct: off              # a rule this project does not want
  length-bytes: fix                # a rule to decide: Refactor File writes char_length
style:
  final_cte: final                 # the name of the last CTE
  imports:
    style: macro                   # cte (the default) or macro
    macro: import_inputs           # the macro to call; its one argument is a list
    call: |                        # a call that is not there yet; one line is {entries}
      {{
          import_inputs(
              [
                  {entries}
              ]
          )
      }}
    entries:                       # how one input is written in that list
      ref: '{"input": "{model}"}'
      source: '{"input": "{table}", "source": "{source}"}'
  remove_comments_starting_with:
    - "Migrated from:"
  avoid_functions:
    - name: str_to_date
      use: to_date
      because: its result is a binary type
```

An unknown key, an unknown rule, a state that is none of `on`, `off` and `fix`, `fix` for a rule without one fix to decide, a rule named twice, `style.off` and `style.decided` (they are written under `rules:` now) or a value of the wrong kind is a problem on its own line of the file, with what is allowed and the nearest name, and the rest of the file applies. There are no regular expressions in it, and no path but the relative ones of `extends:` (see [Style packs and `extends`](#style-packs-and-extends)): it comes from a repository, and what it says is shown as plain text.

`imports` in the macro style, as built: `entries` has two texts, `ref` (with `{model}`) and `source` (with `{table}` and `{source}`); they are what the example shows when the file names none. An alias stays in the body, so an entry never needs one (`ref_as` and `source_as` are unknown keys). `call` is the layout of a call that does not exist yet, a text with one line `{entries}` that names the macro; every entry goes on a line of its own at that line's indent and ends in a comma, and without `call` the call is `{{ import_inputs([` / `    {entries}` / `]) }}`. A new call goes after `config(...)` and the leading comments and before the SQL; when the model has CTEs its `with` goes away and a comma is written right after the call's `}}`, and when it has none the `select` follows the call after an empty line. A call that is there gets the new entries after its last entry, at the indent of the entries that are there and with the commas the list already uses; a one-line list stays one line. What a call already imports is read from the rendered model (the CTEs that come out of it and the relation each reads), so an entry with a key dbt S2 does not know needs no understanding. The import CTEs of your macro may carry `with (materialize = off)` after `select`, and dbt S2 still takes them for `select * from` their relation.

**More rules, and what they default to.** Six rules came with the options below. `outer-join`, `redundant-else-null` and `is-null-operator` are on, as the rest are; `order-direction`, `count-star` and `keyword-case` are off until `rules:` (or a pack, or `style.sql_case.keywords`) turns them on, so a project that sets nothing sees what it saw before.

**Options of the built-in rules.** Each default is what 0.10 did. The key goes under `style:` in `dbt_s2.yml`; the *Setting* column names the same value in the settings (its inner keys stay as written). A value from the settings is checked as the file's is.

| Key | Setting | Values (the default first) | What it steers |
|---|---|---|---|
| `not_equal` | `dbtS2.style.notEqual` | `"!="`, `"<>"` | `not-equal` |
| `alias_as` | `dbtS2.style.aliasAs` | `explicit`, `implicit`, `keep`; or `{columns: …, tables: …}` with those words | `alias-as`: `implicit` leaves out `as` only where the parser reads the alias the same way without it; `keep` leaves aliases as they are |
| `join_type` | `dbtS2.style.joinType` | `explicit` (`inner join`), `implicit` (`join`) | `join-type`, both ways |
| `outer_join` | `dbtS2.style.outerJoin` | `implicit` (`left join`), `explicit` (`left outer join`) | `outer-join` |
| `cast_style` | `dbtS2.style.castStyle` | `operator` (`x :> t`), `function` (`cast(x as t)`) | `cast-operator`: `function` writes the safe casts of the operator back as calls, and leaves the types it refuses |
| `coalesce` | `dbtS2.style.coalesce` | `coalesce`, `ifnull`, `nvl` | `coalesce`, for calls of two arguments only |
| `union_distinct` | `dbtS2.style.unionDistinct` | not set, `all`, `distinct` | `union-distinct`: once set, the rule offers that one fix, and `union-distinct: fix` makes it; not set, `fix` does nothing. `union` to `union all` keeps the duplicate rows that `union` removed, so it can return more rows: no proof covers that, the project that writes `fix` takes it |
| `order_direction` | `dbtS2.style.orderDirection` | `implicit` (no `asc`), `explicit` | `order-direction` |
| `count_star` | `dbtS2.style.countStar` | `star` (`count(*)`), `one` (`count(1)`) | `count-star` |
| `else_null` | `dbtS2.style.elseNull` | `implicit` (no `else null`), `explicit` | `redundant-else-null` |
| `qualify_columns` | `dbtS2.style.qualifyColumns` | `scope: multi_input` or `always`; `order_by: ignore` or `qualify` | `qualify-columns`: `always` for every select, not only one with several inputs; `qualify` for the names in `order by` too |
| `final_cte` | `dbtS2.style.finalCte` | `final`, or a name of letters, digits and `_` | the name of the last CTE |
| `final_cte_when` | `dbtS2.style.finalCteWhen` | `always`, `with_ctes` | `final-cte`: `with_ctes` leaves a model without a CTE alone |
| `imports.style` | `dbtS2.style.imports` | `cte`, `macro` | how `imports-first` writes the imports (see the project file above) |
| `imports.order` | `dbtS2.style.imports` | `first_use`, `alphabetical`, `sources_first` | the order of the imports at the top |
| `imports.cte_names` | `dbtS2.style.imports` | `ref: "{model}"`, `source: "{table}"` (`{source}` as well) | the names of the import CTEs, in the CTE style |
| `imports.materialize_off` | `dbtS2.style.imports` | `false`, `true` | `select with (materialize = off) * from …` in an import |
| `sql_case` | `dbtS2.style.sqlCase` | `keywords`, `functions`, `types`, each `follow-file`, `lower` or `upper` | the case of the words rules write; `keywords: lower` or `upper` also turns `keyword-case` on, unless `rules:` names it |
| `layout` | `dbtS2.style.layout` | `indent`: `follow-file`, `tab` or a number of spaces from 1 to 8; `commas`: `follow-file`, `trailing`, `leading` | the layout of what rules write |
| `remove_comments_starting_with` | `dbtS2.style.removeCommentsStartingWith` | a list of texts; none | `comment-remove` |
| `avoid_functions` | `dbtS2.style.avoidFunctions` | a list of `{name, use, because}`; none | `avoid-function` |

A setting that is not set names nothing, and the place below it decides.

### Style packs and `extends`

`extends` lists the packs a file starts from, the first first; what a later entry says wins over an earlier one, and what the file itself says wins over all of them.

```yaml
extends:
  - dbt-labs                       # a preset
  - ./config/team-style.yml        # a file of this repository
rules:
  join-type: off                   # this file's word is the last
```

| Preset | What it is | What it sets |
|---|---|---|
| `singlestore` | The House style as it is built in. | Every rule at its default and every value at its default (`union_distinct` is not set). |
| `dbt-labs` | The style guide of dbt Labs. | Rules on: `not-equal`, `alias-as`, `join-type`, `outer-join`, `coalesce`, `redundant-else-null`, `keyword-case`, `imports-first`, `final-cte`, `union-distinct`. Values: `alias_as: explicit`, `join_type: explicit`, `outer_join: implicit`, `final_cte: final`, `final_cte_when: always`, `sql_case` all `lower`, `layout.commas: trailing`, `imports` as CTEs in the order of first use, and `union_distinct: all`, so that `union` is found and `union all` is the fix offered. |
| `ansi-sql` | Spellings that every database reads. | Rules on: `not-equal`, `cast-operator`, `coalesce`, `join-type`, `outer-join`, `function-names`, `is-null-operator`. Values: `not_equal: "<>"`, `cast_style: function`, `join_type: explicit`, `outer_join: explicit`, `coalesce: coalesce`. |
| `minimal` | Only the rules that cannot change a result. | Every wording rule `off`; nothing else. |

*The boundary.* A file comes from a repository, so what it may reach is limited. In `dbt_s2.yml` and in an extended file an entry is a preset's name or a relative path that ends in `.yml` or `.yaml`: no absolute path, no `~`, no URL. The path is followed link by link, and the file it ends in must lie inside the repository: the nearest folder above the project that holds `.git`, or the project's own folder when there is none. A path that leaves it is a problem on its `extends` line, and so is a file that cannot be read, a cycle, a list of more than 32 entries, and a chain that is more than 8 files deep or reads more than 16 files; each file may be 256 KB and 64 levels deep, as `dbt_s2.yml` may, and none may use a YAML anchor or alias (`&name`, `*name`): a file that does is not read at all, with one problem on its line. `dbt_s2.yml` and `.vscode/settings.json` follow the same boundary: a link to a file outside the repository is not read. A bad entry does not stop the others. `dbtS2.style.extends` in your own user settings may also name an absolute path on your machine; the file it names may extend only files inside its own folder. A change to any file that `extends` reads, or the creation or removal of one, is in force on save, as a change to `dbt_s2.yml` is; the files outside the project are watched through the editor. Each place says what its own `extends` brought in, and *Show Rules* and `dbt-s2 rules` list the packs in force.

### Writing your own rules, without code

A rule of your own is a pattern of SQL, and what to write in its place. It is parsed by the same parser as your models, so there is nothing to learn but three placeholders; a rule is proven as every other rewrite is, and a rule that cannot be proven finds without changing anything. Three examples, all under `style:`:

```yaml
style:
  custom_rules:
    - id: date-trunc-day                    # lowercase words joined by `-`; `rules:` names it
      summary: "use `date(x)` instead of `date_trunc('day', x)`"
      match: "date_trunc('day', $x)"
      replace: "date($x)"
      because: "`date()` is shorter and index-friendly on SingleStore"

    - id: prefer-safe-divide
      summary: "use the `safe_divide` macro instead of `nullif(..., 0)`"
      match: "$num / nullif($den, 0)"
      replace: "{{ safe_divide($num, $den) }}"
      where:
        den: not_literal                    # `literal`, `non_null_literal`, `identifier` or `not_literal`
      because: "divide by zero is handled in one place"

    - id: no-current-user                   # no `replace`: it only finds
      summary: "avoid `current_user()` in models"
      match: "current_user()"
      because: "a model must not depend on the session user"

  function_renames:                         # a function called by another name
    - from: substr
      to: substring                         # `arity: 3` would limit it to calls of three arguments
  type_renames:                             # a type written as another, in `cast(x as t)` and after `:>`
    - from: int4
      to: int
```

- **The pattern.** `match` is one SQL expression, not a clause or a statement. `$x` stands for any one expression; the same name twice means the same expression twice (`$x / $x`). `$_` stands for any expression that the rule does not need again. `$...rest` stands for the rest of the arguments of a call, zero, one or many, and is the last argument of that call, once (`coalesce($first, $...rest)`). A variable's name is letters, digits and `_` and does not start with a digit. A `$` in a string, a comment or a quoted name is no placeholder. Names, case and parentheses that only group do not matter: `DATE_TRUNC('day', (a + b))` matches the first example.
- **The replacement.** `replace` is SQL over the pattern's variables, or exactly one macro call between `{{` and `}}`; `{% %}` blocks are refused. A capture is written as the text it was, comments and Jinja included, in parentheses where an operator of the replacement could bind to it. Words follow the file's case. In a macro call a capture becomes a quoted string of its text: `{{ safe_divide($num, $den) }}` writes `{{ safe_divide('o.amount', 'o.qty') }}`, so the macro builds SQL from text, as an import macro does; a capture can never end the string.
- **The guard.** `where:` limits what a variable may capture: `literal` (a number, a string, a null), `non_null_literal`, `identifier` (a column or a name with its table) or `not_literal`.
- **A rule that rewrites, and one that finds.** The `id` is lowercase words joined by `-`, at most 64 characters, and not the id of a built-in rule or check. With `replace` a rule is `mode: fix` and *Refactor File* applies it, and the file's report lists it under `By project-defined rules`. `mode: decide`, or no `replace`, only finds: information in the Problems, with the rewrite as a light bulb fix when there is one (`mode: fix` without `replace` is a problem on its line). `rules: {date-trunc-day: off}` turns a rule off, `fix` makes a rule to decide apply; `meta: {dbt_s2: {allow: [date-trunc-day]}}` leaves one model out.
- **Renames.** `function_renames` and `type_renames` are shorthand for rules: `function-rename-substr-to-substring` (with `arity: 3`, `function-rename-substr-to-substring-3`) and `type-rename-int4-to-int` with `type-rename-int4-to-int-operator`; *Show Rules* lists them under those ids, and `rules:` and *Turn off* take them like any other. Without `arity` a call matches with any number of arguments, also a function that the parser reads as a node of its own (`substr`, `substring`, `trim`, `ceil`, `floor`). A function name is letters, digits and `_`, and `arity` is at most 8. A name that the parser reads as syntax with words of its own (`cast`, `extract`, `position`, `convert`, `overlay`, `interval`, …) is refused with a sentence that says so: a pattern for `cast(x as t)` is a rule under `custom_rules`, and `type_renames` covers a type.
- **What is refused, and why.** A pattern or a replacement that is not SQL, that is a bare `$x` (it would match everything), that uses a variable it does not bind (`$_` in `replace` included), that puts a variable inside a name, that guards a variable the pattern does not have, that has more than one `$...rest` or one that is not the last argument, that is deeper than 64 levels, longer than 2000 bytes or has more than 16 variables, that holds Jinja (in `match`) or a block tag (in `replace`), or whose replacement matches its own pattern again (it would rewrite without end) is a problem on its line; the other rules still apply. Two rules that undo each other cannot loop: the second is left, with the reason. A rule works on what the file itself writes: a place inside `{% if %}`, or written by a macro call, is left with its reason, and what a rule's own macro writes is not found again.
- **How a rule is proven.** A rewrite in SQL is proven on the tree: with everything the rule matches written as its replacement, the SQL before and after must be one query, so a replacement that uses another capture, or a stray edit, is dropped; then the model must return the same columns, in the same order, from the same inputs, and when dbt S2 is live SingleStore must give every column the type it gave before. A rewrite that is a macro call is rendered again by dbt, and proven by the columns and their inputs, and by the types when live; it has no proof on the tree, so a macro that returns other values from the same columns is not caught, and *Explain Rule* says so. A step that fails is dropped with the reason, as for the built-in rules; a few places that fail among many cost a few proofs, not one for each.
- **Where they live.** The same keys exist as settings: `dbtS2.style.customRules`, `dbtS2.style.functionRenames` and `dbtS2.style.typeRenames`. Each list is taken whole from the most specific place that names it; inside one file and the packs it extends, `custom_rules` merge by `id`, and a rule of the file wins over a rule of a pack with the same id. `dbtS2.rules` can switch any rule of the project on or off by its id without defining it again.

## The rules of a project

Every check and every style rule has one state: `on` (the rule as it is built), `off` (it finds nothing, and *Refactor File* does not apply it) or, for a rule to decide that has one fix, `fix` (*Refactor File* makes the fix and reports it under the project's decision). The state, and each value of the house style, comes from the most specific place that names it, and every state and value knows the place it came from:

| # | Place | Read by |
|---|---|---|
| 1 | built in | the editor, the command line |
| 2 | your user settings in VS Code | the editor |
| 3 | `dbt_s2.yml` next to `dbt_project.yml` (`dbt_s2.yaml`, `dbt-s2.yml` and `dbt-s2.yaml` are read as well; the first that is there) | the editor, the command line |
| 4 | the workspace's settings: `.vscode/settings.json` of the open folder, or the `.code-workspace` file | the editor; the command line reads `.vscode/settings.json` |
| 5 | the settings of a folder in a workspace of several folders | the editor |
| 6 | `dbt-s2 lint --skip` and `--only` | the command line |

The more specific place wins, as in VS Code: your own settings hold for all your projects, so the team's file wins over them and one developer's habit cannot change what *Refactor File* writes in a team's project; the workspace's settings are about this checkout, so they win over the file. Each place's own `extends` is read just before its own keys, so a pack is less specific than the place that names it. Nothing is merged inside a value: `imports` and each list are taken whole from one place (the rules that `custom_rules` define merge by `id` inside one place and its packs only).

| Setting | The file's key | Shape |
|---|---|---|
| `dbtS2.rules` | `rules` | an object: a rule's id to `"on"`, `"off"` or `"fix"` (the file also reads `true` and `false`) |
| `dbtS2.style.finalCte` | `style.final_cte` | a name of letters, digits and `_` |
| `dbtS2.style.imports` | `style.imports` | an object with `style`, `macro`, `call`, `entries.ref`, `entries.source` |
| `dbtS2.style.removeCommentsStartingWith` | `style.remove_comments_starting_with` | a list of texts |
| `dbtS2.style.avoidFunctions` | `style.avoid_functions` | a list of `{name, use, because}` |
| `dbtS2.style.notEqual`, `aliasAs`, `joinType`, `outerJoin`, `castStyle`, `coalesce`, `unionDistinct`, `orderDirection`, `countStar`, `elseNull`, `qualifyColumns`, `finalCteWhen`, `sqlCase`, `layout` | `style.not_equal`, `alias_as`, `join_type`, `outer_join`, `cast_style`, `coalesce`, `union_distinct`, `order_direction`, `count_star`, `else_null`, `qualify_columns`, `final_cte_when`, `sql_case`, `layout` | the options of the table under [the project file](#house-style) |
| `dbtS2.style.functionRenames`, `typeRenames`, `customRules` | `style.function_renames`, `type_renames`, `custom_rules` | lists of objects, as [Writing your own rules](#writing-your-own-rules-without-code) has them |
| `dbtS2.style.extends` | `extends` | a list of preset names and paths; your user settings may also name an absolute path |
| `dbtS2.lint.disabledRules` | none | deprecated, still read: at each scope every rule in it is `off` unless `dbtS2.rules` of the same scope names it |

A value from the settings is checked exactly as the same value from the file. In the Settings editor, *Add Item* under `dbtS2.rules` offers every rule in a list and the states that rule may have (`fix` only for a rule to decide that has one fix); in `settings.json` the rules are completed with their summaries, and the states after each.

```yaml
# dbt_s2.yml: the team's rules
rules:
  join-type: off            # this team keeps `join` as it is
  select-star: on           # named here, so nobody's own settings turn it off in this project
```

```jsonc
// .vscode/settings.json: this checkout only
{
  "dbtS2.rules": { "alias-as": "off", "length-bytes": "fix" },
  "dbtS2.style.removeCommentsStartingWith": ["Migrated from:"]
}
```

**See it, change it.** *dbt S2: Show Rules* opens a document for the project of the active editor: every rule with its state, the place that named it and what a less specific place said, the values with their places, the rules the project defines, the style packs (and which of them `dbt_s2.yml` extends), and the problems of the file and the settings. *dbt S2: Create dbt_s2.yml* writes the file with every rule and value as it is in force now, so that what applied until then stands in the file; when one of its four names is there it opens that file and never overwrites. The light bulb on a finding offers *Turn off <rule> for this project (dbt_s2.yml)* (one line under `rules:`, every other line stays; refused while the open file has changes you have not saved) and *Turn off <rule> in this workspace's settings*. When you set a rule or a value in a place and a more specific place names it, a message says so once, with *Show Rules*. A change of a setting or of the file is in force within two seconds, without a restart.

**From a terminal.** `dbt-s2 lint` and `dbt-s2 style` take their rules from places 1, 3 and 4 (and `lint` from 6), so the command line differs from the editor of a person without user settings in nothing. The settings file is `<project>/.vscode/settings.json`, else the first one in a folder above the project, up to the folder that holds `.git`; `--settings <file>` names another and `--settings none` reads none. **Only the settings of the table are taken from it (`dbtS2.rules` and every `dbtS2.style.*`), never a path of your machine or a connection setting, and each is read as the editor reads it, `extends` and the rules you define included.** The file may hold comments and trailing commas, as VS Code allows; a file that cannot be read stops the command (exit 1) with its name and line. The first line of the output says which places were read, `Rules: built in, dbt_s2.yml, .vscode/settings.json` (`rules_from` in JSON). `dbt-s2 rules [--project <dir>] [--settings <file|none>] [--format json]` prints every rule with its state and place, the values (the expanded options too), the rules the project defines and the packs in force, and the problems. In JSON, `rules` and `values` carry `named_by` (the place that said the state or value) and `others` (what less specific places said), `extends` lists the packs in force (`scope`, `entry`, `kind`: `preset` or `file`), and `custom_rules` lists the rules the project defines with `state`, `named_by`, `defined_in` (the place of the `style:` value that defines the rule, which differs from `named_by` when the workspace's settings turn off a rule the project file writes), `mode`, `summary`, `match`, `replace`, `where` and `because`. `dbt-s2 style` prints what the project's own rules changed on a line of its own for each model and under `By project-defined rules` in the totals (`changed_by_project_rules` and `places_by_project_rules` in JSON).

`problems` has one shape in `rules`, `lint` and `style`: `place`, `file`, `line`, `column`, `message`. A problem of a file that `extends:` names has the place `extended_file` and that file by its number as `file` (`extended file 1, line 4`), with no `line`. A control character, or a character that reorders text, in what a command prints from a repository is shown as a space.

## Running dbt

*Build Model*, *Build with Upstream*, *Build with Downstream*, *Build with Both*, *Run Model*, *Test Model* and *Build Project* sit in the editor title's run menu of a model, in the Command Palette, and as *Build* above the model's first line. Each entry of the run menu has its icon, and the button shows the one you chose last. Beside it, the editor title of a model has four buttons of its own: *Preview Model* (the rows, `Ctrl+Enter`), *Run Model*, *Test Model* and *Open Compiled SQL* (`Ctrl+'`). *Build with Options…*, in the run menu, asks which models around it to build (upstream `+model`, downstream `model+`, or both) and whether to rebuild incremental models and seeds from scratch (`--full-refresh`); while you tick, its title names the build and its placeholder shows the exact command line, and the boxes you ticked are ticked again next time in that workspace. *Show Runs* keeps a full refresh, and *Run Again* repeats it. dbt S2 composes the command line (`dbt build --select +stg_orders --target … --profiles-dir … --vars …`, then `dbtS2.dbt.buildArgs`) and runs your own `dbt` (`PATH`, or `dbtS2.dbt.path`) as a VS Code task in a terminal you can read and stop. dbt S2's own connection builds nothing.

When dbt ends, dbt S2 reads its `run_results.json` and `manifest.json` and puts the outcome on each model it built: a lens such as `built in 12.4 s · 14:02`, `failed after 2.1 s · 14:02` or `skipped: stg_orders failed`, the engine's error as a problem on the line of the template it names, a failed test on its line in the model's YAML, and ` · changed since` once the file changes again (a save, or a change on disk that no save made, such as a checkout or another editor; the problems of that model go with it). The results are read from the `target-path` of `dbt_project.yml` (`target` when it names none; `--target-path` in `dbtS2.dbt.buildArgs` and `DBT_TARGET_PATH` win, and a path that Jinja writes is left to dbt). *Show Runs* lists the last 20 runs with *Run Again*. A second run while one runs is refused; only *Build Project* asks first.

**The commands of dbt that build nothing.** *Clean Project* runs `dbt clean`, after a question that names the folders `clean-targets` of `dbt_project.yml` lists (`Delete the folders target and dbt_packages of shop?`); when dbt S2 cannot read that list as plain folder names it says so, and dbt decides what goes. *Generate dbt Docs* runs `dbt docs generate`. *Open dbt Docs* starts `dbt docs serve --host 127.0.0.1 --port 8580 --no-open` in a terminal, once per project and window, waits until it answers (15 seconds at most) and shows dbt's own site in an editor tab; the port is `dbtS2.docs.port`, and in a dev container or a remote window the editor forwards it. When the target folder holds no docs yet it offers *Generate dbt Docs* first; when something already answers at the address that this window did not start, it says so and asks before it shows it. The server stays in its terminal until you end it there. The three take `--target`, `--profiles-dir` and `--vars` as every run does, but not `dbtS2.dbt.buildArgs`; they leave no results to read, so *Show Runs* does not list them, and a failure is said with the exit code.

**Clean Up Warehouse.** *Clean Up Warehouse* drops the tables and views you built in the warehouse and keeps those built in the last 7 days, the grace period of `dbtS2.cleanup.graceDays` (`0` keeps nothing for being recent). dbt S2 drops nothing itself: it runs your project's macro `cleanup_user_models` (`dbtS2.cleanup.macro` names another) with dbt, as `dbt run-operation cleanup_user_models --args '{keep_younger_than_days: 7}'` with the `--target`, `--profiles-dir` and `--vars` of every run. The rights to drop are your profile's, and dbt S2's own connection still needs no more than SELECT. It asks first, naming the macro, the target and the days (`Run cleanup_user_models of shop on target dev?`), because it cannot see before the run what the macro drops: the terminal shows each one. It passes the macro nothing but the grace period, so its other parameters keep their defaults. A macro that takes no `keep_younger_than_days` is not run, and the message says why.

When the project has no such macro, dbt S2 offers to write one in `macros/utils/cleanup_user_models.sql` (under the first folder of `macro-paths`), never over a file that is there; it opens the file for you to read and runs nothing until you ask again. That macro drops the tables and views that the account you run it as created and whose name starts with your target's schema and `_` (`jim_` for schema `jim`), in the target's database and in every database the project builds in, created more than `keep_younger_than_days` days ago, views first. A target whose schema is empty, `none` or `null`, or the same as its database, has no prefix, and then it drops nothing (dbt Fusion reads `schema: none` as empty, dbt-core as the word). A table that another account created is never touched, even when it starts with your prefix, and neither is a table of another person (`ann_orders`, `jimx_orders`) or one without the prefix; a SingleStore that does not say who created a table keeps it. dbt-singlestore puts the schema in front of a model's table only for a custom schema (`jim_staging_orders`); a model without one is built under its own name, as on a shared target, so this macro leaves it, unless your project writes the prefix before every table with its own `generate_alias_name`. `dbt run-operation cleanup_user_models --args '{keep_younger_than_days: 7, dry_run: true}'` lists what it would drop. The file is part of your project from then on: change what it selects when your project names its tables another way.

## Documentation

**The Documentation tab** of the panel (*dbt S2: Show Documentation*, or the editor's context menu) shows the model in the editor as its properties file and its SQL describe it: name, kind, materialization and tags; its description; one row per column with the type (the engine's when live), the description, its tests and a pill for its state; *Depends on* and *Used by*, which open the neighbour's file; and a count such as `12 of 40 columns described`. It needs no warehouse and follows the editor. In a properties file it shows the model whose entry holds the cursor.

| State | What it means |
|---|---|
| `described` | Listed in the properties file, with a description. |
| `listed` | Listed, without a description. |
| `not in YAML` | The model returns it and the properties file does not list it. Saving a description adds it. |
| `no longer returned` | The properties file lists it and the model no longer returns it. |

**Descriptions are edited in place.** Click one and type; **Tab** goes to the next. *Save 3 descriptions* and *Discard* appear when something changed, and **Ctrl+Enter** saves. A save writes only what changed into the properties file, line by line: a `description:` is replaced over its whole value (plain, quoted or a block), a missing one is added under the `- name:`, a text of several lines becomes a `|-` block, a column the file does not list is added, and a model without an entry gets one. Where the entry does not exist yet, the tab says first where it will go (`Will be written to models/marts/customer_keys.yml, a new file`). The file is saved for you unless it had changes of your own that were not saved: then the descriptions are in the editor, the file stays unsaved, and the tab says so. Comments, order and everything you did not edit stay as they are, and how the save went is said above the rows. A draft is kept per model while you look at another file.

What it does not edit, it says: a description written with Jinja (`{{ doc('orders') }}`) is shown as dbt renders it, with *Written with Jinja. Edit it in the properties file.*; an entry or its columns written in brackets, or with an anchor, cannot be saved from the tab, and the reason is shown above the rows. The tab documents models and snapshots; sources and seeds are edited in their YAML.

For wide models there is a filter and *Not described only*. Names, tags and descriptions are shown as plain text: Markdown and HTML in a description are not rendered here (dbt's own site renders them; see *Open dbt Docs* under [Running dbt](#running-dbt)).

## Sources and hand-written tables

**Add Missing Sources.** *dbt S2: Add Missing Sources* opens the **Sources** tab of the panel, beside Documentation and Modified. It lists what the project reads and no sources file declares, a group for each source: `source('a', 'b')` calls that no YAML declares, and tables a model names by hand (`raw.orders`) that no node of the project writes. A row ticks the table, names it, says who reads it (`stg_orders.sql:12 and 2 more`, a link) and, when dbt S2 knows the table from the warehouse, how many columns it will write. The head of a group holds the source's name, which you type for hand-written tables (dbt S2 suggests the one source of that database, else the database's name), and the file that declares it: the file its tables or the project point to, else the project's one sources file, else *New file…* with a path you can change. Beside the tables, *Will be written* shows the YAML of each file as it will be, the lines that are added marked, with two lines around them, and follows every tick, name and file. **Declare 12 tables** (or **Ctrl+Enter**) writes the files and saves them; nothing is written before. The sentence after it stays above the list, with *Use source() in 3 models* when tables written by hand were declared. Past 12 tables the tab has a filter and *Ticked only*. *dbt S2: Add Source…* opens the same tab with nothing ticked and the focus in *Add a table*, where you type `database.table`; the light bulb on a table dbt S2 does not know (`unknown-table`) offers *Add raw.orders as a source…*, which opens it with that table ticked. Every name of the project is shown as plain text.

It works while the project does not load, which is when it is needed most: an undeclared `source()` stops dbt from reading the project (`Source 'shop.payments' not found in project`), and the calls are found in the text of the files, not in the project. Declare them, the project reads again, and the status bar says so. Hand-written tables are found in the lineage of the project as it was last read, so a model added since then is listed once the project loads. After hand-written tables are declared, the tab offers *Use source() in 3 models*: dbt S2 waits until the project is read with the new sources (30 seconds at most) and shows the rewrite of those models as one preview. The list follows the project: once it is read again, what was declared is gone and what is new is listed.

The YAML is edited where it stands, line by line: a table goes under its source at its neighbours' indent, a new source at the end of `sources:` with the `database:` and `schema:` keys the file's other sources write, and a file's comments, order and line ends stay. What cannot be edited that way is refused with the reason, and left to you: sources or tables listed in brackets, an anchor or alias, a file outside the model folders, a file that is a link out of the project, a table that is declared already.

**A source table read by its name** is a finding of its own, `not-a-source`, beside `not-a-ref`: `` `raw.orders` is a source table of this project `` with the fix *Wrap in source()*.

**Convert to dbt Model.** *dbt S2: Convert to dbt Model* writes every table a query names by hand as `ref()` or `source()` where the project has it. In a model it is one edit in the Refactor Preview. In scratch SQL (an untitled editor, or a `.sql` outside the model folders) the answer is a whole model: one `select`, without its closing `;`, saved where you say, in the first model folder by default. A place is written only when it is proven: every render of the model must compile to the same query as before, compared as a tree with every name written in full. A place that does not hold is left as written and named with the reason (`Left as written: RAW.orders on line 12 (it would compile to other SQL)`), and text that Jinja produced is never touched. The tables the project does not have are named too, with *Add as Sources…*: the Sources tab opens with them ticked and says that the conversion waits for them (*Cancel* ends the wait), and once they are declared the conversion runs again.

## What changed

The **Modified** tab of the panel (*dbt S2: Refresh Modified* shows it) lists the models, snapshots, seeds, sources and singular tests that changed since a checkpoint, upstream first, with what changed (a label each: `SQL` for the template, `added`, `properties`, `seed data`, `macro cents`, `deleted`), the kind and the file, and a play button on each row that can be built (dim, and full strength when you hover the row or move to it with the keyboard; its tooltip says the command it runs), which runs that node alone. A row that will not be built (a source, a deleted file) is dimmed and says *not built*. One row of controls holds *Since*, *Mode*, *Run* and the primary button; the state folder is said once on its right (`artifacts/manifest.json · 12 min ago`, a warning when there is none or it is older than the checkpoint), with buttons that choose another folder and show the command. *New checkpoint*, *Refresh* and *Delete checkpoint* are the icons of the view's title bar, and delete is on only with a checkpoint chosen. A model row also carries a dot and the word of the lens of its last run, with its time of day, and *—* when there is none (the first 200 rows only; an outline dot means the file was saved since); a row under *Also in the chain* has no lens. A node that lies between two modified ones is listed under *Also in the chain*.

**The checkpoint.** *Create Checkpoint* snapshots the working tree, untracked files included (ignored files are not), as a commit under `refs/dbt-s2/checkpoints/<time>`, labelled with its time to the second (`Checkpoint 2026-12-12 14:02:07`); two made at once keep their own names. Your branch, the real index, the stash and your files are not touched, and *Delete Checkpoint* removes only that ref after asking. A checkpoint writes its objects into `.git/objects`; they stay until the ref is deleted and `git gc` runs. A file that cannot be read, and a nested repository without a commit, are left out of the snapshot, and the checkpoint is made without them. *Merge-base with origin/main* compares with the base branch instead (`dbtS2.modified.baseRef` names it; empty tries `origin/HEAD`, `origin/main`, `origin/master`, `main`, `master`). Without a checkpoint or a base branch the tab says how to start and offers *Create Checkpoint*; where no base branch is found it names the ones it tried and says that `dbtS2.modified.baseRef` names one.

**What is listed.** Git runs in the editor and the server maps the changed files and lines to nodes: a model, snapshot, seed or singular test file to its node, a properties file to the entries with a changed line (a changed sources file to the tables whose lines changed), a macro to the macros that call it and the nodes whose template calls any of them, `dbt_project.yml`, `packages.yml`, `dependencies.yml` and `selectors.yml` to a note. Looking at what changed writes nothing into the repository, `.git/objects` included. A path with a space keeps its row, and `diff.relative` in your git configuration makes no difference. A model whose name holds a space cannot be run by dbt, so it is listed with a notice and left out of the selection. When git fails, the tab shows git's message instead of waiting (*Not in a git repository* is said only for that). The macro scan is lexical: a call is a name followed by `(` inside `{{ }}` or `{% %}`; a macro defined as `default__x` or `<adapter>__x` counts as a change of `x`, which is what `adapter.dispatch('x')` calls, and a macro called by a name that is built at run time is not found.

**Running them.** The primary button runs what *Run* says: *Modified* is the buildable rows, and the button is named for the verb and the count (*Build 5 modified*); *Chain* is `state:modified+,+state:modified` (*Build chain*), the listed nodes and everything between them, and the label says how many it adds (*Chain +2*). The arrow beside the button chooses the verb: `build`, `run`, `test`, `seed`, `snapshot` or `compile`. The two can differ: the list is a git diff since the checkpoint, Chain compares with the `manifest.json` in the state folder (`dbtS2.state.path`, `artifacts` by default; the button beside the state, or *Change State Folder*, picks another), and the state turns to a warning when that manifest is older than the checkpoint. **Mode** is *None*, *Defer* (`--defer --state`) or *Clone* (a `dbt clone` of the direct parents of the nodes, then the run, and the run only when the clone exited 0); each segment says in its tooltip what it does. The clone step selects `1+` each node and excludes the nodes themselves, so it clones only what the build reads, one level up: `dbt clone --select 1+a --exclude a --state P` for one node, `dbt clone --select 1+a 1+b 1+c --exclude a b c --state P` for all of `a b c`. For *Chain* dbt has no selector for the direct parents of what lies between modified nodes, so the clone names the members of the chain, the modified nodes and the ones under *Also in the chain*, each with `1+`: `dbt clone --select 1+a 1+k 1+b --exclude state:modified+,+state:modified --state P`, and the build is still `dbt build --select state:modified+,+state:modified --state P`. A chain of more than 500 members is refused for Clone (None and Defer leave the chain to dbt). *Run*, *Mode*, the verb and whether the command is open are kept for the workspace. The exact command lines of the chosen *Run*, *Mode* and verb are in the drawer that the button at the right end of the toolbar opens, numbered when there are two, with a copy button that copies them without the numbers; only the chosen one is asked of the server. A click runs the mode and verb on screen: the buttons are off while the tab is loading. *Run All Modified* in the Command Palette waits for the list. Defer, Clone and Chain need the state folder's `manifest.json`; without one the state turns to a warning, one line under the toolbar says so with a link that chooses the folder, and the button stays off. A `--state` or `--defer` in `dbtS2.dbt.buildArgs` wins over the tab's. A plan that would name more than 500 nodes is refused with a sentence that offers the chain. *Show Runs* lists these runs with their selection and offers *Show Problems* only: the state mode and folder are not kept, so they cannot be run again.

## The editor's answers from a terminal

```sh
dbt-s2 rename --project . hub_customer.hub_customer_hkey customer_hkey --dry-run   # the proven edits, nothing written
dbt-s2 diagnose --project . models/marts/dim_customer.sql   # the problems of a file, as typed (--stdin for unsaved text)
dbt-s2 hover --project . models/marts/dim_customer.sql --at 12:9
dbt-s2 complete --project . models/marts/dim_customer.sql --at 12:9  # the list the editor would show
dbt-s2 functions [<name>]                                     # SingleStore's functions, as measured
dbt-s2 format --project . models/marts/*.sql --check        # exit 1 when a file would change
dbt-s2 style --project .                                    # what Refactor File would change in each model, what it leaves and why, what is to decide (--format json, --check)
dbt-s2 style --project . --out ../refactored                # and the text it would leave, for each model that changes, under ../refactored (each file whole or not at all; a model that cannot be written is listed, the others are written, exit 1)
dbt-s2 rules --project .                                    # every rule with its state and the place that named it, the values and the problems (--format json, --settings <file|none>)
dbt-s2 sweep --project . --positions 300                    # every request of the editor at 300 places: answers and times counted, a panic located by source line and kind of place, no name printed (--format json)
```

`dbt-s2 style` connects to nothing. How the warehouse converts values comes from the columns kept by `dbt-s2 sync` or the editor (`--warehouse-columns kept`, the default; `ignore` uses none), and without that a cast to a date or a time is left to you, as in an editor that was never live.

`dbt-s2 rules` lists every rule, its state and the place that named it, the values, the rules the project defines and the packs in force (the middle of the output is left out here):

```text
Rules: built in, dbt_s2.yml

Each rule takes its state from the most specific place that names it:
built in, then dbt_s2.yml.

Style rules that Refactor File writes
  not-equal            on   built in                  `<>` is written `!=`
  outer-join           on   built in                  `left join` is written as the project spells outer joins: with or without `outer`
  order-direction      off  built in                  `asc` in an `order by` is written as the project spells it: left out or written
  keyword-case         off  built in                  SQL keywords are written in the case the project chooses
  …
Values of the house style
  final_cte                      `final`                    built in
  function_renames               `substr to substring`, `lcase to lower`  dbt_s2.yml, line 2
  type_renames                   `int4 to int`, `bool to boolean`  dbt_s2.yml, line 9
  custom_rules                   `date-trunc-day`, `prefer-safe-divide`, `no-current-user`  dbt_s2.yml, line 14
  …
Rules the project defines
  function-rename-substr-to-substring-3  on   defined by the project    call 'substring' instead of 'substr'.
  date-trunc-day                         on   defined by the project    use 'date(x)' instead of 'date_trunc('day', x)'.
  no-current-user                        on   defined by the project    avoid 'current_user()' in models. It only finds.
  …
Style packs
  singlestore          the House style as SingleStore reads best    not extended
  dbt-labs             the style guide of dbt Labs                  not extended
  ansi-sql             spellings that every database reads          not extended
  minimal              only the rules that cannot change a result   not extended

To change a rule: `rules:` in dbt_s2.yml, or `dbtS2.rules` in the settings.
```

`dbt-s2 style` says, for each model, what changed, what the project's own rules changed, and what is left to decide, then the totals:

```text
Rules: built in, dbt_s2.yml

models/marts/s2_model.sql  11 changes by 9 rules · 2 to decide
    changes  imports-first 2, final-cte 1, join-type 1
    project  function-rename-substr-to-substring-3 1, function-rename-lcase-to-lower 1, type-rename-int4-to-int 1, type-rename-bool-to-boolean-operator 1, date-trunc-day 1, prefer-safe-divide 2
    decide   line 14   cast-function    SingleStore refuses `cast(… as int)`, so the model does not run as it is; `… :> int` is what it takes
    decide   line 20   no-current-user  avoid 'current_user()' in models
models/staging/stg_customers.sql  2 changes by 2 rules
    changes  imports-first 1, final-cte 1
models/staging/stg_orders.sql  2 changes by 2 rules
    changes  imports-first 1, final-cte 1

3 models: 3 changed.
Changes: 8 places by 3 rules (join-type 1, imports-first 4, final-cte 3)
By project-defined rules: 7 places by 6 rules (date-trunc-day 1, function-rename-lcase-to-lower 1, function-rename-substr-to-substring-3 1, prefer-safe-divide 2, type-rename-bool-to-boolean-operator 1, type-rename-int4-to-int 1)
To decide: 2 (cast-function 1, no-current-user 1)
Time: 16 ms (136 ms to read the project)
Lines are those of each model after its changes: the text --out writes.
```

### Every command

`dbt-s2 --version` prints the version, `dbt-s2 help` lists the commands, `dbt-s2 help <command>` (or `<command> --help`) the options of one with its examples and exit codes, and `dbt-s2 help style` and `dbt-s2 help rules` say how the rules are read. A project is named with `--project <dir>` (default `.`), compiled offline by the embedded engine; the commands that only read compiled output take `--artifacts <dir>` instead.

| Command | What it does | Its own options |
|---|---|---|
| `lsp` | Runs the language server; the extension starts it. | `--pipe <socket>` |
| `lineage` | Writes the column lineage of the whole project as JSON. | `--output <file>` |
| `trace` | Traces a column up to its sources or down to its uses. | `--model`, `--column`, `--direction upstream\|downstream`, `--depth <n>\|all` |
| `impact` | Lists everything a change to columns affects downstream, by database. | `--model`, `--column` (repeat for several) |
| `corpus` | Traces every model and reports the coverage. | `--report <file>`, `--guard`, `--actual-columns <file>`, `--shadow-ddl <dir>`, `--explain-previews`, `--driver` |
| `compiled` | Prints the compiled SQL of one model. | `--variant normal\|full-refresh` |
| `lint` | Checks chunked rebuilds, key settings and YAML columns. | `--skip`, `--only`, `--fail-on error\|warning\|hint\|never`, `--explain <rule>`, `--settings` |
| `chunks` | Shows what each chunk of a chunked rebuild reads. | |
| `style` | What Refactor File would change in each model, and what it leaves to you. | `--check`, `--out <dir>`, `--threads <n>` (default 8), `--settings` |
| `rules` | Every rule with its state and the place that named it. | `--settings` |
| `diagnose` | What the editor would underline in a file, without saving it. | `--stdin`, `--all`, `--details <file>`, `--settings` |
| `hover`, `complete` | The card, or the list, at a place of a file. | `--at <line>:<column>` (from 1), `--stdin` |
| `rename` | Renames a column, CTE, alias, model or macro where it means that thing. | `--at <line>:<column>`, `--dry-run` |
| `functions` | SingleStore's functions, or the card of one. | |
| `format` | Formats SQL files with `sqlfmt`, changing nothing but the layout. | `--check`, `--diff`, `--sqlfmt <path>`, `--sqlfmt-arg <arg>` (repeat) |
| `runs` | The last 20 runs of dbt the editor started, as *Show Runs* lists them. | |
| `outcome` | What the editor puts on each model after a run of dbt. | `--target-path`, `--started`, `--ended`, `--exit` |
| `sweep` | Sends the language server every request of the editor at places spread over the project, and counts the answers and the times. | `--positions <n>` (default 200), `--seed <n>` (default 1) |
| `ping`, `sync`, `preview`, `check`, `explain`, `profile`, `relations` | The live commands: see [Live mode](#live-mode). | `--driver`, `--print-sql`, `--fallback-target`; `preview`: `--cte`, `--variant auto\|incremental\|full-refresh`, `--limit`, `--timeout`, `--output table\|csv\|json`, `--inline-limit`; `explain` and `profile`: `--cte`, `--timeout`, `--output tree\|json`; `profile`: `--yes`; `check`: `--all`; `sync`: `--report <file>`; `relations`: `--output text\|json` |

Options that most of the commands that compile a project share (each also reads `DBT_S2_<NAME>`, as `DBT_S2_PROFILES_DIR` for `--profiles-dir`):

| Option | What it does |
|---|---|
| `--project-dir <dir>` | The project root for `--artifacts`: adds source maps and seed CSV headers. |
| `--profiles-dir <dir>`, `--target <name>`, `--vars <yaml>` | The folder with `profiles.yml`, the target, and the variables, as `dbt` takes them. |
| `--env-file <file>` | One more file of variables, read after `.env` and `.devcontainer/.env`. |
| `--cache-dir <dir>` | Where the engine writes compiled SQL and logs (default `~/.cache/dbt-s2/projects/<project>-<hash>`). |
| `--install-packages never\|when-missing` | Whether the engine may install missing packages (`never`, the default, stops with a message naming them). |
| `--warehouse-columns kept\|ignore` | Whether to use the warehouse columns kept by `dbt-s2 sync` or the editor (`kept`, the default). |
| `--source-columns auto\|complete\|partial` | Whether the columns a source declares are all it has (`auto`, the default). |
| `--format text\|json`, `--log-file <file>`, `--verbose` | The output; every log event as a JSON line in a file; debug events. |

`--format json` is for the commands that have a report: `trace`, `impact`, `corpus`, `lint`, `chunks`, `style`, `rules` and `sweep` (`lineage` writes JSON in any case). Any other command refuses it with exit code 2 and a sentence that names those that have JSON. With it, standard output is one JSON object when the command has a report and empty when it has none; the reason is on standard error, with exit code 1 or 2. `dbt-s2 style --format json` has `rules_from`, `problems`, `load_problems`, `write_failures` (the models `--out` did not write: `path`, `reason`), `models` (with `changed_by_project_rules`) and `totals` (with `places_by_project_rules`); see [The rules of a project](#the-rules-of-a-project) for `rules`. `rename`, `format` and `style --out` write each file whole or not at all; `lineage --output`, `corpus --report` and `sync --report` write in place, so that they may name a pipe. A crash of a command ends with exit code 1 and a line, not with 101.

Every command ends with one of five exit codes, listed by `dbt-s2 --help`: `0` done, `1` not done (an error, or a check that found something), `2` usage error, `3` cannot connect to SingleStore, `130` interrupted with Ctrl-C. The help of each command says when it uses `1`: `lint` when a finding is at or above `--fail-on`, `style --check` when a model would change, `format --check` when a file would change, `style` also when `--out` could not write a model, `diagnose` when a problem is an error (with `--all`, when a model differs), `rename` when the rename cannot be made, `rules` only when a settings file cannot be read, `outcome` only when the project does not compile; `runs` ends with `0` or `2`.

## Commands

Every command is in the Command Palette as *dbt S2: <title>* when it makes sense for the active editor or project; the third column says where else it sits.

**The Actions view.** The dbt S2 icon of the activity bar opens a side bar with one view, **Actions**, which lists the commands as rows to click, with no palette: *Connection* (go live or offline, the target, sync, the statement log), the file in the editor under its own name (what a model can do, or what a scratch SQL file can do), *Project*, *Warehouse* and *Help and server*. The rows follow the editor and the connection. A row shows its key (`Alt+Enter`) or, while offline, `needs Go Live`; a click runs the command all the same, and the command says what it needs. Two rows hold what they made, and open to show it: *Trace Column* the trace of the column (*Comes from*, *Feeds into*, a level deeper with each row you open), and *Explain* the plan's outline, with *Show Query Plan Diagram*, *Profile* and *Open Raw Plan* as rows above it. The commands that are a button of one tab only (the Modified tab, the compiled SQL's tab) stay where they are and are not rows.

| Command | What it does | Also in |
|---|---|---|
| *Get Started* | Opens the getting-started tour. | |
| *Show Lineage* | Opens the Lineage tab of the panel on the active model. | editor context menu |
| *Trace Column* | Walks the column under the cursor up to its sources and down to its uses, under its row in the Actions view. | editor context menu |
| *Show Column Impact* | Writes the report of everything downstream of a column. | editor context menu |
| *Copy Last Impact Report as Markdown* | Copies that report, once there is one. | |
| *Open Compiled SQL* | Shows what the model compiles to, beside it. | `Ctrl+'`, editor title, editor context menu |
| *Switch Normal / Full-Refresh Version* | Shows the other version of an incremental model's compiled SQL. | editor title of the compiled SQL |
| *Show Coverage Report* | The report of how well the project's columns were traced. | status bar menu |
| *Reindex Project* | Reads the project again in full. | status bar menu, Lineage tab |
| *Install Packages* | Installs the packages the project declares, as `dbt deps` does. | the notification that offers it |
| *Choose Target* | Picks the target of `profiles.yml` to compile with. | status bar menu |
| *Show Log* | Opens the output channel. | status bar menu |
| *Restart Server* | Restarts the language server of the project. | status bar menu |
| *Download Server and SingleStore Driver* | Downloads both, at any time. | status bar menu |
| *Status* | The status bar menu itself (it is not in the Command Palette). | status bar |
| *Go Live*, *Go Offline* | Switch live mode on and off (see [Live mode](#live-mode)). | status bar menu |
| *Sync Catalog from Warehouse* | Reads the real columns of the sources. | status bar menu |
| *Forget Warehouse Columns* | Removes the columns that sync kept. | |
| *Preview Model* | The first rows of the model. | `Alt+Enter`, `Ctrl+Enter`, editor title, editor context menu, lens |
| *Preview CTE at Cursor* | The first rows of the CTE the cursor is in. | `Alt+Shift+Enter`, editor context menu |
| *Preview CTE* | The same, from the lens above a CTE (not in the Command Palette). | lens |
| *Check Model Against Warehouse* | Asks SingleStore whether it accepts the model's SQL. | after each save, when `dbtS2.live.checkOnSave` is on |
| *Run Statement at Cursor* | Runs the statement in a scratch SQL file. | `Alt+Enter`, `Ctrl+Enter`, run menu of the editor title |
| *Run Selection or File* | Runs the selection, or the whole file, one statement after another. | `Shift+Enter`, run menu |
| *Run Statement on Target…* | Asks for a target, then runs the statement on it. | run menu |
| *Choose Target for This SQL File* | Picks the target a scratch file runs on. | status bar |
| *Cancel Running Query* | Stops the statement of the query the Results panel shows, on the warehouse. | Results panel |
| *Show Running Queries* | Lists the queries of the Results panel and opens the one you pick. | tabs of the Results panel |
| *Show Statement Log* | Opens everything dbt S2 sent to the warehouse, as SQL. | |
| *Explain Model* | Draws SingleStore's plan. | lens |
| *Show Query Plan Diagram* | Brings the diagram tab of the plan back. | under *Explain* in the Actions view |
| *Profile Model* | Runs the query once, after asking, and adds the rows and times to the plan. | under *Explain* in the Actions view |
| *Open Raw Plan* | Shows SingleStore's own plan. | under *Explain* in the Actions view |
| *Show Chunk Plan* | What each chunk of a chunked rebuild reads. | the lens above the model |
| *Explain Rule* | What a rule checks, writes and why, and when it leaves a place. | light bulb on a finding |
| *Build Model*, *Build with Upstream*, *Build with Downstream*, *Build with Both*, *Run Model*, *Test Model* | Run your `dbt` on the model, as the name says. | run menu of the editor title (*Run Model* and *Test Model* also as buttons of the editor title), lens |
| *Build with Options…* | Builds the model with what you tick: upstream, downstream, a full refresh. Shows the command line before it runs. | run menu of the editor title |
| *Build Project* | `dbt build` of the whole project, after asking. | |
| *Show Runs* | The last 20 runs, with *Run Again*. | run menu of the editor title |
| *Clean Project* | `dbt clean`, after a question that names the folders. | |
| *Generate dbt Docs* | `dbt docs generate`. | |
| *Open dbt Docs* | Starts `dbt docs serve` on this machine and shows dbt's site in an editor tab. | |
| *Clean Up Warehouse* | Runs the project's cleanup macro with dbt, after asking: it drops the tables and views you built and keeps those of the grace period. Offers to write the macro when the project has none. | |
| *Copy Model Name* | Puts the name `ref()` takes on the clipboard. | editor context menu, the tab's menu, Explorer |
| *Show Documentation* | Opens the Documentation tab of the panel on the model in the editor. | editor context menu |
| *Add Missing Sources* | Opens the Sources tab: the sources and hand-written tables no YAML declares, and the YAML that declares the ones you tick. | |
| *Add Source…* | Opens the Sources tab to declare one table, typed or from the light bulb. | light bulb on an unknown table |
| *Convert to dbt Model* | Writes hand-written tables as `ref()` and `source()`, proven first; scratch SQL becomes a new model. | editor context menu |
| *Bookmark Query* | Keeps the statement the Results panel shows, under a name. | *Bookmark* in the Results panel |
| *Show Bookmarks* | Lists the bookmarked queries of the project: *Open*, *Copy SQL*, *Rename*, *Delete*. | |
| *Refactor File* | Writes the model in the house style, proven first. | lens, editor context menu, light bulb |
| *Show Rules* | Every rule with its state and the place that named it, the values, the packs and the problems. | |
| *Create dbt_s2.yml* | Writes the project file with everything as it is in force now. | |
| *Create Checkpoint*, *Delete Checkpoint*, *Refresh Modified* | The checkpoint of the Modified tab, and the tab. | Modified tab title |
| *Change State Folder* | Picks the folder with the `manifest.json` that Chain, Defer and Clone compare with (`dbtS2.state.path`). | Modified tab |
| *Run All Modified* | Runs the buildable rows of the Modified tab with its mode and verb. | Modified tab |

## Settings

All settings are optional; a fresh checkout works with none.

| Setting | Default | What it does |
|---|---|---|
| `dbtS2.target` | profile's default | Target from `profiles.yml` to compile with. |
| `dbtS2.profilesDir` | the project folder | Folder that holds `profiles.yml`; `~` and `${workspaceFolder}` are expanded. |
| `dbtS2.state.path` | `artifacts` | The folder, relative to the project, with the `manifest.json` that Chain, Defer and Clone of the Modified tab compare with. |
| `dbtS2.modified.baseRef` | empty | The branch of *Merge-base* in the Modified tab; empty tries `origin/HEAD`, `origin/main`, `origin/master`, `main` and `master`. |
| `dbtS2.vars` | none | Project variables, as `dbt --vars` takes them: `{run_date: '2024-01-01'}`. |
| `dbtS2.env` | none | Environment variables for `env_var()`; they win over `.env` files and your shell, except `PATH` and names that start with `LD_`, which only your shell sets. |
| `dbtS2.envFile` | none | An extra `.env` file, read after `.env` and `.devcontainer/.env`; `PATH` and names that start with `LD_` in it are left out. |
| `dbtS2.language.auto` | true | Open the `.sql` files of models, macros, tests, analyses and snapshots as Jinja SQL. |
| `dbtS2.diagnostics.asYouType` | true | Check a file while you type; off: when you save. |
| `dbtS2.completion.modelsAsRef` | true | In a model, insert a model as `{{ ref('…') }}`; off: as its table name. |
| `dbtS2.format.sqlfmtPath` | `sqlfmt` on `PATH` | The `sqlfmt` that Format Document and format on save run. |
| `dbtS2.format.sqlfmtArgs` | none | Extra arguments for `sqlfmt`, before the `-` that makes it read standard input. |
| `dbtS2.inlayHints.starColumns` | true | After a `*` whose columns are known, how many columns it stands for. |
| `dbtS2.dbt.path` | `dbt` on `PATH` | The `dbt` the run commands start. |
| `dbtS2.dbt.buildArgs` | none | Extra arguments for every run, after the ones dbt S2 gives; a flag here wins over dbt S2's (`["--defer", "--state", "prod-artifacts"]`). When a workspace sets a target here (`--target` or `-t`), dbt S2 asks before the first dbt command in that folder, and again for another target. |
| `dbtS2.docs.port` | `8580` | The port `dbt docs serve` listens on when *Open dbt Docs* starts it, on this machine only (`127.0.0.1`); 1024 to 65535. |
| `dbtS2.cleanup.graceDays` | 7 | The grace period of *Clean Up Warehouse*, in days (0 to 3,650): what was built in the last 7 days stays. Passed to the macro as `keep_younger_than_days`. |
| `dbtS2.cleanup.macro` | `cleanup_user_models` | The macro of the project that *Clean Up Warehouse* runs with `dbt run-operation`; letters, digits and `_`. |
| `dbtS2.lineage.depth` | 1 | Models shown on each side of the centre when the Lineage panel opens. |
| `dbtS2.rules` | none | The state of a check or a style rule, by id: `{"shard-key": "off", "length-bytes": "fix"}`. The more specific place wins; see [The rules of a project](#the-rules-of-a-project). Takes effect at once. |
| `dbtS2.style.*` (`finalCte`, `imports`, `removeCommentsStartingWith`, `avoidFunctions`, the options of the built-in rules, `functionRenames`, `typeRenames`, `customRules`, `extends`) | none | The values of the house style, as `style:` and `extends:` of `dbt_s2.yml` have them; each is taken whole from the most specific place that names it. Take effect at once. |
| `dbtS2.lint.disabledRules` | none | Deprecated, replaced by `dbtS2.rules`: rules that are off in this workspace, by id. Still read. Takes effect at once. |
| `dbtS2.gettingStarted.openOnFirstStart` | true | Open the getting-started tour the first time dbt S2 starts on this computer. It opens once, never again, also after an update. Only your user settings can set it (the scope is `application`); *dbt S2: Get Started* opens the tour at any time. |
| `dbtS2.style.enabled` | true | The house style's findings (hints and information on a model, with their light bulb fixes) and the *House style* lens. *Refactor File* works either way. Takes effect at once. |
| `dbtS2.server.path` | bundled or downloaded binary | Path to another `dbt-s2` binary; else the bundled one, else the one dbt S2 downloaded, else `dbt-s2` on `PATH`. |
| `dbtS2.server.autoDownload` | true | Download the server when it first starts, and the SingleStore driver when you first go live. Off: only *dbt S2: Download Server and SingleStore Driver* downloads them. |
| `dbtS2.server.downloadBaseUrl` | the releases of `jimvekemans/dbt-s2` on GitHub | Where the downloads come from, for a mirror: an https address of the folder that holds the `v<version>` folders of the release files (`http` only to this computer). |
| `dbtS2.live.rowLimit` | 200 | Rows a preview shows at most: 50, 200, 1,000 or 5,000. The Results panel can change it for the session. |
| `dbtS2.live.binaryFormat` | `hex` | How the Results panel shows a binary value: `hex` (`0x48656c6c6f`) or `text` (UTF-8). The button in a binary column's header switches that column for the session. |
| `dbtS2.live.timeoutSeconds` | 60 | Seconds (1 to 600) after which a preview is stopped, on the warehouse too. *Keep alive* in the Results panel lifts it for one query. |
| `dbtS2.live.driverPath` | bundled or downloaded driver | The SingleStore driver file used when going live; else the bundled one, else the one dbt S2 downloaded. |
| `dbtS2.live.fallbackTarget` | none | A target of your dbt profile whose tables a preview, check, explain or profile reads when an upstream model is not built on the active target, for example a shared nightly build target such as `run`. Empty: a missing upstream model is computed on the fly, at most 20. Does not switch live mode on. |
| `dbtS2.live.checkOnSave` | true | While live, ask SingleStore after each save of a model whether it accepts the model's SQL, and with which columns: its problems appear on the template, its types in hover. Does not switch live mode on. |

`dbtS2.server.path`, `dbtS2.live.driverPath`, `dbtS2.format.sqlfmtPath` and `dbtS2.dbt.path` name code that dbt S2 runs, and `dbtS2.server.autoDownload` and `dbtS2.server.downloadBaseUrl` decide where it comes from, so only your user settings can set them; a workspace, and so a cloned repository, cannot. For the same reason `PATH` and the names that start with `LD_` come from your shell only: dbt S2 leaves them out of the `.env` files and of `dbtS2.env`, and the output channel names each one it left out, never its value.

A repository's settings file (`.vscode/settings.json`) can set `dbtS2.live.fallbackTarget` and `dbtS2.live.checkOnSave`, so that a team shares them; both have the scope `resource`, so a multi-root workspace can set them for each folder. Neither one switches live mode on, and a change is used at the next save or request, without a restart.

The editing settings (`completion.modelsAsRef`, `format.*`, `inlayHints.starColumns`) take effect at once, without a restart.

Changing `dbtS2.target`, `profilesDir`, `vars`, `env`, `envFile` or `server.path`, or one of the `.env` files, restarts the server; a new driver path is used after *dbt S2: Restart Server*. A project that was live is live again after such a restart, without a question, when it is the same target and its profile still connects to the host, port and user you said yes to; after a change of `dbtS2.target`, or Go Offline while it restarts, it stays offline until you go live again. A server that could not be downloaded starts again when `server.autoDownload` or `server.downloadBaseUrl` changes.

## What "offline" means

Offline is the default, and offline dbt S2 never connects to a warehouse. Compiling stays offline in live mode too: the embedded engine answers dbt's introspection questions (such as `adapter.get_columns_in_relation`) from the project's own lineage, statements a macro sends (such as `run_query`) are not executed, and `on-run-start` / `on-run-end` hooks never run.

To compile without your credentials it sets, only for its own process:

- `DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true`, because the dbt v2 fork treats SingleStore as experimental;
- every variable that the active profile in `profiles.yml` reads with `env_var('NAME')` and no default, when it is not set anywhere, to the placeholder `dbt_s2_offline`.

The status bar tooltip lists each placeholder and what needs it. A model that reads a missing variable without a default gets a diagnostic naming it; set it in `.env` or `dbtS2.env`.

dbt S2 writes its cache under `$XDG_CACHE_HOME/dbt-s2/` (default `~/.cache/dbt-s2/`). In the project it writes nothing, except the line `dbt_internal_packages/` that dbt itself adds to an existing `.gitignore`; on a read-only project, add that line yourself. What you ask for is written: *Create dbt_s2.yml* writes the project file, *Create Checkpoint* a ref and its objects in `.git`, *Clean Up Warehouse* the macro file you said yes to, and `dbt-s2 style --out`, `rename` and `format` the files they are told to.

**No AI.** dbt S2 calls no language model and has no feature that writes SQL, a model or a description from a prompt. What it writes is read from your project or proven on it, and a description is what you typed. It contributes no chat participant or tool to the editor, has no setting for a provider, and never passes dbt's `--ai-provider` flag.

## Live mode

Live mode is a read-only connection to the SingleStore of the active target. It is off until you switch it on, in every window, and a setting cannot switch it on.

**Go live.** Click the status bar and choose *Go live* (or run *dbt S2: Go Live*). The first time for a host, port and user, one prompt names where it will connect and as whom; after that it connects without asking. Host, user and password are the ones dbt itself would use: the active target of `profiles.yml` with its environment variables (your shell, `.env`, `.devcontainer/.env`, `dbtS2.envFile`, `dbtS2.env`). dbt S2 asks for no password and neither stores nor logs one; a variable that is not set is named in the message. The status bar then ends in `live (<target>)`. *Go offline* closes the connection: with the driver that comes with dbt S2, no session of dbt S2 stays on the warehouse.

**Sync Catalog from Warehouse** runs on going live (when the columns were never read, or more than a day ago) and on demand. It reads `information_schema.columns` for every source table and for every table a macro asked about while compiling. Those columns replace the YAML's for sources; a model's own columns always come from its SQL. The report lists tables that were not found, columns the YAML declares but the warehouse lacks, and columns the warehouse has but the YAML misses, each with YAML to copy. The columns are kept on this computer (in the project's cache folder, `~/.cache/dbt-s2/projects/<project>-<hash>/warehouse/`, one file per host, port, user and database, readable by you only) and stay in use offline; the status bar tooltip says when they were read. *Forget Warehouse Columns* removes them.

**Preview.** Alt+Enter previews the model in the active editor, Alt+Shift+Enter the CTE the cursor is in; while live, the same two actions sit above the model and above each CTE. The Results panel shows the rows and a header that says what ran, for example `paid · order_payments · default · 200 rows, more exist · 1.8 s`.

- A preview runs the last saved version of the model, compiled by dbt S2, and says so when the editor has unsaved changes.
- An incremental model is previewed as its incremental run when its own table exists, else as a full refresh; the panel switches between the two.
- A source or seed the statement reads must exist. When one does not, nothing is sent and the panel says which, with the `dbt seed --select …` line that loads a seed. A missing upstream model does not stop a preview: see *Missing upstream models*.
- NULL and an empty text look different; numbers are exact, however large; a long value is cut in the grid and shown whole when you click it; JSON is laid out in the detail pane.
- A binary value (`BINARY`, `VARBINARY`, `BLOB`) is shown in hex, `0x48656c6c6f`. The `0x` button in the column's header, or *Show as text* in the detail pane, shows that column as UTF-8 text instead (`Hello`): a byte that is not UTF-8 reads `�`, a control character its picture (`␀`), and tab and line breaks the marks of any text. The choice holds for that column name while the panel is open; `dbtS2.live.binaryFormat: text` makes text the start. Copy and *Save as CSV* take each column as it is shown, so hex is the one to copy when the exact bytes matter.
- Copy as TSV or Markdown, for the whole page or a selection. *Open SQL* shows the statement that was sent.
- *Bookmark* keeps that statement under a name (`stg_orders · dev` unless you type another), with its model, CTE and target. *dbt S2: Show Bookmarks* lists them, newest first; *Open* puts one in an untitled SQL editor, where **Ctrl+Enter** sends it again through the same read-only guard as any scratch SQL. Bookmarks are yours: they live in VS Code's workspace state, per project folder, and nothing is written into the repository.
- *Cancel* (or going offline, or closing VS Code) stops the statement on the warehouse.

**Queries side by side.** A new preview or run does not stop the one that is running: each query runs on a read-only session of its own, at most 4 at once for a project. With two queries or more, the Results panel gets a row of tabs above its toolbar, one for each query, for example `stg_orders · 12 s`, `checks.sql · 6 statements · done` and `orders · failed`; a running one carries a spinner. A click, or the arrow keys, Home and End, opens another one; *Cancel*, *Rerun*, the rows and the actions on them are those of the open tab, and a query that ends while you look at another stays in its tab, marked with a dot until you open it. The ✕ of a tab closes it, which stops its query if it runs. With one query there is no row and the panel looks as it always did. The row keeps 8 queries: past that, the one that ended longest ago goes. *dbt S2: Show Running Queries* lists them too.

- Previewing the same model or CTE again restarts its own tab. A scratch file reuses its tab once its statement or run has ended; while that one still runs, the next statement of the file gets a tab of its own.
- A fifth query at once is not sent: `4 queries are running. Cancel one, or wait for one to end.`
- Only the first session stays open between queries; the second, third and fourth close when their query ends. A check on save, an explain and a profile have a session of their own and do not wait for a query.
- The rows of every query are kept for the detail pane, 128 MiB in all. Past that the rows of the query that ended longest ago go, and a long value of it says `These rows are no longer kept. Run the query again.`

**Keep alive.** A statement is stopped at `dbtS2.live.timeoutSeconds` (60 s), on the warehouse too. The *Keep alive* switch beside *Cancel* lifts that limit for the query of the open tab: it then runs until it ends, you cancel it, or dbt S2 goes offline, and its running line reads `Running · 1 min 05 s · kept alive` instead of `· stops at 60 s`. It works while the query runs. Switched off again, the limit counts from that moment. Every new query starts with it off; on a query that has ended, the switch says how *Rerun* starts, and a result that was stopped at the limit offers *Run again without the time limit*. A restart of the server that dbt S2 makes by itself (settings or projects changed) waits for the queries that run, a kept-alive one included.

**Missing upstream models.** When an upstream model is not built on the active target, dbt S2 reads its table under `dbtS2.live.fallbackTarget` if that setting names a target where the table exists. Every other missing model is computed on the fly: its SQL stands before yours as a CTE named `__s2__<model>`, level by level, at most 20 models. The header says which, for example `daily_revenue · default · 200 rows, more exist · 2.3 s · 2 tables from the shared build (run), 1 computed on the fly`, and *Open SQL* shows what was sent. Past 20, nothing is sent: `Cannot preview daily_revenue: 23 upstream models are not built, and dbt S2 computes at most 20 on the fly. Build them first:` with the `dbt run --select …` line. A missing source still stops the preview. When the shared build cannot be read, the output channel says so once (`The shared build is not used: …`) and every missing model is computed on the fly; dbt S2 asks again when `dbt_project.yml` or a `profiles.yml` is saved in the editor, when the project is read again in full (*dbt S2: Reindex Project*) or when `dbtS2.live.fallbackTarget` changes.

**Check on save.** While live, after each save of a model (`dbtS2.live.checkOnSave`) and on demand with *dbt S2: Check Model Against Warehouse*, dbt S2 asks SingleStore whether it accepts the model's SQL, without reading rows. What it refuses appears in the Problems panel, from `dbt S2 (warehouse)`, on the line of the template, in SingleStore's own words and with its number: an unknown column on the column (`Unknown column 'o.statuss' in 'field list' (SingleStore 1054)`), a missing table on its `ref(...)` or `source(...)` call (`Table 'dbt_s2_fixture.raw_regions' doesn't exist (SingleStore 1146)`), a syntax error at the text SingleStore names (`Syntax error near 'form stg_orders o' (SingleStore 1064)`). When the name is in an upstream model computed on the fly, the text ends `It is in stg_customers, which dbt S2 computed on the fly because it is not built.` When SingleStore accepts the SQL but returns other columns than dbt S2 traced, the first line of the model gets a warning: `Lineage differs from the warehouse: dbt S2 traced 5 columns, SingleStore returns 6. Not traced: note.` A model it accepts shows SingleStore's own types first in the hover of its columns.

**Run a scratch statement.** In a scratch SQL file, Alt+Enter or Ctrl+Enter, or *Run* above a statement, runs the statement the cursor is in, from its first word to its `;`. Outside any statement (a blank line, a comment, after a `;`) the nearest one above runs, and when there is none above, the first one below. The header starts with the file and the line, for example `Untitled-1 · line 3 · default · 200 rows, more exist · 0.0 s`. The same limits and the same guard as a preview apply. A file with no statement says `There is no SQL statement in this file.`; a model of the project says `<file> is a model of this project: use Preview Model to see its rows.` (`snapshot` for a snapshot)

A `.sql` file of the project outside its model, test, snapshot, analysis and macro folders (for example `queries/orders.sql`) is scratch SQL too: it gets the same keys, the *Run* lens and the run button in the editor title, instead of dbt's build and run buttons. So does a `.sql` file that belongs to no project, wherever it is; it runs on the connection of its nearest project.

**Run a selection or a whole file.** In a scratch SQL file, Shift+Enter, or *Run Selection or File* in the run button's menu and the Command Palette, runs the selected text exactly as selected, and the whole file when nothing is selected (only the caret). With several selections, each runs, in the order of the file. The text is cut into statements where *Run Statement* cuts them (at a `;` outside strings, comments and Jinja); a comment or white space alone is no statement. The statements run one after another on the connection of the file's target, each with `ref` and `source` filled in, under the same guard and the same limits as one statement; the question about another target is asked once, before the first. A statement the guard refuses is not sent, and one that SingleStore refuses keeps its code and message; the run goes on. It stops when you choose *Cancel* (the statement that runs is stopped on the warehouse, and the ones after it say `Not run: the run was cancelled at statement 3.`), when the connection is lost (`Not run: the connection was lost at statement 3.`), and when its results reach 64 MiB (a statement whose rows stop at what is left of them says `This run holds 64 MiB of results: this statement's rows stop here.`, the ones after it `Not run: this run already holds 64 MiB of results.`). A file or selection of more than 100 statements runs nothing: `checks.sql has 143 statements; one run takes at most 100. Select the part to run.`; a selection of only white space or a comment says `There is no SQL statement in the selection.`, and a selection the file no longer holds (it changed under it) says `The selection could not be read. Select again and press Shift+Enter.` and runs nothing either. A new run does not stop one that is running: see *Queries side by side*.

*Rerun* of a run of a selection, and the *Rows* selector beside it, are disabled once the file changed (`The file changed since this run. Press Shift+Enter to run again.`), because the selected ranges no longer fit; a run of the whole file runs the whole file as it is then.

The Results panel shows one statement as *Run Statement* does. Two or more get a summary and a strip: `checks.sql · 6 statements · default · 4 succeeded · 1 failed · 1 not sent · 2.4 s` (*succeeded* counts the statements that ran without a failure, one that returned no rows included; then come *failed*, *cancelled*, *not sent* and *not run*, each only when above 0; while the run goes on it reads `checks.sql · statement 3 of 6 · default`), and one entry per statement: `1 · 200 rows`, `2 · 0 rows`, `3 · failed`, `4 · not sent`, `5 · running`, `6 · waiting`. *Not sent* is a statement the guard refused; *cancelled* is the statement that was running when you chose *Cancel*, and *not run* the ones the run never reached because it stopped. The first entry is open. A click opens another one; from the keyboard, the arrow keys, Home and End move between the entries, and Enter or Space opens the one they moved to. An open entry shows its rows or its message as a single result is shown, and the editor shows its statement without taking the focus (not once the file changed: the statement may no longer be where it was). The entry's tooltip is its line and its first line. The strip scrolls sideways when the entries do not fit.

**Run on another target.** A scratch SQL file runs on the editor's target until you choose another one for it: click `$(database) <target>` in the status bar, run *dbt S2: Choose Target for This SQL File*, or use *Run Statement on Target…* from the run button's menu, which asks for the target and then runs. The picker lists the targets of the project's profile in `profiles.yml`, and *Other target…* takes any name. The choice is kept per file (an untitled file keeps it until it is closed); *Editor's target* goes back. A statement then runs over a read-only connection of that target's own, while the editor, completion, previews, checks and dbt builds stay on the editor's target. `ref` is filled in with the table of the model under the chosen target, and the header names it: `orders.sql · line 3 · nightly · 200 rows, more exist · 0.4 s`. The first time for a host, port and user, the prompt `Run on <host>:<port> as <user>?` with the button `Run on <target>` asks before connecting; a yes counts for going live there too, and the other way round. Until you answer, the Results panel keeps what it showed and nothing runs; after a no it says `Not run: you did not say yes to target nightly. Run the statement again to be asked.` A target whose host, port or user changed since your yes is not run: `Not run: target nightly now connects to <host>:<port> as <user>, not where you said yes to. Run the statement again to be asked.` A target the profile cannot connect to says why, as going live does: `Cannot run on target nightly: …`. A target the profile does not have: `Not run: target nightly not found in profile <profile>`. It needs live mode: going offline closes these connections with the live one. The same limits, guard and statement log apply.

**Explain and Profile.** *Explain* (above a model's first line and above each statement of a scratch file, or *dbt S2: Explain Model*) asks SingleStore for its plan and draws it as a diagram in a tab beside the code, titled `Query Plan · <model>` (`Query Plan · <model>.<cte>` for a CTE), and as an outline under the *Explain* row of the Actions view. The diagram has the answer at the top, the tables it reads at the bottom and the rows flowing upward. Each step is a card: what it does in plain words with SingleStore's own name for it under the words, the table a scan reads, the rows SingleStore expects (`400,000 rows (estimated)`) and, after a profile, the rows counted and the time with its share of every step's time as a bar (`8 ms · 40% of the time`). A step that moves rows between leaves is dashed and tinted, and a regrouping or a copy to every leaf carries the banner `Moves rows between leaves`. A click on a card, or Enter on it, shows its details beside the diagram: the sentence that says why, the figures, and every value SingleStore gave for the step; a scan of a model, seed or source offers to open its file. The up, down, left and right keys walk the diagram (up to the step a step feeds, down to a step that feeds it, left and right along a row), `+`, `-` and `0` zoom in, zoom out and fit, and the wheel pans as in the Lineage panel. The outline lists each step, the table a scan reads (click to open its model, seed or source), and the rows SingleStore expects; it starts with how many steps move rows between leaves, and each of them carries a warning icon and, on hover, one sentence that says why. Picking a step in it selects its card, and *Show Query Plan Diagram* (a row above the outline) brings the tab back. *Open Raw Plan* (a row above the outline, and in the tab's bar) shows SingleStore's own plan. *Profile* (a row above the outline) or *Profile…* (in the tab's bar) asks first, for example `Profile customer_orders?` with `This runs the whole query: about 400,000 rows are read and then discarded. It stops after 120 s.` and the button `Run and profile`; it then shows the rows and the milliseconds of each step, on the outline and on the cards. Only a statement that was just explained can be profiled: `Not run: a profile runs only a statement that was explained first. Explain it, then profile it.` When the model, what it reads or the connection changed since, `Not run: <model>, what it reads or the connection changed since it was explained. Explain it again, then profile it.` The plan is of the last saved version of a model, and with unsaved changes in the editor its header says so: `order_payments · default · plan · 0.1 s · last saved version`. A plan nested too deep to read says `SingleStore's plan could not be read: the plan is more than 1,000 steps deep, the most dbt S2 reads.`

A preview, check, explain or profile asked before dbt S2 has read your last save waits for it, at most 5 seconds. Then nothing is sent, and the answer is `Not sent: <file> changed since dbt S2 last read the project. Try again once it is read.` When the project does not compile, it is answered at once with `Not sent: <file> changed since dbt S2 last read the project, and the project does not compile now. Fix what Problems shows, then try again.`

**Limits on every statement.** At most the chosen number of rows (dbt S2 asks for one more, to know whether more exist), 16 MB, and `dbtS2.live.timeoutSeconds`; at either limit the statement is stopped on the warehouse. *Keep alive* lifts the time limit of one query, and only that limit.

**What is sent, and nothing else.**

| Statement | When |
|---|---|
| The SELECT of the model or CTE you preview, as you wrote it, with a row limit added | preview, or a statement you run in a scratch file, or each statement of a selection or file you run with Shift+Enter, one after another (on the target chosen for the file, over its own connection) |
| The same SELECT, asked for its columns and no rows | check |
| `explain json` and the same SELECT | explain |
| `profile` and the same SELECT, then `show profile json` | profile, after you confirm |
| `select … from information_schema.columns` / `.tables` for named tables | sync; before a preview, to see that its tables exist |
| `select current_user(), @@memsql_version, @@sql_mode`, and one fixed SELECT of constants that proves the server reads comments and text values the way dbt S2 does | each new session |
| `select connection_id(), aggregator_id(), @@session.time_zone`, `kill query` for dbt S2's own statement | by the driver: to connect and to cancel |

A statement, whatever it is sent for, is sent only when dbt S2's own SQL parser reads it as exactly one query that changes nothing: no second statement, no `INTO`, no locking clause, no data change nested inside, and no `/*!` comment anywhere. Whatever the parser cannot read is refused. Live mode is refused altogether when the session's `sql_mode` holds `ANSI_QUOTES`, `NO_BACKSLASH_ESCAPES` or `ANSI`, because text values would then end elsewhere for the server than for the parser. One limit of the promise: a SELECT can call functions defined in your database, external ones included; dbt S2 runs the SELECT you wrote and adds nothing to it.

Everything sent is appended to the statement log, plain SQL with a comment line per statement: *dbt S2: Show Statement Log* opens it (`live/statements.sql` in the project's cache folder).

**Times.** A `TIMESTAMP` and a `DATETIME` are shown as SingleStore returns them, in the server's own time zone. Nothing is converted. (The driver asks for a UTC session, but SingleStore ignores a session time zone.)

**From a terminal**, with the same profile and variables:

```sh
dbt-s2 ping --project .                       # who answered, which version, encryption, driver, timings
dbt-s2 ping --project . --verbose             # adds what helps when the first contact fails
dbt-s2 sync --project . --report columns.md
dbt-s2 preview --project . order_payments --cte paid --limit 50 --output csv
dbt-s2 preview --project . order_payments --print-sql   # what would be sent; opens no connection
dbt-s2 preview --project . daily_revenue --fallback-target run --inline-limit 20
dbt-s2 check --project . order_payments       # SingleStore's verdict on a model's SQL; --all: every model
dbt-s2 explain --project . order_payments --cte paid   # the plan as a tree; --output json: SingleStore's own
dbt-s2 profile --project . order_payments --yes        # runs the query once; without --yes it only asks
dbt-s2 relations --project .                  # where each model lives under the active target
```

`dbt-s2` reads the same `.env` files as the editor: `.env` and `.devcontainer/.env` in the current folder and in the project folder, then the file given with `--env-file`. A file's value wins over the shell's, except for `PATH` and the names that start with `LD_`: only your shell sets those, and a warning names each one a file set. `ping --verbose` says where each variable of the profile came from, by name and file, never its value.

Exit codes of the live commands: 0 rows or report; 1 nothing sent, rejected or stopped at the time limit; 3 cannot connect.

The driver is the SingleStore ADBC driver, built from `singlestore-labs/singlestore-adbc-connector` at a pinned commit with one change: it keeps no idle connections, so that *Go offline* ends dbt S2's sessions on the warehouse (the change is in `scripts/driver-patches/`). It is downloaded the first time you go live, or bundled in the offline package as `server/lib/dbt/libadbc_driver_singlestore.so`, with the licence texts of everything in it and the text of the change (`LICENSES.txt` beside it). A driver you name in `dbtS2.live.driverPath` is used as it is: unless it has the same change, its sessions stay open on the warehouse, idle, until the window is closed or reloaded.

## Lints

dbt S2 checks three things that dbt and SingleStore only tell you when a build runs, or never tell you: key settings SingleStore refuses, chunked rebuilds that would lose or repeat rows, and YAML that no longer matches the SQL. It needs no warehouse. It reads the SQL that dbt S2 compiled, and runs again after every save.

**In the editor.** A finding is underlined where it is written, in the model's SQL or on the line of the YAML file that holds the setting or the column, and listed in the Problems panel. A finding inside the SQL a macro call renders sits on the call, and on the argument that names the table when the finding is about one table. The light bulb offers *Explain <rule>*: what the rule checks, why it matters, what to do, and when dbt S2 can be wrong.

**Chunked rebuilds.** A table or incremental model with `chunks` above 1 carries a line over its first line, for example `4 chunks · 3 inputs filtered on hub_customer_hkey · 2 read in full`. Click it for what each chunk reads, input by input; choosing an input goes to where the model reads it. The same from a terminal:

```
$ dbt-s2 chunks customer_orders --project .
customer_orders · table · rebuilt in 4 chunks on every run, swapped in when all are loaded

  input                 chunk filter        each chunk reads
  hub_customer          hub_customer_hkey   its part
  sat_customer          hub_customer_hkey   its part
  link_customer_order   hub_customer_hkey   its part
  sat_order             -                   all of it
  ref_country           -                   all of it

Checked: 4 joins, 1 GROUP BY, 1 window. No findings.
```

**The rules.**

| Rule | Severity | Finds |
|---|---|---|
| `chunk-join` | warning | a join between two chunk-filtered inputs that does not match their filter columns |
| `chunk-repeat` | warning | rows that every chunk of a rebuild returns again |
| `chunk-group` | warning | a GROUP BY, DISTINCT or aggregate that leaves out the chunk key |
| `chunk-window` | warning | a window that is not partitioned by the chunk key |
| `chunk-limit` | warning | a LIMIT in a chunked rebuild |
| `chunk-no-key` | error | chunks with nothing to split on |
| `chunk-output` | warning | chunks that split the result instead of the inputs |
| `key-column` | error | a key setting that names a column the model does not return |
| `table-keys` | error | key settings that SingleStore refuses together |
| `shard-key` | hint | a shard key that the joins on the table do not use |
| `yaml-column` | warning | a column the YAML lists and the SQL does not return |
| `contract-column` | error | an enforced contract whose columns differ from the SQL |
| `select-star` | hint | a star over a table whose columns are not known |

An error is something dbt or SingleStore refuses. A warning builds and may be wrong. A hint is advice.

**Switching a rule off.** For the project: `join-type: off` under `rules:` in `dbt_s2.yml`; for you or this workspace: `dbtS2.rules` (see [The rules of a project](#the-rules-of-a-project)). For one model, where you know better than the rule: `meta: {dbt_s2: {allow: [chunk-join]}}` in its config; `dbt-s2 lint` then counts the finding as allowed instead of listing it.

**What the chunk rules follow, and what they do not.** They follow a chunk filter (`chunk_where`, `chunk_and`) from the input it filters through CTEs, joins, GROUP BY, DISTINCT, windows, UNION and LIMIT, in the SQL of the model's first build. They do not follow a filter inside a subquery in a WHERE (`where id in (select …)`), a filter on an expression, a filter inside an ON or an OR, a table function, a recursive CTE, an EXCEPT or INTERSECT of filtered and unfiltered parts, or what happens to rows after a select list left their chunk key out. What was not followed is never reported as fine: the chunk plan ends with `Not checked: …` and the line it is on. Two columns that always go together (a business key and its hash key) look different to dbt S2; that is what the allow list is for.

**From a terminal.**

```
dbt-s2 lint --project .                                  every model; exit 1 when a finding is an error
dbt-s2 lint --project . customer_orders dim_customer     some models
dbt-s2 lint --project . --only chunk-join --fail-on warning --format json
dbt-s2 lint --explain chunk-join                         the rule in full; needs no project
dbt-s2 lint --project . --skip shard-key --settings none  the command line's own place, and no settings file
dbt-s2 chunks customer_orders --project . [--format json]
```

`--skip <rule>` and `--only <rule>` may be repeated. `--fail-on error|warning|hint|never` sets the least severe finding that makes the exit code 1 (default `error`).

## Limits

### Hard limits

What dbt S2 refuses or stops at, and what it does then. A number here is read from the code; a limit of live mode is under [Live mode](#live-mode) (rows, 16 MB, time, 4 queries at once, 128 MiB of kept rows, 100 statements, 64 MiB, 20 models computed on the fly, 1,000 levels of a plan).

| What | The limit | Past it |
|---|---|---|
| A file of the project's rules: `dbt_s2.yml` and every file it extends | 256 KB; lists and mappings nested at most 64 levels in one line | The file is not read: one problem on its line |
| `.vscode/settings.json` | 2 MB | A settings file that cannot be read stops `dbt-s2` (exit 1); the editor says so |
| `dbt_project.yml`, read for the project's name by the rules | 256 KB | Not read |
| A YAML anchor or alias (`&name`, `*name`) in `dbt_s2.yml` or an extended file | none allowed (copying what an alias names, many times, turns a small file into gigabytes) | The file is not read at all: one problem on its line, and none of it applies |
| A link as `dbt_s2.yml` (or its three other names), as `dbt_project.yml`, `.vscode/settings.json` or an extended file | Followed link by link, only where it leads inside the repository (the nearest folder above the project that holds `.git`, else the project's folder); a regular file only; at most 32 links and 4,096 parts on the way | One problem on the first line (an error for `settings.json`), and none of it is read |
| `extends:` | Entries: a preset's name or a relative path ending in `.yml` or `.yaml`; at most 32 entries in a list, 8 files deep, 16 files in all; no cycle; no absolute path, `~` or URL (your user settings may name an absolute path, and that file extends only inside its own folder) | A problem on the entry's line; the other entries are read |
| A list in the project file (`avoid_functions`, `remove_comments_starting_with`, `custom_rules`, `function_renames`, `type_renames`) | 200 entries | The rest is not read, and a problem says so |
| Rules a project defines (every `custom_rules` entry and every rename; a type rename is two) | 256 | The first 256 are read, and a problem on the list says how many were left out |
| The id of a rule of your own | 64 characters, lowercase words joined by `-`, not the id of a built-in rule | A problem on its line; the entry is skipped |
| Problems listed for the project's rules | 100 | A line says how many more there were |
| A pattern (`match`) | One SQL expression; 2,000 bytes; 16 variables; 64 levels deep; `$...rest` once, as the last argument of a plain call | A problem on its line; the rule is skipped |
| What a pattern is matched against | An expression nested more than 100 deep is not matched | The walk goes on past it |
| A model that holds the word `__s2ph_` followed by a number (the proof writes its holes with it) | none | A rule of your own does not match it; a replacement that holds it is refused |
| What a rule of your own writes | Its replacement written into a rewrite: a budget of 50,000 nodes and 20 for each node of the model's SQL; a round that would make the text more than 4 times as long as the model and 16 KiB; 8 rounds for each rule | The place is left, with the reason |
| A chain of `select *` through CTEs | 200 levels | A rename or a rewrite through it is refused |
| `||`, `concat` or `using` of more than 200 parts | 200 | The place is left |
| `cast(x as char(n))` rewritten as `x :> varchar(n)` | `n` up to 8,192 | The cast is `cast-function`'s |
| A plan of the modified nodes (the Modified tab) | 500 nodes | Refused, with a sentence that offers *Chain* |
| A file read for the Modified tab | 4 MB, inside the project, a regular file | Not read |
| A run of git for the Modified tab | 5 minutes, 64 MB of output | The tab shows the message |
| The project's own `.sql`, `.yml` and `.yaml` files, found by one walk | 32 folder levels; a link only to a place inside the project; a regular file of at most 4 MB | Left out |
| Last-run lens on the Modified tab | The first 200 rows | The others have none |
| Runs that *Show Runs* keeps | 20 | The oldest is dropped |
| A save from the Documentation tab | A description of 8 KB; 2,000 columns in one save; no control character but a line feed and a tab | Not sent; the tab says which |
| Query bookmarks of one project | 200; 256 KB of SQL each; a name of one line, 120 characters | Refused, with the limit in the message |
| *Open dbt Docs* waiting for `dbt docs serve` | 15 seconds | It says so; the terminal has dbt's output |
| A download | 5 redirects; the compressed stream at most twice the length of the file and 64 KiB; no step from https to http | Refused |

### Known limitations

- **The Documentation tab edits what its line reader can see.** An entry whose `name:` is not its first key is read by dbt and not by the tab: the tab then says it cannot tell where the descriptions go and saves nothing, so that no second entry is written. A comment that stands alone on a line between `description:` and a value that starts on the next line is dropped when that value is replaced. A text that cannot be kept as a block (it starts with a space, or a line ends in one) is written on one line in double quotes.
- **Convert to dbt Model compares table names exactly.** `RAW.orders` where the project declares `raw.orders` is left as written and named. A table that more than one node of the project writes is left too.
- **A missing source lists the first 20 places that read it**; the count beside them is of all of them, and *Use source() in N models* takes at most 50 models in one preview.
- **A clone of the chain follows dbt S2's own list of the changes since the checkpoint**, not dbt's: when the state's manifest is older than the checkpoint, dbt may build a node whose parent was not cloned (the tab warns when the manifest is older).
- **A change of a macro finds its callers by name.** The Modified tab reads `name(` inside `{{ }}` and `{% %}`, follows it through the macros that call a macro, and counts `default__x` and `<adapter>__x` as a change of `x` (what `adapter.dispatch('x')` calls). A macro called by a name that is built at run time is not found.
- **`union-distinct: fix` keeps the duplicate rows.** `union` removes them and `union all` does not, so the model can return more rows; no proof covers that, and the report, *Explain Rule* and this README say so. The project that writes `fix` has decided it.
- **A rule of your own that writes a macro call has no proof on the tree.** It is rendered again and proven by the columns, their order and their inputs, and by the types when live; a macro that returns other values from the same columns is not caught. *Explain Rule* says so.
- **Types are checked only when dbt S2 is live.** What a rewrite of your own or a built-in step does to a column's type is asked of SingleStore after you go live; offline the report says `Types were not checked: dbt S2 is offline.`.
- **Two rules of your own that undo each other** are stopped when a text repeats, and the second is left with the reason; on a model that holds both spellings the result is the later rule's, and the report counts more places than differ.
- **A rule of your own that only your user settings define cannot be named in `dbt_s2.yml`**: the file cannot see your user settings, and reports the name as unknown. Name it in your settings, or define it in the project.
- **A problem that appears only when the rules are put together** (a name under `rules:` that no place defines, in an extended file) is in the log and in *Show Rules* and `dbt-s2 rules`, not underlined in Problems; the problems of reading a file and of `extends:` are underlined on their line.
- **The boundary of `extends:` is the nearest folder with a `.git`.** A project inside a home folder that is itself a work tree (a dotfiles repository) has the home folder for a boundary. A folder that is swapped for a link between the check and the read of a file is found out afterwards, not prevented.
- **Many rules of your own on a very large model take time.** Each is proven with a render of the model: 500 rules on a model of 2,000 columns took about a minute in a debug build (a release build was not measured).
- **The Modified tab runs git's clean filters.** Looking at what changed adds your files to a copy of the index in a scratch object folder, which hashes them through the filters your repository configures; none of it is written to `.git`. Creating a checkpoint writes the objects.
- **A last-run lens is on a model row only.** A source, a seed, a snapshot, a test and a row under *Also in the chain* have none, and only the first 200 rows are looked at.
- **`dbt-s2 lineage --output`, `corpus --report` and `sync --report` write in place**, so that they may name a pipe or a device. The error output of a command is not made plain: a name from a repository that holds a control character can reach the terminal there.
- **Offline, the house style does not know every type.** `case-over-if`, `case-over-decode`, a `char(n)` cast and a cast to `date`, `datetime` or `time` wait for a type that is not known offline: the first two are made when dbt S2 is live and SingleStore checks the types, the casts are for you to decide. A cast to a date or a time also waits for the warehouse's conversion level, which dbt S2 reads once it has been live. The lens counts the places the rules find offline; the message after *Apply* counts the places of the steps that held, so it can differ, and the report says which step was dropped.
- **`cast-operator` rewrites `date`, `datetime` and `time` casts from conversion level 7.0 (a `time`: 8.0) for a value of a measured type, and `char(n)` of a value known to be no float or double**, and `type-names` leaves `numeric` and `fixed` inside `cast`: SingleStore does not return the same thing for the other casts (see [House style](#house-style)); they are `cast-function`'s to decide.
- **A preview needs the sources and seeds it reads.** A missing source or seed stops it, with the command that loads a seed. A missing upstream model is read from the shared build or computed on the fly, at most 20 of them; a model that cannot be computed, or a 21st, stops it with the `dbt run --select …` line that builds them.
- **Explain of a model whose missing upstream models are long to compute can pass the time limit.** The editor then says `Stopped after 60 s, the time limit in dbtS2.live.timeoutSeconds. The statement was cancelled on the server.` (60 s unless you changed the setting), and there is no plan. In a terminal, `dbt-s2 explain` does not say which upstream models it computed on the fly.
- **A scratch `ref` to a model that is not built gets SingleStore's own answer.** The `ref` is filled in with the model's table, and nothing computes the model on the fly, as a preview does: the answer is `Table '…' doesn't exist (SingleStore 1146)`.
- **A scratch statement on another target fills in `source` with the editor's names.** `ref` follows the chosen target; a source keeps the database and table it has under the editor's target. *Explain* of a scratch statement runs on the editor's target, whatever target is chosen for the file. To read the other target, dbt S2 reads the project once under it, in a process of its own (a few seconds on a large project, while the status bar says `dbt S2: reading the project under target <target>`), and again after the project is read again in full.
- **A killed server leaves its statement running.** Cancel, closing its tab in the Results panel, going offline, closing VS Code and the time limit all stop the statement on the warehouse. If the `dbt-s2` process itself is killed, the statement it was running goes on until it ends.
- **Live mode was measured on SingleStore 10.10 without encryption.** `ssl_mode: required` with the cleartext plugin builds the same connection string as dbt and is covered by tests, but has not met a server yet; `dbt-s2 ping --verbose` is the first thing to run when it fails.
- **Disabled models have no lineage.** A model with `enabled: false` is not compiled; opening it says so and how to turn it on.
- **The SQL parser reads a few forms differently from SingleStore.** The ones the alpha does not close are listed with their reasons in `server/fixtures/dialect/differences.txt`: some forms of `SHOW` and `EXPLAIN` (`EXTENDED`, `JSON`, `SHOW INDEX … WHERE`), `CHECK TABLE`, `SET TRANSFORM` and `RELOAD TRANSFORM` of a pipeline, `CHAR(1) BINARY`, and `qualify` or `top` as an alias. For those the editor can read a statement otherwise than SingleStore does.
- **Procedure, function and pipeline files are read, and a name in them is renamed.** They get an outline, hover, completion, definition, references and rename of a parameter, a variable, a loop variable, a procedure or a function, but no code actions, and they are not formatted, because `sqlfmt` would change them. A name is not renamed where the file cannot prove what it means: a name in a text or in quotes, one that may be a column of a table, or a routine that a model, a macro or YAML calls. A broken one says what is wrong and what to write for a missing `;`, a body or block the text ends inside, a text that never ends and a `DELIMITER` that is not reached; other breaks keep the parser's own wording.
- **A loose `.sql` file reaches the server of its nearest project through the folder it is in.** A file inside a workspace folder has its server before it is opened: dbt S2 reads the sub-folders of the workspace folders, and of the folders on the way down to a project, when it finds the projects. A file outside every workspace folder, or in a folder created after that, restarts the project's server the first time one is opened in that folder (a few seconds on a small project, longer on a large one); while a run, a statement or a preview of that project goes on in the Results panel, the restart waits until it has ended. A project that was live is live again afterwards, on the same target, without a question, when its profile still connects to the host, port and user you said yes to; otherwise it stays offline and says why. Go Offline, Go Live or Restart Server while it restarts is what counts: after Go Offline it stays offline. Files of that folder opened later do not restart it again.
- **A run keeps at most 64 MiB of results and takes at most 100 statements.** It runs queries only, like every statement dbt S2 sends: `show`, `describe`, DDL and DML are refused as one statement is. The project of a loose file is chosen by its place, and there is no picker for another one.
- **One project per window** is the supported setup. A workspace with several `dbt_project.yml` files starts one server per project as you open its files; that works, at the cost of one server process and index per project.
- **Linux x86-64 only** for the server.
- **Second visits re-read the project.** On a large project (~2,000 models), the status bar reaches ready in a few seconds after opening, on first and later visits alike.
- **Types offline come from what the project declares.** A column copied from a source has a type only when the source's YAML gives its `data_type`; a computed one when SingleStore's result was measured for that function and those argument types. On large projects, roughly 30% of model columns typically have known types offline; *Sync Catalog from Warehouse* gives the rest their warehouse type. A card says "Type not known offline" rather than guess.
- **Where a file reads the environment, cards say less than they could.** There, a setting that is not written as a literal (one that a macro sets, too) shows as "not shown", and the lint rules that need it say nothing for that model; a model that comes from a package is treated the same way. Not caught: a value that a macro of the project puts into an error message it raises, and a setting passed through a `**dict` whose value equals the default.
- **A value from the environment is looked for, not followed everywhere.** Names are always shown (a relation, schema, database or alias, and `target.*`), wherever they come from. A setting that is not written as a literal is not shown when it contains the value of an environment variable the project reads (four characters or more), even where it did not come from that variable. When the project names a variable by a computed name, the variables looked for are those it names by a literal, those set in `.env` files and `dbtS2.env`, and those of your shell whose name contains PASS, PWD, TOKEN, SECRET, KEY, CREDENTIAL, AUTH or CERT; another variable set only in your shell is not. A value that a macro changes on its way (cut, joined, re-cased, hashed) and sets by a look-up dbt S2 does not follow can still show. The compiled SQL (*Open Compiled SQL*) and dbt's own log in dbt S2's cache folder hold what dbt wrote, values from the environment included, as a dbt run in the project would.
- **A table card shows no row count yet.** The warehouse's row count, after a sync, is not read in this version.
- **Loose `.sql` files in a folder with several projects** are not served: dbt S2 cannot tell which project they belong to. A project inside another project's folder gets its files from both servers.
- **Go to Symbol lists in VS Code's order.** dbt S2 sends the best matches first; the picker sorts them by its own score.
- **Another dbt extension answering F12 as well.** VS Code then shows a peek with both answers. To keep only dbt S2's in one workspace, disable the other extension there (Extensions view, the extension's gear menu, *Disable (Workspace)*), or keep both and set `"editor.gotoLocation.multipleDefinitions": "goto"` in the workspace settings to jump to the first answer without the peek.
- **A model file whose name holds `*`, `+`, `,` or `tag:` selects more than that model when run.** dbt reads those as selection syntax in `--select`; give the file another name.
- **The question before a build on another target reacts to `--target` and `-t` only.** A workspace setting that sends the build elsewhere in another way, for example `--profile`, is not asked about.

## Build, test and package

Building the Linux server binary and SingleStore driver, and running the VS Code end-to-end suite, uses Docker alongside Node.

```sh
scripts/build-server.sh   # release build of dbt-s2 in Debian bookworm (Rust 1.96),
                          # stripped to extension/server/bin/dbt-s2, smoke-tested in
                          # redhat/ubi10-minimal:10.2 (RUN_UBI_CHECK=0 skips;
                          # RUN_HOST_CHECK=1 opts into a host check)
scripts/build-driver.sh   # builds extension/server/lib/dbt/libadbc_driver_singlestore.so
                          # (and LICENSES.txt) in golang:1.26-bookworm from a shallow clone
                          # of the pinned singlestore-adbc-connector commit with
                          # scripts/driver-patches/*.patch applied
scripts/package.sh        # production bundles and extension/dbt-s2-linux-x64-<version>.vsix, with the
                          # server and the driver in it; --mode thin leaves both out (the Marketplace package)
scripts/e2e.sh            # the .vsix in a real VS Code under xvfb, in a container
```

A release is `scripts/release.sh <version>` once `extension/package.json`, `server/Cargo.toml` and `CHANGELOG.md` say that version. It builds the server and the driver, writes `dist/release/v<version>/` and `extension/binaries.json` (`scripts/release-assets.sh`), creates the GitHub release of `jimvekemans/dbt-s2` as a draft, checks that each asset downloads with its sha256, cuts the thin package and prints the commands that publish; it never publishes to the Marketplace itself. `.github/workflows/release.yml` does the same build on a runner and keeps the results as artifacts; it releases and publishes only for a `v*` tag, or a manual run with `publish`, when the secrets `VSCE_PAT` and `RELEASES_TOKEN` exist. `THIRD-PARTY-NOTICES.txt` is written by `scripts/third-party-notices.py` from `cargo metadata`; run it after `Cargo.lock` changes (the release checks that it is current).

`scripts/e2e.sh` downloads VS Code with `@vscode/test-electron`, loads the extension from the unpacked `.vsix`, and drives it from an extension-host script (`extension/e2e/suite.cjs`), taking a screenshot at each step. Scenarios: `mini` (the synthetic `mini_vault` project: F12, Shift+F12, hover, Trace Column, Lineage panel, impact report, compiled SQL, diagnostics, killing the server), `packages` (missing `dbt_packages`), `download` (the thin package installed into a fresh profile: a server whose checksum is wrong is refused, the right one is downloaded from a release folder served on 127.0.0.1 and used, a restart downloads nothing; it builds its own release folder and package), `editor` (two projects, rapid saves, renames, target switch, a git branch switch of 300 files), `lint` (the lints on a copy of `lint_vault`: the chunk lens, a warning with the places it refers to, the explanation, the chunk plan, the YAML findings, a rule switched off, a fix that clears the warning), `language` (Jinja SQL without `files.associations`), `typing` (errors while you type, fixes, scratch SQL), `completion` (the lists and signatures of `completions.md`), `reading` (colours in two themes, folds, selection, symbols, links, hints, the model graph and every card of `hovers.md`), `format` (`format.md` with stand-ins for `sqlfmt`), `rename` (renames and the other changes of the light bulb, on a copy of `rename_vault`), `style` (the *House style* lens, *Refactor File* and its report, the findings, `dbt_s2.yml`, *Show Rules*, *Create dbt_s2.yml*, *Turn off*), `live` and `running` (against a SingleStore: see `CONTRIBUTING.md`) and `corpus` (any project you name in `E2E_CORPUS`, mounted read-only, cold then warm: time to ready, symbol search, colours and hovers on its largest model, counts and times only). Results and screenshots go to `$E2E_REPORT_DIR/<scenario>/` (default `${XDG_CACHE_HOME:-~/.cache}/dbt-s2/reports/e2e/<scenario>/`).

Unit and integration tests:

```sh
cd server && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd extension && npm ci && npm run build && npx tsc --noEmit && npm test
server/scripts/breakit.sh   # command-line break-it runs on broken copies of mini_vault
```

Repository layout: `server/` is the Rust workspace (`bins/dbt-s2` and the `s2-*` crates), `extension/` the TypeScript client and the Lineage webview, `scripts/` the build, package and end-to-end scripts. See `CONTRIBUTING.md` in the repository for development setup, test loops, and release steps.

## Licence

dbt S2 is licensed under the [Apache License 2.0](https://github.com/jimvekemans/dbt-s2-vscode/blob/master/LICENSE.txt); the notices of the third-party components are in `THIRD-PARTY-NOTICES.txt`, inside the extension. It is an independent project, not affiliated with or endorsed by dbt Labs or SingleStore; dbt and SingleStore are trademarks of their respective owners.
