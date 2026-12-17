---
name: run-dbt-s2-vscode
description: Build, run, test, and drive dbt S2, the VS Code extension (TypeScript client plus a Rust language server) and `dbt-s2` command line for dbt on SingleStore. Use when asked to start or build dbt S2, run the language server or the `dbt-s2` CLI on a fixture, drive the extension in a real VS Code (run a command, open a file, press keys, type, wait for text, read the screen), take a screenshot of it, or run its tests.
---

dbt S2 is a VS Code extension for dbt projects on SingleStore: a TypeScript client (`extension/`) in front of a Rust language server (`server/`), which is also the `dbt-s2` command line. An agent drives the extension with `.claude/skills/run-dbt-s2-vscode/drive.sh`: it keeps one real VS Code, with the packaged extension, running under xvfb in a named Docker container and takes one step per call. The command line is checked with `smoke-cli.sh` in the same folder. Everything is offline: no database, no network once VS Code is cached. All paths are relative to the repository root.

## Prerequisites

Docker, `unzip`, Node 24 on `PATH` with `npm ci` done in `extension/`. Rust only for Direct invocation and the Rust tests. The host needs no X server and no VS Code: both run in the container `scripts/e2e.sh` uses. `drive.sh` reuses the image `dbt-s2-e2e:bookworm` and the VS Code in `~/.cache/dbt-s2/e2e/vscode`, which one `scripts/e2e.sh mini` (with network) leaves behind.

## Build

```bash
scripts/build-server.sh   # release server in Docker -> extension/server/bin/dbt-s2
scripts/package.sh        # -> extension/dbt-s2-linux-x64-<version>.vsix, the server inside
```

`drive.sh start` runs the unpacked `.vsix`, not the working tree: after a change to Rust or TypeScript run both lines first. `package.sh` also needs the SingleStore driver in `extension/server/lib/dbt/` (`scripts/build-driver.sh`, needs the network; not run here, the one already there was used).

## Run (agent path)

```bash
D=.claude/skills/run-dbt-s2-vscode/drive.sh
$D start                                         # copy of server/fixtures/style_vault; ends when the status bar shows the model count
$D open models/marts/customer_orders.sql 6 cast  # file, line, text to put the cursor on
$D wait 'House style' 60                         # the code lens above the model
$D command dbtS2.refactorFile                    # dbt S2: Refactor File, on the open file
$D wait 'Refactor Preview' 30
$D shot refactor                                 # prints the PNG's absolute path: look at it
$D command refactorPreview.discard
$D quit                                          # stops only the container it started
```

`start [fixture]` takes any folder of `server/fixtures/` and prints the container's name, the workspace copy and the output folder. Output (`shots/*.png`, `console.log`, `control.log`) goes to `out/` beside the script, git-ignored; `DRIVE_OUT=<dir>` before every call names another folder. One call, one step, exit 0 when it worked, 1 with the reason printed when it did not:

| step | does |
|---|---|
| `status` | server phase and model count, status bar line, cursor place |
| `open FILE [LINE [TEXT]]` | file of the workspace in the editor, cursor on the line or on TEXT in it |
| `command ID [ARG...]` | VS Code command by id; ARG is JSON, `file:<path in the project>` (a Uri), or text |
| `key CHORD...` | `ctrl+shift+p`, `F1`, `Enter`, `Escape`, `alt+Enter`, `Down` ... into whatever has focus |
| `type TEXT` | inserted where the focus is: the quick pick, the editor |
| `wait TEXT [SECONDS [SCOPE]]` | until TEXT (or `/regex/`) shows, 60 s by default, 240 at most; prints that line |
| `text [SCOPE]` | visible text: `workbench` (default), `statusbar`, `panel`, `sidebar`, `editor`, `code` (the open file's lines), `notifications`, `webview`, or a CSS selector |
| `rows [PANE]` | every row of the tree in a pane of the side bar (`Actions` by default), one line each: index, depth, `-` open or `+` shut, label and description; scrolls through the list |
| `shot [NAME]` | full-screen PNG, 1440x900; prints its absolute path |

By palette instead of id: `$D key ctrl+shift+p`, `$D type dbt S2: Show Rules`, `$D key Enter`.

## Direct invocation

For changes that touch only Rust crates:

```bash
(cd server && CARGO_BUILD_JOBS=8 cargo build -p dbt-s2)
DBT_S2_BIN=server/target/debug/dbt-s2 .claude/skills/run-dbt-s2-vscode/smoke-cli.sh
W=$(mktemp -d) && cp -r server/fixtures/style_vault $W && server/target/debug/dbt-s2 style --project $W/style_vault
```

`smoke-cli.sh` alone runs the packaged server. It copies three fixtures and checks exit code and one line of output of `lint`, `style`, `rules`, `corpus`, `diagnose`, `--version` and a usage error (ten calls, `ok` or `FAIL` each, exit 1 on any `FAIL`). Copy a fixture before running the server on it: dbt adds a line to its `.gitignore`.

## Run (human path)

Install `extension/dbt-s2-linux-x64-<version>.vsix` from the Extensions view (`...` menu, *Install from VSIX...*) and open a dbt project folder.

## Test

```bash
(cd server && DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 cargo test --workspace)
(cd extension && npm test)
scripts/e2e.sh mini
```

## Gotchas

- **Refactor File does not end until its preview is applied or discarded.** `command dbtS2.refactorFile` answers `still running after 3 s`, and Escape does not close the preview. End it with `command refactorPreview.discard` (or `refactorPreview.apply`, which writes the fixture copy).
- **The Actions tree is a virtual list: `text sidebar` shows only the rows in sight.** The trace sits under the *Trace Column* row and the plan under *Explain Model*, below twenty other rows, so read them with `rows`, which scrolls through the list and says `NOT whole` when it missed some. A real click or double click, for a check by hand, is `Input.dispatchMouseEvent` over CDP (`e2e/cdp.cjs` has `click`); `drive.sh` has no step for it.
- **Show Rules, Lineage and Results are webviews.** `text editor` returns only the tab titles; `text webview` and `wait TEXT 30 webview` read them. `text editor` also puts the line numbers apart from the code; `text code` does not.
- **Warnings that are no fault.** The CLI prints `[warn] environment variable not set; using an offline placeholder  variable=S2_HOST ...` and the status bar shows a warning sign: the fixtures' `profiles.yml` reads variables nothing sets. `build-server.sh` prints four `patch ... was not used in the crate graph` warnings and ends with `Finished`.
- **`style` counts lines in the model after its changes** (the text `--out` writes): it names `line 21` of `customer_orders.sql`, which has 16 lines on disk.
- **Each `start` makes a new copy of the fixture** in the cache folder it prints, and a new VS Code profile: edits never reach `server/fixtures/`, nothing carries over. The container has no network and uses the newest VS Code in the cache.

## Troubleshooting

- **`drive.sh: not running: drive.sh start first`**: no container is recorded in `out/container`, or it ended. Read `out/console.log`, then `start`.
- **`drive.sh: already running as dbt-s2-drive-<n>; drive.sh quit first`**: one session at a time. `quit` stops that container and no other.
- **`<file> has 16 lines, not 99`**: `open` was given a line the file lacks.
- **`"<text>" did not show within N s`** (exit 1): `text` or `shot` shows what is there instead.
- **`cargo test --workspace` stops in `dbt-s2 --test preview` with four failures** that say `environment variable DBT_ALLOW_EXPERIMENTAL_ADAPTERS is not set`: the variable was left off the line. `dbt-s2 relations` asks for it too, and then for the variables the fixture's `profiles.yml` reads (`S2_HOST` first); `lint`, `style`, `rules`, `corpus` and `diagnose` run without any of them.
- **`s2-lsp --test live_session` fails eight tests with `path must be shorter than SUN_LEN`**: each session test binds a Unix socket in its scratch folder under `TMPDIR`, and a long `TMPDIR` (an agent's scratch folder) pushes that path past the 108 bytes a socket path may have. Run the tests with `TMPDIR` unset.
