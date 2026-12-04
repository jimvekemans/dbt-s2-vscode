# Break-it report

Phase 6 of the build order: every row of the plan's break-it matrix, run at the cheapest level that exercises it. Pass means no panic or backtrace, a message that names the file, node or variable, and an editor that stays responsive. Rows marked **fixed** failed first; each became a test in the owning crate or the client, then a fix.

Levels and commands:

- **CLI**: `server/scripts/breakit.sh [dbt-s2] [out dir]`, one broken copy of `server/fixtures/mini_vault` per case (33 cases, all pass).
- **LSP**: `node extension/dev/smoke-server.mjs <dbt-s2> <project>`, a scripted session over the pipe the extension uses.
- **E2E**: `scripts/e2e.sh <scenario>`, the packaged `.vsix` in VS Code 1.149 under xvfb (scenarios `mini`, `packages`, `editor`, `corpus`).

The real project was only used for the two-window run and the `corpus` scenario; its rows report aggregates.

## Project

| Try | Level | What happened | Verdict |
|---|---|---|---|
| No `dbt_project.yml` | CLI | Exit 1: `<dir> is not a dbt project: there is no dbt_project.yml`. The extension does not activate (its activation event is `workspaceContains:**/dbt_project.yml`). | pass |
| Two projects in one workspace | E2E `editor` | Two servers; the second starts when one of its files opens; F12 in each project answers within that project. | pass |
| Missing `dbt_packages` | E2E `packages` | One notification ("needs the packages of mini_vault ... Install them now?"); clicking *Install packages* in it installed `dbt_utils` and reached ready in 2 s, with no further notification. | pass |
| Missing profile | CLI | Exit 1: `cannot read <project>/profiles.yml: No such file or directory`. | pass |
| Unknown target | CLI, E2E `editor` | CLI: `target 'nope' not found in profile 'mini_vault'`. Editor: status bar `dbt S2 · error`, tooltip names the target; clearing the setting restarts and recovers. | pass |
| Cyclic refs | CLI | dbt's `CyclicDependency` errors name both models with `file:line`; the rest of the project is traced. | pass |
| 41 disabled models | CLI, E2E `corpus` | Not counted, no noise. Opening a disabled model shows the reason (`enabled: false`) and how to turn it on. | **fixed**: Column Trace kept the previous file's tree under that reason, which read as the disabled model's lineage (`extension/src/trace.ts`; e2e step "trace on a file without lineage" in `mini`). |
| A model deleted while indexing | E2E `editor` | Reindex started, file deleted at once: settles at 8 models, back to 9 when restored, no notification. | pass |
| Read-only project whose `.gitignore` lacks dbt's line (found on the way) | CLI | Was: `dbt could not compile <dir>: Read-only file system (os error 30)`, nothing more. | **fixed**: `<path>/.gitignore cannot be changed (...), and dbt adds the line dbt_internal_packages/ to it before it compiles; add that line yourself` (`s2-engine`, tests in `environment.rs`; CLI case `read-only-gitignore`). |

## SQL

| Try | Level | What happened | Verdict |
|---|---|---|---|
| Syntax error mid-file | CLI, E2E `mini` | Editor: diagnostic `SQL syntax error: expected end of statement, found: fromm` on the line; clears on the fix. CLI summary said only `ParseFailed 1`. | **fixed**: the corpus summary lists the first five nodes behind each count with their message (`bins/dbt-s2`, test `corpus_names_the_models_and_issues_it_counts`). |
| Error inside a macro expansion | CLI, LSP test | Same CLI fix; the LSP reports it on the macro call (`sql_error_is_reported_at_the_template_location`). | **fixed** (CLI naming) |
| Empty model | CLI | Counted, not compiled, listed by name under "Models not traced"; no crash. | pass |
| Non-UTF-8 bytes | CLI | Exit 1: `Failed to read file: <path>/latin1.sql: stream did not contain valid UTF-8`. One such file stops the whole project (dbt's loader); the message names it. | pass, limit noted |
| 5,000-line model | CLI | Whole project with the extra model compiled and traced in 324 ms. | pass |
| Duplicate output names | CLI | Traced; recorded as a `DuplicateOutputName` lineage issue, which the corpus summary now names. | pass |

## Jinja

| Try | Level | What happened | Verdict |
|---|---|---|---|
| Undefined macro | CLI, E2E `mini` | `Jinja macro or function no_such_macro is unknown`, at the template line; clears on the fix. | pass |
| Missing env var without default, in a model | CLI, E2E `editor` | Diagnostic: `environment variable 'E2E_NOT_SET' not found`. The status tooltip names the file that did not compile, not the variable (variables the profile needs are named there, as placeholders). | pass, see happy-flow item 6 |
| `run_query` at compile time | CLI | Compiles offline; the statement is not executed. | pass |
| `graph.nodes` loops | CLI | Renders; the column traces as a literal. | pass |
| Jinja inside `/* */` | CLI | Jinja runs inside SQL comments, as in dbt; the error names the macro. | pass |

## Lineage

| Try | Level | What happened | Verdict |
|---|---|---|---|
| Source without columns | CLI | Traced "through unknown columns"; the corpus report lists the source as partial. | pass |
| `select *` over two unknown tables | CLI | Two `UnknownRelation` issues, now named per node in the summary. | **fixed** (naming, as above) |
| Ambiguous column | CLI | Edge marked `ambiguous`. | pass |
| Recursive CTE | CLI | Traces; `n` has no column inputs (a literal and itself). | pass |
| Union with different widths | CLI | `union branches have 2 and 1 columns`, now named with node and line. | **fixed** (naming) |

## Editor

| Try | Level | What happened | Verdict |
|---|---|---|---|
| Rapid saves | E2E `editor` | Ten saves in about a second: hover answered within 5 ms throughout; the last save's column appeared 0.4 s after the status bar first said ready again (the status does not mark a debounced save as pending). | pass, lag noted |
| Rename a file | E2E `editor` | Hover works in the renamed file; model count unchanged. | pass |
| Delete a file | E2E `editor` | Leaves the index (8 models), returns when restored. | pass |
| Switch target | E2E `editor` | See "Unknown target"; restarts on the setting change. | pass |
| Switch git branch (300 files) | E2E `editor` | Was: after checking out the branch without the 300 models, the index kept them forever (VS Code reports a removed folder as one event, which the `*.sql` watcher never matched). Now: 9 models in 0.5 s, 309 in 0.9 s; hover at most 2 ms meanwhile. | **fixed** (`extension/src/watch.ts` with `test/watch.test.ts`, e2e step) |
| Close during indexing | E2E `editor` | Reindex started, VS Code closed: no `dbt-s2` process left (checked after every scenario). | pass |

## Server

| Try | Level | What happened | Verdict |
|---|---|---|---|
| Kill the process | E2E `mini` | Was: no notification at all, and on a read error before the close the client shut down for good (no restart). Its file watchers were also disposed on the crash restart. Now: restarts within about 3 s, one notification ("the server stopped unexpectedly and was restarted"), and a model created on disk afterwards is still picked up. | **fixed** (`extension/src/projects.ts`; e2e step checks all three) |
| Corrupt cache files | CLI | Every cache file overwritten with garbage: rebuilds, same result. | pass |
| Read-only cache dir | CLI, LSP | `cannot use the cache directory <path>: Permission denied`; the editor shows it as the error status. No fallback location. | pass |
| Two VS Code windows on one project | LSP | Two sessions at once, same cache: on the synthetic project and on the real one (about 1,900 models), both ready (about 3.2 s on the real one), both answer, no panic. | pass |

## CLI

| Try | Level | What happened | Verdict |
|---|---|---|---|
| Unknown flag | CLI | Exit 2: `unexpected argument '--no-such-flag' found`. | pass |
| `--help` at every level | CLI | Top level and all six subcommands print usage and exit 0. | pass |
| Non-TTY | CLI | No ANSI codes. Errors were wrapped at 80 columns, splitting paths across lines. | **fixed**: unwrapped when stderr is not a terminal (`bins/dbt-s2/src/main.rs`). |
| `NO_COLOR` | CLI | No colour. | pass |
