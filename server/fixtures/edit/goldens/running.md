# Running dbt: the command, what a run leaves on the model, the list of runs

Golden texts for running dbt from the editor (L4). The project is
`server/fixtures/edit/running/shop`: the `live_shop` models with a `generate_alias_name` macro
that names every relation `l4probe__<model>`, a test of `severity: warn`, and `slow_table`, a
table that takes 15 seconds. Each folder beside it (`built`, `refused`, `test_warned`, …) holds
the `run_results.json` and the `manifest.json` (cut down to the project's own nodes) that dbt
2.0.11, the fork, wrote for one run against SingleStore 10.10. Their names say what
happened.

The rules, in the order they decide a doubtful case:

1. **dbt S2 never builds through its own connection.** A command line is composed, shown, and
   run by your own `dbt` as a VS Code task, in a terminal you can read and stop. The statement
   log of dbt S2 stays reads only.
2. **What a run did is read from dbt's own files**, `run_results.json` and `manifest.json` in
   the target folder of that run, and only when the results file is that run's: written
   between its start and its end (`generated_at`), by the command that was started
   (`args.which`). A file of another run, of another command or of an earlier day counts as
   no file. A run that left no such file stopped before any model ran; one that exited with
   130 was stopped; one that exited with 0 and whose file holds no results had nothing to do.
3. **One run at a time per project.** A second is refused, not queued.
4. **What a lens or a problem says, dbt said.** Status, time and message come from the results
   file; dbt S2 adds the place and nothing else.
5. **A run's outcome stays until a newer run that includes the model, or a save of the model's
   file.** After a save the lens keeps its text and adds ` · changed since`; the problems of
   that file are cleared.

## commands

Seven commands, in the editor title's run menu of a model and in the Command Palette as
`dbt S2: …`, for the model of the active file (`models/staging/stg_orders.sql`):

```
Build Model              dbt build --select stg_orders
Build with Upstream      dbt build --select +stg_orders
Build with Downstream    dbt build --select stg_orders+
Build with Both          dbt build --select +stg_orders+
Run Model                dbt run --select stg_orders
Test Model               dbt test --select stg_orders
Build Project            dbt build
```

And *Show Runs*. Above the first line of a model, one lens: `Build` (it runs *Build Model*);
after a run the outcome stands beside it (section "on the model").

*Build with Options…*, in the same run menu, builds the model with what you tick: the models
it reads, the models that read it, and a full refresh, which rebuilds incremental models and
seeds from scratch. The neighbours choose one of the four build commands above; a full
refresh adds `--full-refresh` last, after `dbtS2.dbt.buildArgs`, unless they hold
`--full-refresh` or `-f` already, and the title says so:

```
Build Model stg_orders (full refresh)               dbt build --select stg_orders --full-refresh
Build with Downstream stg_orders (full refresh)     dbt build --select stg_orders+ --full-refresh
```

*Run Model* takes it too (`dbt run --select stg_orders --full-refresh`). *Test Model* does
not, since `dbt test` has no such flag:

```
dbt S2 cannot run Test Model with a full refresh: dbt test does not take --full-refresh.
```

*Show Runs* keeps it: the row's title ends in `(full refresh)`, its detail line in
`--full-refresh`, and *Run Again* runs it with the flag again.

On a file that is no model, snapshot or seed of the project (a macro, a singular test, an
analysis, a YAML file) the six model commands answer `dbt S2: open a model of the project first.`
A model whose name starts with `-` is refused, since dbt would read it as a flag:
`dbt S2 cannot run dbt on a model named -x: dbt would read the name as a flag.`

## project commands

Four commands that build nothing, in the Command Palette as `dbt S2: …`, for the project of
the active file. With `dbtS2.docs.port` and the `dbtS2.cleanup.*` settings at their defaults:

```
Clean Project            dbt clean
Generate dbt Docs        dbt docs generate
Open dbt Docs            dbt docs serve --host 127.0.0.1 --port 8580 --no-open
Clean Up Warehouse       dbt run-operation cleanup_user_models --args '{keep_younger_than_days: 7}'
```

They take the settings dbt S2 reads the project with and nothing of `dbtS2.dbt.buildArgs`,
which is for the runs that build. With `dbtS2.target: run`, `dbtS2.profilesDir: profiles`,
`dbtS2.vars: {run_date: 2024-01-01}`:

```
dbt docs generate --target run --profiles-dir profiles --vars '{run_date: 2024-01-01}'
```

Before *Clean Project*, one question, with the buttons `Clean Project` and `Cancel`. It names
the folders `clean-targets` of `dbt_project.yml` lists, as a block or in brackets:

```
Delete the folders target and dbt_packages of shop?
```

One folder, and more than four:

```
Delete the folder target of shop?
Delete the folders a, b, c, d and 2 more of shop?
```

When the project file names none, or names them with Jinja:

```
Run dbt clean on shop? dbt S2 reads no folder names under clean-targets of dbt_project.yml, so dbt decides what it deletes.
```

*Clean Project* and *Generate dbt Docs* run as the other commands do, in a terminal, one run
of a project at a time; they leave no results to read, so they are not in *Show Runs*. A
failure is said:

```
Clean Project failed: dbt ended with exit code 1. Its output is in the terminal.
```

A *Generate dbt Docs* that ends well says `The docs of shop are generated.`, with the button
`Open dbt Docs`.

*Open dbt Docs* starts `dbt docs serve` once per project and window and shows
`http://127.0.0.1:8580/` in an editor tab (through the editor's port forwarding in a dev
container or a remote window). The server stays in its terminal until you end it there. When
the target folder holds no docs yet, it offers `Generate dbt Docs` first. When something
answers at the address that this window did not start, it says so and offers `Open It`; a
server that ends or stays silent for 15 seconds is said, with the terminal as the place to
look.

## warehouse cleanup

*Clean Up Warehouse* runs a macro of the project with dbt, which drops the tables and views you
built; dbt S2's own connection drops nothing. The macro is `dbtS2.cleanup.macro`
(`cleanup_user_models`), and it gets one argument, the grace period of
`dbtS2.cleanup.graceDays` (7) as `keep_younger_than_days`. Its other parameters keep their
defaults. With `dbtS2.cleanup.macro: drop_my_tables`, `dbtS2.cleanup.graceDays: 0` and the
settings of the section above:

```
dbt run-operation drop_my_tables --args '{keep_younger_than_days: 0}' --target run --profiles-dir profiles --vars '{run_date: 2024-01-01}'
```

Before it runs, one question with the buttons `Run Cleanup` and `Cancel`, and a line under it.
The target is found as for *Build Project*:

```
Run cleanup_user_models of shop on target dev?
It is the macro of the project that drops the tables and views you built. dbt S2 passes it keep_younger_than_days: 7, so what was built in the last 7 days stays. dbt runs it with the rights of your profile; dbt S2 cannot list what it drops before it runs, and the terminal shows each one.
```

With no target found, and one day; with no day at all:

```
Run cleanup_user_models of shop on the default target of the profile?
so what was built in the last day stays
Run cleanup_user_models of shop on target dev?
so nothing stays for being recent
```

What is said instead of running: the macro is not there (said when no file can be offered),
it takes no `keep_younger_than_days`, the project is not read yet, the setting is no plain name:

```
shop defines no macro cleanup_user_models. Clean Up Warehouse runs that macro of the project with dbt; dbtS2.cleanup.macro names another.
cleanup_user_models of shop takes no keep_younger_than_days, so dbt S2 cannot pass it the grace period of dbtS2.cleanup.graceDays.
dbt S2 is still reading shop. Run Clean Up Warehouse again once it is read.
dbtS2.cleanup.macro holds no macro name: letters, digits and _, not starting with a digit.
```

A project that has no such macro is offered one, `Create Macro` and `Cancel`, in
`<the first folder of macro-paths>/utils/<macro>.sql`. dbt S2 writes it only where no file is,
opens it, and runs nothing: you read it, then run *Clean Up Warehouse* again. It drops the
tables and views that the session's account created and whose name starts with the target's
schema and `_` (where the schema is not empty, `none`, `null` or the database), in the target's
database and every database the project builds in, created more than `keep_younger_than_days`
days ago; `dry_run: true` only lists them.

## the command line

After the command and the selection come the settings dbt S2 reads the project with, then
`dbtS2.dbt.buildArgs`; each flag once, and a flag of `dbtS2.dbt.buildArgs` wins over the same
flag of dbt S2's. The program is `dbtS2.dbt.path`, else `dbt` on the `PATH`: a value without a
`/` (`dbtf`) is a program name, found on the `PATH`; a value with one is a path, from the
workspace folder when it is relative. With
`dbtS2.target: run`, `dbtS2.profilesDir: profiles`, `dbtS2.vars: {run_date: 2024-01-01}`:

```
dbt build --select stg_orders --target run --profiles-dir profiles --vars '{run_date: 2024-01-01}'
```

With `dbtS2.dbt.buildArgs: ["--defer", "--state", "prod-artifacts", "--target", "dev"]` as well:

```
dbt build --select stg_orders --profiles-dir profiles --vars '{run_date: 2024-01-01}' --defer --state prod-artifacts --target dev
```

Each argument goes to the task on its own and is quoted strongly; shown, an argument that holds
anything but letters, digits and `-_./+:=@,` is in single quotes. The environment of the task is
the one dbt S2 reads the project with (`dbtS2.env`, `dbtS2.envFile`, the `.env` files); it is
never part of the command line or of any text. The command line is shown with `dbt` as its
program whatever `dbtS2.dbt.path` names, and a selection in `dbtS2.dbt.buildArgs` (`--select`,
`-s`, `--models`, `-m`, `--selector`, each with its value) is dropped: the selection belongs to
the command. A short flag may carry its value attached: `-tdev` is `--target dev`.

Before *Build Project*, and only then, one question:

```
Build every model of live_shop with target default?
```

with the buttons `Build Project` and `Cancel`. The target it names is the one the build will
use: the `--target` of the command line, else `DBT_TARGET` of the task's environment, else the
default target of the profile, read where dbt reads it (`--profiles-dir`, `DBT_PROFILES_DIR`,
the project folder, `~/.dbt`).

One more question comes first, before any command of a folder (*Run Again* included), when the
value of `dbtS2.dbt.buildArgs` that applies comes from the workspace (the workspace folder's,
else the workspace's; never your user settings) and names a target (`--target x`,
`--target=x`, `-t x`, `-tx`; the last one wins). A cloned repository could otherwise send
every run to a target of its choosing:

```
The settings of this workspace add --target prod to every dbt command that dbt S2 starts. Run dbt with target prod?
button: Run with target prod
```

It is modal and has that one button. Declined or closed, nothing runs and nothing more is said.
Accepted, it is remembered for that workspace folder and that target, in the workspace's state
and never in a setting or the repository; another target asks again. *Build Project* asks its
own question after it.

## a name dbt reads as a selection

dbt reads what follows `--select` as a selection, not as a name: `*`, `?` and `[` match other
names, `tag:x` is a tag, a leading `@` and a `+` reach other models, `,` joins two selections and
a space ends one. A model whose name holds one of them is selected the one way dbt reads exactly
that name, which `dbt ls --select` of dbt 2.0.11 showed for each line (`fqn:` makes dbt read the
rest as a name; a character in `[ ]` stands for itself). Left of the arrow the model, right of it
the value after `--select` (with `+` before it or after it for the upstream and downstream
commands):

```
stg_orders  ->  stg_orders
stg_*       ->  stg_[*]
stg_?       ->  stg_[?]
a[b]        ->  a[[]b]
[x]         ->  [[]x]
tag:x       ->  fqn:tag:x
@x          ->  fqn:@x
x.sql       ->  fqn:x.sql
```

For the rest dbt has no selector that names only the model, so no command is composed and the
editor says why. A space (dbt does not accept one in a name):

```
dbt S2 cannot run dbt on a model named my model: dbt does not accept a space in a name. Rename the model.
```

A comma:

```
dbt S2 cannot run dbt on a model named a,b: dbt would read the comma as a join of two selections, and has no selector that names only this model. Rename the model, or use Build Project.
```

A `+`:

```
dbt S2 cannot run dbt on a model named +stg_orders: dbt would read the + as a request for the models before or after it, and has no selector that names only this model. Rename the model, or use Build Project.
```

## on the model

The lens beside `Build`, for each model the run included, then ` · ` and the time of day the
run ended (local, `HH:MM`). Times are the model's `execution_time`, one decimal (`under 0.1 s`
below that); from a minute on `1 min 4 s`.

`built` (`dbt run --select stg_orders`), `stg_orders`:

```
built in under 0.1 s · 14:02
```

`refused` (`dbt run --select broken_orders after_broken`), `broken_orders`, then `after_broken`:

```
failed · 14:02
skipped: broken_orders failed · 14:02
```

`failed after 2.1 s` from a time of 0.1 s on; below that `failed` alone.

`build_test_failed` (`dbt build --select stg_orders broken_orders after_broken`): a test of
`stg_orders` failed, so dbt skipped what reads it. `stg_orders`, `broken_orders`, `after_broken`:

```
built in under 0.1 s, 1 of 2 tests failed · 14:02
skipped: a test of stg_orders failed · 14:02
skipped: a test of stg_orders failed · 14:02
```

`test_warned` (`dbt test --select stg_orders`), `stg_orders`:

```
1 of 3 tests passed, 1 failed, 1 warned · 14:02
```

With every test passed: `3 tests passed · 14:02`. A model dbt gave `warn`:
`built with a warning · 14:02`. A model dbt reused (`reused`): `not rebuilt: nothing changed · 14:02`.

`built_again`: a second run with nothing changed is plain `success` in dbt 2.0.11, so the lens
says `built in under 0.1 s · 14:03` again; only a run that reuses (with `--state`) gives
`not rebuilt: nothing changed`.

After a save of `stg_orders.sql`:

```
built in under 0.1 s · 14:02 · changed since
```

## problems

Two codes, in the Problems panel and on the file, with `dbt` as their source.

`build-failed`, severity `error`, on the place dbt's error names in the template (the locator of
"check on save" finds the name SingleStore refused), else on line 1. `refused`,
`models/marts/broken_orders.sql`, place `1:18-1:32`:

```
dbt run failed here: Unknown column 'no_such_column' in 'field list' (SingleStore error 1054).
```

`render_error`: `models/marts/jinja_broken.sql` was `select {{ no_such_macro() }}`; dbt names
the place itself, `1:8`:

```
dbt build failed here: Jinja macro or function `no_such_macro` is unknown.
```

`test-failed`, on the line of the test in the model's YAML file (`manifest.json` gives the test's
file, its column and the model it belongs to), severity `error` for `fail` and `warning` for
`warn`. `test_warned`, `models/staging/stg_orders.yml`, place `16:13-16:19` and `9:13-9:28`:

```
unique on customer_id failed: 50000 rows, configured to fail if != 0.
accepted_values on order_id warned: 399998 rows, configured to warn if != 0.
```

A failed unit test is placed like a failed test, on the `- name:` line of the unit test. A
failed test that `manifest.json` does not know (the file is missing, or older than the test) is
counted all the same and placed on `dbt_project.yml`, `1:1`, under the name dbt gave it:
`unique_stg_orders_customer_id failed: 50000 rows, configured to fail if != 0.`

A problem goes when a newer run includes its model, or when its file is saved.

## when a run ends

The run's terminal stays open with dbt's own output. dbt S2 adds at most one message, and none
when every model built and every test passed.

Some models failed (`refused`):

```
dbt run: 1 model failed, 1 skipped. See Problems.
```

with the button `Show Runs`. Tests failed (`build_test_failed`): `dbt build: 1 test failed, 2 models skipped. See Problems.`
Only tests ran (`test_warned`): `dbt test: 1 test failed, 1 warned. See Problems.`

`stopped_at_yaml` (a YAML error: the results file holds no results), and a run that left no
results file at all (an unknown `--target`):

```
dbt stopped before any model ran. Its terminal says why.
```

`cancelled`, dbt exited with 130 after Ctrl+C in its terminal or *Terminate Task*:

```
dbt build was stopped after 4.1 s. No model finished.
```

When some models finished before the stop: `dbt build was stopped after 4.1 s. 2 models finished.`

A run that exited with 0 and ran nothing is no failure. It gets a warning without a button, no
lens and no problem. *Test Model* on a model without tests: `dbt test: nothing to do. This model has no tests.`
A selection that matches nothing: `dbt build: nothing to do. No model was selected.` (`dbt run: …`
alike).

Exit code 127:

```
dbt not found. dbt S2 runs dbt from your PATH, or from dbtS2.dbt.path.
```

A second run while one runs:

```
dbt is already running for live_shop (Build Model stg_orders, since 14:02). Wait for it, or stop it in its terminal.
```

## Show Runs

The last 20 runs of the project, newest first, in a quick pick. A row: the command and model,
the outcome, the time.

```
Build with Downstream broken_orders      1 failed, 1 skipped · 14:05
Test Model stg_orders                    1 of 3 tests passed, 1 failed, 1 warned · 14:04
Build Model slow_table                   stopped after 4.1 s · 14:03
Run Model stg_orders                     built · 14:02
```

A run that stopped before any model reads `stopped before any model ran` there, one that had
nothing to do `nothing to do`. Its detail line is the command and its selection, without the
settings: `dbt run --select stg_orders`. Choosing a row offers `Run Again` and
`Show Problems`. The list is kept per project in dbt S2's cache folder and survives a restart;
it keeps the command, the selection and a full refresh only, never `--vars`, a target or another argument. When
the list or the kept outcomes cannot be written, the run's message and problems are shown all the
same and the log names the file.

## To verify when this is built

- The locator's place for `refused` against the real template, and against a refusal inside a
  macro's output (then the place is the macro call).
- That `generated_at` of an older results file left in the target folder is never read as the
  new run's, with the target folder of a run that stopped before any model.
- A model name with a quote in the selection.
