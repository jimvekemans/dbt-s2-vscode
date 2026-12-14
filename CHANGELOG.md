# Changelog

## 1.2.0

The editor title of a model, laid out as dbt Power User lays it out:

- **Four buttons beside the run menu**: *Preview Model* (the rows, **Ctrl+Enter**), *Run Model*, *Test Model* and *Open Compiled SQL* (**Ctrl+'**). Every entry of the run menu has an icon now, and the button shows the one you chose last. Scratch SQL keeps its own run menu and gets none of the new buttons.
- **Build with Options…**, in the run menu and the Command Palette, builds the model with what you tick: *Upstream* (`+model`), *Downstream* (`model+`) and *Full refresh* (`--full-refresh`, which rebuilds incremental models and seeds from scratch). While you tick, its title names the build (`Build with Downstream orders_incremental (full refresh)`) and its placeholder shows the exact command line; the boxes are ticked again next time in that workspace.
- **A full refresh adds `--full-refresh` last**, after `dbtS2.dbt.buildArgs`, unless they hold `--full-refresh` or `-f` already. *Show Runs* keeps it: the row's title ends in `(full refresh)`, and *Run Again* runs it with the flag again. A test with a full refresh is refused, since `dbt test` does not take the flag. A `dbt-runs.json` of an earlier version reads as before.
- The buttons show in every `.sql` file of the project that is not scratch SQL, so also in a macro file, where they answer `dbt S2: open a model of the project first.`
- The language server's `dbtS2/dbtCommand` takes an optional `refresh` (`normal` or `full`), and `dbtS2/dbtRunEnded` and the rows of Show Runs carry it.

## 1.1.0

What dbt Power User had and dbt S2 lacked, and sources:

- **A Documentation tab in the panel, where descriptions are written.** It follows the editor, for models and snapshots: the name, kind, materialization and tags, its description, and one row per column with the type, the description, its tests and a pill for its state (`described`, `listed`, `not in YAML`, `no longer returned`), with *Depends on* and *Used by* beside it and a count (`12 of 40 columns described`). You type a description in place; *Save 3 descriptions* (or **Ctrl+Enter**) writes only what changed into the model's properties file, by lines, and leaves the rest of the file as it stands. A model without an entry gets one, and the tab says where first (`Will be written to models/marts/customer_keys.yml, a new file`). A description written with Jinja (`{{ doc('x') }}`) is shown as dbt renders it and edited in the file; what dbt S2 cannot rewrite (columns in brackets, an anchor, an entry dbt reads and the tab's line reader does not see) is said, and nothing is saved there. In a properties file the tab shows the model whose entry holds the cursor. A filter and *Not described only* for wide models; a draft is kept per model while you look at another file. *dbt S2: Show Documentation* opens it. Every name and description of the project is shown as plain text.
- **Add Missing Sources and Add Source….** *Add Missing Sources* lists the `source()` calls no YAML declares and the tables a model names by hand that no node of the project writes, each with who reads it, and declares the ones you tick in a sources file, after VS Code's Refactor Preview; columns dbt S2 knows from the warehouse are written with them. The YAML is edited line by line, as it stands; brackets, an anchor, a file outside the model folders, a link out of the project and a table declared already are refused with the reason. It works while the project does not load because of an undeclared `source()`, and the project reads again once it is declared. After hand-written tables are declared, *Use source() in 3 models* rewrites the models that read them, as one preview. *Add Source…* declares one table, and the light bulb on a table dbt S2 does not know offers *Add raw.orders as a source…*.
- **Convert to dbt Model.** Writes every table a query names by hand as `ref()` or `source()` where the project has it: an edit you preview in a model, a new model file from scratch SQL (one `select`; its closing `;` goes). A place is written only when every render of the model still compiles to the same query; a place that does not hold is left and named with the reason, and the tables the project does not have are named with *Add as Sources…*. A source table read by its name is now a finding of its own, `not-a-source`, with the fix *Wrap in source()*.
- **Query bookmarks.** *Bookmark* beside *Open SQL* in the Results panel keeps the statement that was sent under a name; *Show Bookmarks* opens it as scratch SQL (so **Ctrl+Enter** sends it again through the read-only guard), copies, renames or deletes it. Bookmarks live in VS Code's workspace state, per project folder: 200 for a project, 256 KB of SQL each, nothing in the repository.
- **Clean Project, Generate dbt Docs, Open dbt Docs.** *Clean Project* runs `dbt clean` after a question that names the folders of `clean-targets`. *Open dbt Docs* starts `dbt docs serve` on `127.0.0.1` (the new setting `dbtS2.docs.port`, default 8580) and shows dbt's own site in an editor tab, offering *Generate dbt Docs* first when the target folder holds nothing to serve. While a docs server runs, *Open dbt Docs* shows that server, whatever the port setting says by then. They take the target, the profiles folder and the vars of every run, not `dbtS2.dbt.buildArgs`, and are not listed in *Show Runs*.
- **Copy Model Name** puts the name `ref()` takes on the clipboard, from the editor, its tab or the Explorer.
- **No AI.** None of this calls a language model, and nothing in dbt S2 writes from a prompt; a test now holds the manifest and the sources to that.
- **Fixed, in what the light bulb *Describe x in y.yml* writes:** a snapshot without an entry gets its entry under `snapshots:`, not `models:`; `models: []` is replaced and no second `models:` is written beside it; a file with Windows line ends keeps them in the lines that are added; a byte order mark no longer hides the file's first key.
- **For contributors: a Rust quality gate.** `server/scripts/quality-gate.sh` measures file and function length, complexity, nesting, parameters and a few house rules against a baseline taken from 1.0.0, and fails on what is new or grew; CI runs it first. See CONTRIBUTING.
- The language server answers seven new requests: `dbtS2/nodeOfFile`, `dbtS2/projectTask`, `dbtS2/missingSources`, `dbtS2/planSources`, `dbtS2/convertToModel`, `dbtS2/modelDocs` and `dbtS2/describe`. Like every request that plans a change, they write nothing: the editor makes the edit.

## 1.0.0

A getting-started tour:

- **A tour opens the first time dbt S2 starts.** It is a VS Code walkthrough, *Get started with dbt S2*, with six steps, each a title, one sentence, one button and one picture: what a model compiles to, a column's path to its source, *Refactor File*, the Modified tab, the rules of `dbt_s2.yml`, and where to read more (live mode and the `dbt-s2` command line are in the README, which the last step links). The buttons of the first three open a model beside the tour first, and none of them needs a warehouse; a step ticks off when you use it. It opens once per computer and not again after an update; *dbt S2: Get Started* opens it at any time, and the new setting `dbtS2.gettingStarted.openOnFirstStart` (user settings only, default true) keeps it from opening by itself.

The Modified tab:

- **A Modified tab in the panel lists what changed since a checkpoint, and runs it.** *Create Checkpoint* snapshots the working tree (untracked files too) as a commit under `refs/dbt-s2/checkpoints/`, without touching your branch, the real index, the stash or your files; the tab lists the models, snapshots, seeds, sources and singular tests that changed since it, or since the merge-base with your base branch (`dbtS2.modified.baseRef`), upstream first, with why (a pill each), the kind, the file, a dot and word for the last run of a model, and a play button on the row for that node. A changed sources file lists the tables whose lines changed; a macro change lists the macros that call it and the nodes whose template calls any of them (a lexical scan that also takes `default__x` and `<adapter>__x` for a change of `x`, which `adapter.dispatch('x')` calls).
- **One row of controls says what the button will do**: *Since*, *Mode* (*None*, *Defer*, *Clone*; a tooltip on each), *Run* (*Modified*, or *Chain* with how many nodes it adds) and the primary button, named for the verb and the count (*Build 5 modified*, *Build chain*) with the verb chooser attached. *Clone* clones the direct parents (`1+` each node, the node excluded; for *Chain* the names of its members, as dbt has no selector for the direct parents of an intersection), then runs. The exact command lines are in a drawer, closed until you open it with the button at the right of the toolbar, one block for the chosen *Run*, *Mode* and verb, numbered when there are two, with a copy button; the play button of a row says its own command in its tooltip. *Run*, *Mode*, the verb and the drawer are kept for the workspace. The manifest of the state folder is said once (`artifacts/manifest.json · 12 min ago`), with a warning when it is missing or older than the checkpoint, and a refusal is one line under the toolbar. *New checkpoint*, *Refresh* and *Delete checkpoint* are the icons of the view's title bar (delete only with a checkpoint chosen). Rows that will not be built are dimmed and say so; a template shows as `SQL`. Each state without rows (no project, no git, no checkpoint, nothing changed, indexing, a git failure) has an icon, one sentence and one button.
- **Looking at what changed writes nothing into the repository**, `.git/objects` included; *Create Checkpoint* writes its objects, which stay until you delete the checkpoint and `git gc` runs. A file that cannot be read and a nested repository without a commit are left out of the snapshot. Checkpoints are named to the second, and two made at once keep their own names. A git failure shows git's message in the tab (it no longer waits, and no longer raises a message at each save); *not in a git repository* is said only for that. A path with a space keeps its row and its changed lines, and `diff.relative` in your git configuration no longer empties the list.
- New settings `dbtS2.state.path` and `dbtS2.modified.baseRef`; new commands *Create Checkpoint*, *Delete Checkpoint*, *Refresh Modified*, *Change State Folder* and *Run All Modified*. The language server answers two new requests, `dbtS2/modifiedNodes` and `dbtS2/modifiedCommand`. They name only files inside the project: an absolute path or `..` is refused, and a file is read only when it is a regular file inside the project, up to 4 MB.

The house style, with options, six new rules, packs and rules of your own:

- **Options on the rules.** `not-equal`, `alias-as`, `join-type`, `cast-operator`, `coalesce`, `union-distinct`, `qualify-columns`, `imports-first` and `final-cte` take options under `style:` (`not_equal`, `alias_as`, `join_type`, `cast_style`, `coalesce`, `union_distinct`, `qualify_columns`, `final_cte_when`, `imports.order`, `imports.cte_names`, `imports.materialize_off`), each with a default that is what 0.10.0 did; `style.sql_case` and `style.layout` set the case and the layout of what rules write. Every `style:` key is a `dbtS2.style.*` setting too (`dbtS2.style.notEqual`, `aliasAs`, `joinType`, `outerJoin`, `castStyle`, `coalesce`, `unionDistinct`, `orderDirection`, `countStar`, `elseNull`, `qualifyColumns`, `finalCteWhen`, `sqlCase`, `layout`, `functionRenames`, `typeRenames`, `customRules`, `extends`).
- **Six new rules.** `outer-join`, `redundant-else-null` and `is-null-operator` are on; `order-direction`, `count-star` and `keyword-case` are off until `rules:`, a pack or `style.sql_case.keywords` names them, so a project that sets nothing sees what it saw before. `is-null-operator` finds `= null` and `!= null`, which are never true, and offers `is null`. `union-distinct: fix` is now accepted once `style.union_distinct` is set; it writes `union all`, which keeps the duplicate rows `union` removed, and no proof covers that.
- **`extends:` starts a file from a pack**: a preset (`singlestore`, `dbt-labs`, `ansi-sql`, `minimal`) or a relative `.yml` file inside the repository (at most 8 deep, 16 files and 32 entries in a list, no cycle, no absolute path, `~` or URL; each file 256 KB and 64 levels). `dbtS2.style.extends` in your user settings may also name an absolute path. A change of an extended file is in force on save, also for a file outside the project folder. *Show Rules* and `dbt-s2 rules` list the packs in force.
- **Rules of your own, without code.** `style.custom_rules` matches a SQL expression (`$x`, `$...rest`, `$_`, with `where:` guards) and writes SQL or one `{{ macro(...) }}` call in its place, or only finds; in a macro call a capture becomes a quoted string of its text. `function_renames` and `type_renames` are shorthand for such rules (a rename without `arity` matches any number of arguments). Each rewrite is proven on the tree, by the columns and, live, by the types, and *Refactor File* reports them under `By project-defined rules`. A rule that cannot be proven finds without changing anything. They appear in the light bulb, *Explain Rule*, *Turn off*, *Show Rules*, `dbt-s2 rules` and `dbt-s2 style`, and `meta: {dbt_s2: {allow: [...]}}` leaves a model out. A bad pattern or entry is a warning on its own line and the rest of the file applies. At most 256 rules, patterns of at most 2,000 bytes, 16 variables and 64 levels.
- **`dbt-s2` JSON**: `rules` has `extends` and `custom_rules` (with `named_by`, the place that said the rule's state, and `defined_in`, the place that defines it) and the new values; `style` has `changed_by_project_rules` for each model and `places_by_project_rules` in the totals; `style --out` adds `write_failures`.

What behaves differently from 0.10.0:

- **A `dbt_s2.yml` or extended file with a YAML anchor or alias (`&name`, `*name`) is not read at all**: one problem on its line, and none of it applies. A file whose aliases copy a large anchor many times used to be parsed, and could take gigabytes.
- **A link is followed only inside the repository.** `dbt_s2.yml` (and its three other names), the name read from `dbt_project.yml` and `.vscode/settings.json` are read only when the path, link by link, ends inside the repository (the nearest folder above the project that holds `.git`, else the project's folder) in a regular file; a link that leads out is one problem on line 1 (an error for `settings.json`). Before, only an `extends:` entry was bounded. `.vscode/settings.json` is read to 2 MB.
- **An entry of `extends:` is read as written** (a name of more than 120 characters, or with two spaces, is found); more than 32 entries say so; a link is watched where it stands as well as where it leads; and `a:b.yml` is a relative name, no longer refused as absolute.
- **Lists of the project file stop at 200 entries**, with a problem that says so. A text from a project (a reason, a summary, a `where` key) is shown as one plain line, with the characters that change how text reads (a right-to-left mark, for one) taken out.
- ***Turn off* is refused while the open `dbt_s2.yml` has changes you have not saved** (the server and the extension both refuse, with "has changes that are not saved"). It writes only under `rules:`, where it used to match a `style:` value named like the rule, and it keeps a byte order mark and the file's line ends. The light bulb on a finding in the Problems panel changes the project of the finding's file, not of the active editor.
- ***Refactor File* writes casts that stand in each other all in one run**, each counted once (it counted one more than it wrote). *Fix all* of a rule to decide that the project did not decide with `fix` is refused: each place is yours to decide. A model whose every line ends in `\r\n` gets `\r\n` from the rules. `join-using` names and fixes the right join when selects are nested. A chain of more than 200 `select *` CTEs one after another is refused (or answered as unknown) where it overflowed the stack.
- **A model that holds the words the proof writes its holes with (`__s2ph_` and a number) is not matched by rules of your own**, and a replacement that holds them is refused; it used to loop until memory ran out.
- **A rule of your own that writes its capture many times into itself is left with the reason** where the proof or the text would grow past 50,000 nodes plus 20 per node of the model, or a round past 4 times the model's length: it used to take all the memory. A project defines at most 256 rules, and a failed place among many costs a few proofs, not one for each.
- **The summaries in *Show Rules* and in the file *Create dbt_s2.yml* writes follow the option in force** (`not-equal` says `<>` is written when `not_equal: "<>"`). *Explain Rule* of `union-distinct` and of a rule of your own that writes a macro call says what the proof does not cover. The line diff of a preview keeps changes far apart as separate hunks beyond 4,000 lines. *Create dbt_s2.yml* quotes names that YAML would read as something else.
- **`dbt-s2 style --out` writes each file whole or not at all**, from the text each model was proven on (a model saved while the run went on was written as a text no proof had seen). A model that cannot be written is listed on standard error and in `write_failures`, the others are written, the report is printed, and the exit code is 1 (it used to stop at the first failure with nothing on standard output). `rename` and `format` write atomically too; a write that fails leaves the old file.
- **`dbt-s2 --format json` is refused (exit 2, with the commands that have JSON named) by every command that writes no JSON**; it used to be ignored. With it, standard output is one JSON object when a command has a report and empty when it has none. `rules`, `lint` and `style` give `problems` in one shape (`place`, `file`, `line`, `column`, `message`), and a problem of an extended file is that file's. A control character, or one that reorders text, in what a command prints from a repository is a space on the terminal. A crash of a command ends with exit code 1 and a line, not 101.
- **Running dbt**: the problems and lens of a run follow `target-path` of `dbt_project.yml` (the flag and `DBT_TARGET_PATH` win); a file that changed on disk without a save (a checkout, another editor) marks the lens ` · changed since` and clears its problems, as a save does; Build, Run and Test on a file that is no `.sql` is refused while the project is read.
- **Reading a project follows links only inside it**: the walk stops at 32 folder levels, reads regular files of at most 4 MB, and no longer follows a loop of links or opens a pipe named like a SQL file. More environment variables are treated as secrets (names with `PW`, `DSN`, `DATABASE_URL`, `PRIVATE`, `SALT`, `SIGNATURE`, `COOKIE` or `BEARER`, with `PASS`, `TOKEN`, `KEY` and the others), and a variable that is not Unicode no longer stops the engine.
- **Downloads are stricter**: an https address cannot send the request on to plain `http` (a local `http` address is still allowed when you name it), and a compressed stream longer than twice the file and 64 KiB is refused as too long. The Query Plan and Modified webviews open only the places and files they were given.

Fixes:

- **A procedure with `SELECT IF(a, 1, 2)` and a missing `END`** names the `BEGIN` that is not closed (the `IF(` was taken for a block), and renaming in a procedure of 6,000 statements takes a fraction of a second instead of seconds.
- **The Modified tab names the right source tables** of a sources file, and a nameless entry no longer moves the ones after it.
- **Go to Definition on a variable or a parameter** no longer reads every `.sql` file of the workspace first.
- **A rename through a chain of `select *`** no longer takes time that doubles with each link (22 links took 6.6 s).
- **The light bulb offers *Turn off* once** for the rules of a file, not once for each finding of the same rule.
- **The summary of `type-names`** (in *Show Rules*, `dbt-s2 rules`, the settings and the schema) says what the rule does: `dec` and `real` in a cast, and `fixed` and `numeric` after `:>`; SingleStore refuses `fixed` and `numeric` in a cast, where the rule leaves them.

Documentation:

- The README has a section on rules of your own (the placeholders, the guards, what is refused and why, how a rule is proven), the packs and `extends:` with their boundary, a table of every option with its setting and default, a table of every command, a reference for every `dbt-s2` command and option, one section of limits, and a tour of 21 screenshots. `CONTRIBUTING.md` says where screenshots live and which tests keep the manifest, the schema and the package in step.

## 0.10.0

Packaging and driver lookup:

- Removed the hardcoded `/usr/local/lib/dbt` SingleStore driver fallback; configure custom drivers explicitly with `dbtS2.live.driverPath` or `--driver`.
- Removed throwaway spike crates and host-coupled assumptions from build, test, and E2E scripts.

Running a whole SQL file, one statement after another:

- **Shift+Enter in a scratch SQL file runs the selection, or the whole file when only the caret is there, one statement after another** (also *Run Selection or File* in the run button's menu and the Command Palette); in an open suggestion list Shift+Enter keeps its meaning. The Results panel shows a summary line (`4 succeeded · 1 failed · 1 not sent`) and a strip with one entry per statement (rows, failed, cancelled, not sent, not run, running, waiting); a click, or Enter or Space, opens a statement's rows or message and shows the statement in the editor. A selection of only white space or a comment, or one the file no longer holds, runs nothing and says why. *Rerun* and the *Rows* selector of a run of a selection are disabled once the file changed.
- **A run stops at Cancel, a lost connection or 64 MiB of results** (the statement whose rows stop there says `This run holds 64 MiB of results`); a statement the guard or SingleStore refuses does not stop it; a file or selection of more than 100 statements runs nothing. Cancel stops the statement that runs and the ones after it.
- **Every `.sql` file that is no file of a dbt project is scratch SQL of its nearest project**: among several projects in a folder, and outside the workspace folders too. A file inside a workspace folder has its server before it is opened; a file outside them restarts its project's server once, after any run of that project in the Results panel has ended, and a project that was live is live again afterwards without a question, where you said yes to, unless you went offline, went live or restarted the server meanwhile.
- **Go offline is no longer ignored while dbt S2 is going live**: the project goes offline once the connection it was making is up.

Refactor File writes a model in the house style, each change proven first:

- **Refactor File** (*dbt S2: Refactor File*, from the *House style* lens, the editor's context menu, the Command Palette or the light bulb) shows VS Code's Refactor Preview with the file before and after, writes nothing before *Apply*, and one undo takes it back. A message says what was done, `Refactored customer_orders.sql: 18 changes by 10 rules. It returns the same 6 columns from the same inputs. 1 thing is left for you to decide (Problems).`; *Show Report* lists what changed per rule, what was left and why, and what is yours to decide. *dbt S2: Explain Rule* says what a rule does and when it leaves a place.
- **It changes the shape of a model.** `imports-first` reads every `ref` and `source` in an import at the top (one CTE per input, or entries of the project's import macro), `subquery-to-cte` turns a subquery in `from` or `join` into a CTE named as its alias, `final-cte` ends the model in `select * from final`, and `qualify-columns` puts its input's name before a column of a select of several inputs. Each of the four is proven on the tree first (the compiled SQL after the step, with what it introduced undone, must be the query it was), then the model is read again and must return the same columns, in the same order, from the same inputs. A step that would lose a `where`, a `distinct` or a `limit`, or change a join, is not made. A place that a macro or a Jinja block writes, or that cannot be proven, is left and named in the report.
- **The text it writes follows the file**: the case of its SQL words, its indent unit, leading or trailing commas between CTEs. A block that moves keeps its layout.
- **The project's import macro**: with `imports.style: macro` in `dbt_s2.yml`, the imports are one call of your macro (`imports.macro`, laid out by `imports.call`, an entry written by `imports.entries.ref` and `imports.entries.source`). A call that is there gets the new entries in its own layout, and an import CTE written by hand becomes an entry of the call, its name kept as the alias of its reads. A call of another shape, a CTE with a comment or another option of its `select`, or Jinja in it stays, with the reason. The CTEs of your macro may carry `with (materialize = off)`.
- **Wording rules** (`not-equal`, `alias-as`, `join-type`, `cast-operator`, `coalesce`, `function-names`, `type-names`, `comment-remove`) write one of two spellings of the same thing in the other, each proven on the tree. `case-over-if` writes `if(c, a, b)` as `case`, and `case-over-decode` writes `decode(x, s1, r1, …)` as `case x when s1 then r1 … end` when every search value is a literal other than NULL; they change a model only when the type of the result is known to stay. Every step that rewrites an expression is proven on the tree first, so swapped results, a lost argument or another join condition are caught.
- **The cast rule depends on the warehouse's conversion level.** `cast(x as t)` is written `x :> t` for `date` and `datetime` only from conversion level 7.0 (`time`: 8.0), and for a value whose type dbt S2 knows and that is no decimal with a fraction, float, double or bit; `cast(x as char(n))` is written `x :> varchar(n)` when the type of `x` is known and is no float or double. Before dbt S2 has read the level (the editor reads it when it is live and keeps it with the warehouse columns; *Show Status* says `The warehouse converts at level 8.0.`), a cast to a date or a time is left, with the sentence to go live once. Every other cast `:>` would change is `cast-function`'s: a finding that says what differs for its type.
- **Rules to decide** only find, and the light bulb offers the one-edit fix with a title that says what changes in meaning: `cast-function`, `length-bytes`, `pipes-concat`, `join-using`, `comma-join`, `union-distinct`, `avoid-function`. A project may set `fix` on one that has one fix (see the rules of a project); Refactor File then makes that fix as a step of its own, proven, and its report lists it apart with the case in which it changes what the model returns. `comma-join` offers `cross join`, and makes it, only where the rows stay: before a right, full or natural join, or a join with `using`, the finding says why and has no fix.
- **Types on SingleStore**: when dbt S2 is live, Refactor File asks SingleStore for the types of the model's columns before and after, and a step that changes one is not made; the report says what was checked, or that dbt S2 is offline.
- **No crash and no stall on a hostile model**: a `select *` CTE that reads another one, or an expression of thousands of operands (a `||` chain, a `concat` or a `using` of more than 200 parts is left). A place that fails its own proof while the others of its rule are made is named in the report with its reason.
- `relation-to-ref` is not part of this release: its id is gone from the rules and from `dbtS2.lint.disabledRules`.

The rules of a project:

- **Every check and every style rule has one state**: `on`, `off` or, for a rule to decide that has one fix, `fix`. It is set under `rules:` in `dbt_s2.yml` next to `dbt_project.yml` (`dbt_s2.yaml`, `dbt-s2.yml` and `dbt-s2.yaml` are read as well), or in the setting `dbtS2.rules`, a rule's id to its state. The most specific place that names a rule wins: built in, your user settings, `dbt_s2.yml`, the workspace's settings, a folder's settings, then `--skip` and `--only` on the command line. Nothing is merged inside a value: `imports` and each list are taken whole from one place.
- **The values of the house style** are `style:` in `dbt_s2.yml` (`final_cte`, `imports`, `remove_comments_starting_with`, `avoid_functions`) or the settings `dbtS2.style.finalCte`, `dbtS2.style.imports`, `dbtS2.style.removeCommentsStartingWith` and `dbtS2.style.avoidFunctions`; `dbtS2.style.enabled` turns the findings and the lens off. `dbtS2.lint.disabledRules` is deprecated and still read: every rule in it is off at its scope unless `dbtS2.rules` of the same scope names it.
- **A change is in force within two seconds, without a restart**, in the file or in the settings.
- **A mistake in `dbt_s2.yml` is a problem on its own line** with what is allowed and the nearest name, and the rest of the file applies. `style.off` and `style.decided` are problems too, and say how the same is written under `rules:`. A file over 256 KB or nested more than 64 levels in one line is not read, and no more than 100 problems are listed.
- **New commands**: *dbt S2: Show Rules* opens a document that lists every rule with its state and the place that named it, what a less specific place said, the values and the problems; *dbt S2: Create dbt_s2.yml* writes the file with every rule and value as it is in force now, and never overwrites one that is there. The light bulb on a finding offers *Turn off <rule> for this project (dbt_s2.yml)* and *Turn off <rule> in this workspace's settings*; Explain Rule ends with the rule's state and the place that named it. A setting that a more specific place overrules is said once, with *Show Rules*.
- **A JSON schema of `dbt_s2.yml`** is offered to YAML tooling for its four names.

`dbt-s2 style` and `dbt-s2 rules`:

- **`dbt-s2 style --project <dir>`** prints for each model what Refactor File would change (places per rule), what it would leave and why, and what is yours to decide, then totals. `--format json` is for scripts, `--check` exits 1 when a model would change, `--threads` sets how many models are read at once, and `--out <dir>` writes the text Refactor File would leave for each model that changes to a folder outside the project (a folder inside it, also through `..` or a link, is refused before anything is read). It connects to nothing: how the warehouse converts values comes from the columns kept by `dbt-s2 sync` or the editor (`--warehouse-columns kept`, the default); without them a cast to a date or a time is left to you.
- **`dbt-s2 lint` and `dbt-s2 style` read the rules as the editor does**, except your user settings: `dbt_s2.yml` and the six rule settings of `.vscode/settings.json` (`--settings <file|none>` names another file or none). Their first line says which places were read, `Rules: built in, dbt_s2.yml` (`rules_from` in JSON); the problems of the file and the settings follow it, and never change the exit code. A settings file that cannot be read stops the command, exit 1, with its name and line. `dbt-s2 diagnose` leaves out the checks the project turns off.
- **`dbt-s2 rules --project <dir>`** prints every rule with its state and the place that named it, the values and the problems (`--format json`, `--settings <file|none>`), so a terminal and the editor name the same state and the same place.

## 0.9.5

*Go offline* ends dbt S2's sessions on the warehouse:

- **After *Go offline*, no session of dbt S2 is left on the warehouse.** Until now its connections stayed open there, idle, until the window was closed or reloaded, and each *Go live* opened new ones (the known problem named under 0.9.4). The same goes for the connection to a target a scratch file ran on, and for a session dbt S2 closes after ten idle minutes.
- **The SingleStore driver that comes with dbt S2 is built with one change: it keeps no idle connections.** The library the driver is built on handed a released connection back to a pool that kept it open, and never closed the pool. The change is `scripts/driver-patches/0001-keep-no-idle-connections.patch`, and its text is in the driver's `LICENSES.txt`. It costs one more connection handshake when a session opens and when a statement is cancelled. A driver you name in `dbtS2.live.driverPath` is used as it is and keeps the old behaviour (0.10.0 stopped looking in `/usr/local/lib/dbt`).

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
