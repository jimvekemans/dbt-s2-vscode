# dbt S2

Column-level lineage for dbt v2 projects on SingleStore, inside VS Code, offline.

Put the cursor on a column in a model and:

- **F12** jumps one hop upstream: to the select item, macro call or source column it comes from.
- **Shift+F12** lists every downstream use, including the models that only filter or join on it.
- **Hover** says what the column is, how it is made (copied, renamed, computed, aggregated, window), the expression (macros already expanded), where it comes from and what it feeds.
- **Column Trace** (activity bar) walks the column up to its sources and down to its uses.
- **Lineage** (panel) draws the active model with one hop on each side; pick a column to see only its path.
- **Show Column Impact** (editor context menu) writes a report of everything downstream, grouped by layer and split into "value flows into" and "used to filter or join", ready to paste into a merge request.
- **Open Compiled SQL** shows what the model compiles to, beside it, and follows your saves.

Diagnostics appear where dbt or the SQL parser fails: Jinja errors at the template location, SQL errors at the mapped location or on the macro call that produced them.

The extension starts a language server, `dbt-s2`, written in Rust. It embeds the dbt v2 engine, compiles the project without a warehouse, parses every model with a SingleStore SQL parser and traces each output column.

## Install

The package is built for Linux on x86-64 (glibc 2.34 or newer: Debian 12, Ubuntu 22.04, RHEL/UBI 9 and 10, and the team's devcontainer).

```sh
code --install-extension dbt-s2-linux-x64-0.1.0.vsix
```

or, in VS Code: Extensions view, `...` menu, *Install from VSIX...*. Inside a devcontainer, install it in the container (the Extensions view offers *Install in Dev Container*).

Open a folder that holds a `dbt_project.yml`. The status bar shows `dbt S2 · reading`, then `dbt S2 · <n> models · <share> traced · offline`. Click it for target, reindex, coverage report and log.

If the project declares packages that are not in `dbt_packages`, one notification offers to install them (the same download as `dbt deps`; the only time dbt S2 uses the network).

## Settings

All settings are optional; a fresh checkout works with none.

| Setting | Default | What it does |
|---|---|---|
| `dbtS2.target` | profile's default | Target from `profiles.yml` to compile with. |
| `dbtS2.profilesDir` | the project folder | Folder that holds `profiles.yml`; `~` and `${workspaceFolder}` are expanded. |
| `dbtS2.vars` | none | Project variables, as `dbt --vars` takes them: `{run_date: '2024-01-01'}`. |
| `dbtS2.env` | none | Environment variables for `env_var()`; they win over `.env` files and your shell. |
| `dbtS2.envFile` | none | An extra `.env` file, read after `.env` and `.devcontainer/.env`. |
| `dbtS2.lineage.depth` | 1 | Models shown on each side of the centre when the Lineage panel opens. |
| `dbtS2.server.path` | bundled binary | Path to another `dbt-s2` binary; else the bundled one, else `dbt-s2` on `PATH`. |

Changing a setting or one of the `.env` files restarts the server.

## What "offline" means

dbt S2 never connects to a warehouse. The embedded engine answers dbt's introspection questions (such as `adapter.get_columns_in_relation`) from the project's own lineage, statements a macro sends (such as `run_query`) are not executed, and `on-run-start` / `on-run-end` hooks never run.

To compile without your credentials it sets, only for its own process:

- `DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true`, because the dbt v2 fork treats SingleStore as experimental;
- every variable that the active profile in `profiles.yml` reads with `env_var('NAME')` and no default, when it is not set anywhere, to the placeholder `dbt_s2_offline`.

The status bar tooltip lists each placeholder and what needs it. A model that reads a missing variable without a default gets a diagnostic naming it; set it in `.env` or `dbtS2.env`.

dbt S2 writes its cache under `$XDG_CACHE_HOME/dbt-s2/` (default `~/.cache/dbt-s2/`). In the project it writes nothing, except the line `dbt_internal_packages/` that dbt itself adds to an existing `.gitignore`; on a read-only project, add that line yourself.

## Known limits

- **Disabled models have no lineage.** A model with `enabled: false` is not compiled; opening it says so and how to turn it on.
- **The SQL parser is a local path dependency.** `server/Cargo.toml` points at a checkout of the SingleStore dialect branch of `sqlparser-rs` (`/home/jim/Documents/sqlparser-rs`) until those commits are pushed; building the server needs that checkout at that path (or `DBT_S2_PARSER_DIR` for `scripts/build-server.sh`, mounted at the path `Cargo.toml` names).
- **One project per window** is the supported setup. A workspace with several `dbt_project.yml` files starts one server per project as you open its files; that works, at the cost of one server process and index per project.
- **Linux x86-64 only** for the bundled server.
- **Second visits re-read the project.** On a project of about 1,900 models, opening takes about 3 seconds, the first time and later ones alike.
- **Another dbt extension answering F12 as well.** VS Code then shows a peek with both answers. To keep only dbt S2's in one workspace, disable the other extension there (Extensions view, the extension's gear menu, *Disable (Workspace)*), or keep both and set `"editor.gotoLocation.multipleDefinitions": "goto"` in the workspace settings to jump to the first answer without the peek.

## Build, test and package

Everything that needs a toolchain beyond Node runs in Docker; nothing is installed on the host.

```sh
scripts/build-server.sh   # release build of dbt-s2 in Debian bookworm (Rust 1.96),
                          # stripped to extension/server/bin/dbt-s2, then checked in
                          # redhat/ubi10-minimal and on the host
scripts/package.sh        # production bundles and extension/dbt-s2-linux-x64-<version>.vsix
scripts/e2e.sh            # the .vsix in a real VS Code under xvfb, in a container
```

`scripts/e2e.sh` downloads VS Code with `@vscode/test-electron`, loads the extension from the unpacked `.vsix`, and drives it from an extension-host script (`extension/e2e/suite.cjs`), taking a screenshot at each step. Scenarios: `mini` (the synthetic `mini_vault` project: F12, Shift+F12, hover, Column Trace, Lineage panel, impact report, compiled SQL, diagnostics, killing the server), `packages` (missing `dbt_packages`), `editor` (two projects, rapid saves, renames, target switch, a git branch switch of 300 files) and `corpus` (any project you name in `E2E_CORPUS`, mounted read-only, cold then warm). Results and screenshots go to `~/.cache/dbt-s2/reports/e2e/<scenario>/`.

Unit and integration tests:

```sh
cd server && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
cd extension && npm ci && npm run build && npx tsc --noEmit && npm test
server/scripts/breakit.sh   # command-line break-it runs on broken copies of mini_vault
```

Repository layout: `server/` is the Rust workspace (`bins/dbt-s2` and the `s2-*` crates), `extension/` the TypeScript client and the Lineage webview, `scripts/` the build, package and end-to-end scripts.
