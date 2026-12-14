# Contributing to dbt S2

dbt S2 is a Visual Studio Code extension and a Rust language server for dbt v2 projects on SingleStore, licensed under the [Apache License 2.0](LICENSE.txt). This guide covers setting up the repository, the build and test loops, how to send a change, and how a release is made.

## Ways to help

- **A bug or an idea:** open an issue. For a bug, say which version you run, what you did and what you saw, and attach the log from the status bar menu; leave out passwords, tokens and customer data.
- **A vulnerability:** report it privately, as [SECURITY.md](SECURITY.md) says.
- **A change:** for anything beyond a small fix, open an issue first so that we agree on its shape. Then see [Sending a change](#sending-a-change).

## Repository layout

- `server/` — Rust workspace (edition 2024, Rust `1.96` pinned in `server/rust-toolchain.toml`):
  - `bins/dbt-s2/` — the CLI and LSP entrypoint (`dbt-s2`).
  - `crates/` — `kit-log` and the `s2-*` libraries (`s2-engine`, `s2-sql`, `s2-lineage`, `s2-refactor`, `s2-lint`, `s2-complete`, `s2-diagnose`, `s2-format`, `s2-cards`, `s2-warehouse`, `s2-adbc`, `s2-live`, `s2-lsp`, etc.).
  - `crates/kit-quality/` — the Rust quality gate (`quality-gate`, built on `syn`). It is a workspace of its own (`exclude`d in `server/Cargo.toml`, with its own `Cargo.lock`) and ships in no package: run it with `server/scripts/quality-gate.sh`, and its own tests with `cargo test --manifest-path crates/kit-quality/Cargo.toml` from `server/`.
- `extension/` — VS Code extension (TypeScript client + esbuild webviews for Lineage, Query Plan, Results, and Modified), the pictures of the getting-started tour (`media/walkthrough/`), and unit/E2E harnesses (`test/`, `e2e/`, `dev/`).
- `scripts/` — Docker build, SingleStore ADBC driver build, packaging, E2E, and release scripts.
- `server/fixtures/` — synthetic dbt projects (`mini_vault`, `lint_vault`, `style_vault`, `live_shop`, etc.) and golden test files (`edit/goldens/`, `lint/goldens/`, `live/goldens/`).
- `.github/` — the CI workflow (`workflows/ci.yml`), the release workflow, the issue forms and the pull request template.
- `docs/` — the README's screenshots and command-line captures (`docs/images/`), the guide *Moving from dbt Power User*, and the release repository's README.
- `DECISIONS.md` — architecture decisions, intentional exceptions to house style, and planned migrations.
- `docs/releases-repo/README.md` — the README of `jimvekemans/dbt-s2`, the repository that holds the release assets.

## Prerequisites

- **Rust `1.96`** (`rustup` with `rustfmt` and `clippy`, matching `server/rust-toolchain.toml`) plus native build dependencies (`protobuf-compiler`, `libprotobuf-dev`, `cmake`, `pkg-config`, `clang`, `build-essential`, `perl`, `git`) for running Rust builds/tests directly on Linux. Run cargo from `server/`: the toolchain file lives there, and from the repository root rustup would pick your default toolchain instead. On a cold git fetch of the forked crates, set `CARGO_NET_GIT_FETCH_WITH_CLI=true` if `cargo` struggles with libgit2.
- **Node.js 24** (`npm ci` inside `extension/`). `scripts/package.sh` also needs `npx`, `unzip` and `awk` on `PATH`.
- **Docker**, `jq`, `curl`, `gzip`, and `sha256sum` for Linux release builds, SingleStore ADBC driver builds, the live-test helpers, and containerized VS Code E2E tests.
- Optional: `shellcheck`, to run the same check as CI on the scripts.

## Upstream dependencies

The Rust workspace links against pinned git revisions of public repositories (declared in `server/Cargo.toml`):

- `https://github.com/jimvekemans/dbt` — embedded dbt v2 engine fork (note `server/Cargo.toml` mirrors its `[patch.crates-io]` entries from `sdf-labs/ring`, `sdf-labs/datafusion`, `sdf-labs/datafusion-sqlparser-rs`, and `sdf-labs/arrow-rs`).
- `https://github.com/jimvekemans/sqlparser-rs` — SingleStore dialect fork.
- `https://github.com/singlestore-labs/singlestore-adbc-connector` — built in Go via `scripts/build-driver.sh` with `scripts/driver-patches/*.patch`.

Every revision of the two forks that a release pins is tagged on its fork as `dbt-s2/v<version>`, `<version>` being the newest release that pins it, so that a rebase of a fork's branch cannot orphan it. `scripts/check-pins.sh` checks this, and `scripts/release.sh` runs it. A change that needs a different revision of a fork goes through a maintainer, who owns the forks and creates the tag:

```sh
gh api repos/jimvekemans/<fork>/git/refs -f ref=refs/tags/dbt-s2/v<version> -f sha=<revision>
```

## Local development loops

### Fast Rust loop

```sh
(cd server && cargo build -p dbt-s2)
DBT_S2_BIN=server/target/debug/dbt-s2 .claude/skills/run-dbt-s2-vscode/smoke-cli.sh
```

The scripts under `.claude/skills/run-dbt-s2-vscode/` are plain shell; you do not need Claude Code to use them.

> [!NOTE]
> Always run `dbt-s2` against a **copy** of a fixture (for example in `mktemp -d`), never directly against `server/fixtures/*` — dbt appends `dbt_internal_packages/` to `.gitignore` during compilation.

### Fast VS Code extension loop

```sh
(cd extension && npm ci && npm run build && npx tsc --noEmit && npm test)
```

### Full Linux x86-64 release build and bundled `.vsix`

`scripts/build-server.sh` and `scripts/build-driver.sh` build the binaries inside Debian bookworm containers (glibc 2.36) so the packaged artifacts run on Debian 12+, Ubuntu 22.04+, and RHEL/UBI 9–10:

```sh
scripts/build-server.sh   # outputs extension/server/bin/dbt-s2; RUN_UBI_CHECK=0 skips UBI 10 check, RUN_HOST_CHECK=1 runs host smoke check
scripts/build-driver.sh   # outputs extension/server/lib/dbt/libadbc_driver_singlestore.so and LICENSES.txt
scripts/package.sh        # outputs extension/dbt-s2-linux-x64-<version>.vsix (bundled server + driver)
```

Shared caches live under `${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}`, and `CARGO_BUILD_JOBS` overrides parallel build jobs in `scripts/build-server.sh`. `PACKAGE_OUT=<file>` makes `scripts/package.sh` write the package elsewhere.

### Driving the packaged extension interactively

After running `scripts/build-server.sh` and `scripts/package.sh` (and running `scripts/e2e.sh mini` once so `dbt-s2-e2e:bookworm` and cached VS Code binaries exist), you can drive a headless VS Code instance step-by-step using `.claude/skills/run-dbt-s2-vscode/drive.sh` (`start`, `status`, `open`, `command`, `key`, `type`, `wait`, `text`, `shot`, `quit`). See `.claude/skills/run-dbt-s2-vscode/SKILL.md` for details.

## Testing & pre-PR checklist

Run these checks before opening a pull request:

1. **Rust formatting, clippy, and workspace tests:**

   ```sh
   (cd server && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && env -u TMPDIR DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true cargo test --workspace)
   ```

   Two environment notes:
   - `DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true` is required by `dbt-s2 --test preview` tests because the embedded dbt v2 fork treats SingleStore as an experimental adapter.
   - Unsetting `TMPDIR` (`env -u TMPDIR`) avoids `path must be shorter than SUN_LEN` (108-byte Unix socket limit) failures in `s2-lsp --test live_session` when your environment sets a long `TMPDIR`.

2. **Rust quality gate:**

   ```sh
   server/scripts/quality-gate.sh
   ```

   It reads every `.rs` file with `syn` (no workspace build, a few seconds) and measures file and function length, cyclomatic complexity, nesting, parameters and a few house rules (`bool` parameters, `.unwrap()`, `Result<_, String>`, `*Manager` types, the `//!` header); `--help` lists each limit and how it is counted, and `server/crates/kit-quality/src/thresholds.rs` holds them, with looser ones for test code. Code from before the gate that breaks a limit is listed in `server/quality-baseline.txt` (taken from `master` at release 1.0.0), so a failure is a violation that is not listed or one that got worse, printed by check, worst first, as a clickable `file:line` with its value against the limit. Fix the code; run `server/scripts/quality-gate.sh --update-baseline` only to ratchet down (after removing violations, or after a reviewed move or rename) and read the diff of the baseline: a line that appears or grows needs its reason in the commit message.

3. **Extension build, typecheck, and unit tests:**

   ```sh
   (cd extension && npm run build && npx tsc --noEmit && npm test)
   ```

4. **CLI break-it suite:**

   ```sh
   server/scripts/breakit.sh
   ```

5. **Containerized VS Code E2E tests:**

   ```sh
   scripts/e2e.sh mini
   ```

   Other offline scenarios: `packages`, `download`, `editor`, `lint`, `language`, `typing`, `completion`, `reading`, `format`, `rename`, `style`, `authoring` (plus `corpus` when `E2E_CORPUS=/path/to/dbt-project` is set). Once VS Code has been cached by a prior run, pass `E2E_NETWORK=none` to run offline. Reports and screenshots are written to `${E2E_REPORT_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2/reports/e2e}/<scenario>/`. `E2E_VSIX=<file>` runs a package other than `extension/dbt-s2-linux-x64-<version>.vsix`.

### Tests that keep the package, the manifest and the schema in step

These fail when one side of a pair changes and the other does not.

| Test | What it keeps true |
|---|---|
| `extension/test/manifest.test.ts` | Every webview that `esbuild.mjs` builds is let into the package by `.vscodeignore` (script and style), and every file a panel loads from `out/webview` is built; the tour is one walkthrough, `dbtS2.gettingStarted`, of five or six steps with their own ids, each a short title, one sentence of at most 16 words and one button, with no backtick or list; every step has one picture, `media/walkthrough/<step>.png`, that exists, is let in by `.vscodeignore`, is at most 300 KB and is 400 to 1040 pixels wide, with alt text, and the folder holds nothing else; every button is a contributed command (or an https link that its step's completion event names), every step has a completion event, no button reaches for a warehouse, and every other completion event names a view, a setting or a link; the tour's setting is on by default and for the user only; the e2e control channel answers only a request with its token. |
| `extension/test/rules.test.ts` | `extension/schemas/dbt_s2.schema.json` and `package.json` say the same: every rule is in both, in the same order and with the same states, and every `style:` key has its `dbtS2.style.*` setting. |
| `server/crates/s2-refactor/src/project_rules/tests/manifest.rs` | The rules of the server and `contributes.configuration` agree (the properties of `dbtS2.rules`, the states each rule may have, the `dbtS2.style.*` settings). |
| `s2-lsp`'s `generated_typescript_is_up_to_date` | `extension/src/generated/` is what the protocol types produce. |

Adding a rule, an option or a `style:` key therefore means: the Rust, `extension/package.json`, the schema, and `extension/src/rulesText.ts` when its text is needed, and the golden files that list it.

### Continuous integration

A pull request to `master` runs four lanes of `.github/workflows/ci.yml`. Each is a set of commands you can run first:

| Lane | Run it yourself |
|---|---|
| `extension` | `(cd extension && npm ci && npm run build && npx tsc --noEmit && npm test)` |
| `rust-fast` | `(cd server && cargo fmt --all -- --check)`, `scripts/check-versions.sh`, `scripts/third-party-notices.py --check`, `shellcheck -S error scripts/*.sh server/scripts/*.sh` |
| `rust` | `server/scripts/quality-gate.sh`, `(cd server && cargo fmt --manifest-path crates/kit-quality/Cargo.toml -- --check && cargo clippy --manifest-path crates/kit-quality/Cargo.toml --all-targets -- -D warnings && cargo test --manifest-path crates/kit-quality/Cargo.toml)`, the Rust line of the checklist above, then `(cd server && cargo build -p dbt-s2)`, `DBT_S2_BIN=server/target/debug/dbt-s2 .claude/skills/run-dbt-s2-vscode/smoke-cli.sh` and `server/scripts/breakit.sh` |
| `dco` | every commit needs a `Signed-off-by:` line: `git commit -s`, or for a whole branch `git rebase --signoff origin/master` |

`scripts/e2e.sh` is not part of CI (it needs the packaged server and takes about an hour). The workflows use no secrets, and only `master` saves the Rust build cache.

### Optional: tests against a live SingleStore

Tests marked `#[ignore]` in `s2-adbc`, `s2-live`, and `dbt-s2` (plus `scripts/e2e.sh live` and `scripts/e2e.sh running`) need a SingleStore and, to build the fixture's models, the dbt fork's binary. Docker is all you need: two scripts provide both.

```sh
# Port 3306 is often taken, so this uses 13306. Run cargo from server/.
export SINGLESTORE_ADMIN_PASSWORD="$(openssl rand -hex 16)" SINGLESTORE_PORT=13306
eval "$(scripts/build-dbt.sh)"                 # the dbt fork at the pinned revision + the driver, cached; a cold run takes about 8 minutes
eval "$(server/scripts/singlestore-dev.sh up)" # container dbt-s2-singlestore (SingleStore 10.10, no licence key needed)
server/scripts/fixture-warehouse.sh up         # two synthetic databases and two test users; the models of live_shop are built
(cd server && scripts/fixture-warehouse.sh run --as ro -- cargo test -p s2-live -- --ignored)
# e2e `running` and `live` need the bundled .vsix (build-server.sh, build-driver.sh, package.sh) and a cached VS Code (run scripts/e2e.sh mini once):
server/scripts/fixture-warehouse.sh run --as dev -- scripts/e2e.sh running
server/scripts/fixture-warehouse.sh down && server/scripts/singlestore-dev.sh down
```

`singlestore-dev.sh` only ever touches the container `dbt-s2-singlestore` and its volume, and refuses names it did not create. If you already run a SingleStore, skip it and point the scripts at yours: `SINGLESTORE_HOST`, `SINGLESTORE_PORT`, and `SINGLESTORE_CONTAINER` (the container whose `singlestore` client is used; empty uses `SINGLESTORE_CLIENT` directly). `DBT=/path/to/dbt` points the scripts at a dbt binary you built yourself.

### Optional: the real sqlfmt tests

Four `#[ignore]` tests in `s2-format` (`the_real_sqlfmt_*`) check the real sqlfmt against the goldens. They need sqlfmt **0.30.0 with its Jinja formatting**, the version that wrote `server/fixtures/edit/format/after.sql`. With Docker, build the image; without it, install sqlfmt in a venv and pass its absolute path (the tests run in the crate folder). `DBT_S2_SQLFMT` wins when both are set, and `dbt-s2 format` reads it too.

```sh
eval "$(scripts/sqlfmt-image.sh)"   # builds dbt-s2-sqlfmt:0.30.0 and sets DBT_S2_SQLFMT_IMAGE
# no Docker: python3 -m venv ~/sqlfmt-venv && ~/sqlfmt-venv/bin/pip install "shandy-sqlfmt[jinjafmt]==0.30.0"
#            export DBT_S2_SQLFMT=~/sqlfmt-venv/bin/sqlfmt
(cd server && cargo test -p s2-format -- --ignored)
```

Use `-p s2-format` with `--ignored`: a workspace-wide `--ignored` also runs the live tests above.

### Scale checks without a private project

`scripts/gen-project.py <n-models> <dir> [--seed N]` writes a synthetic dbt project for SingleStore (sources, staging, intermediate, marts, macros, seeds). The same size and seed give the same files. It reads `SINGLESTORE_*` like `server/fixtures/live_shop` and needs no warehouse.

```sh
scripts/gen-project.py 2000 /tmp/synthetic
server/target/debug/dbt-s2 corpus --project /tmp/synthetic
E2E_CORPUS=/tmp/synthetic scripts/e2e.sh corpus
```

A clean run says `2000 models, 2000 compiled, 2000 parsed, 2000 traced`, no untraced columns, and "Documented columns inferred" at 100% (lower means the tracer and the generator disagree). On a 20-core machine with a debug build, `corpus` takes about 0.6 s for 200 models, 1.4 s for 1,000, 2.7 s for 2,000 and 9.4 s for 5,000 (160 to 890 MiB; a second run is no faster). Compare on the same machine to spot a slowdown; they are not limits.

## Keeping generated files & goldens in sync

- **LSP TypeScript protocol types (`extension/src/generated/`):** Regenerate whenever `server/crates/s2-lsp/src/protocol.rs` or related types change (the test `generated_typescript_is_up_to_date` in `s2-lsp` fails until you do; commit the files it writes, new ones included):

  ```sh
  (cd server && cargo run -p s2-lsp --example export_typescript)
  ```

- **Third-party notices (`THIRD-PARTY-NOTICES.txt`):** Regenerate after any `server/Cargo.lock` change (verified by `scripts/release.sh` and CI):

  ```sh
  python3 scripts/third-party-notices.py
  python3 scripts/third-party-notices.py --check
  ```

- **Golden files (`server/fixtures/{edit,lint,live}/goldens/*.md`):** Fenced blocks inside golden Markdown files are asserted verbatim by tests; there is no command that rewrites them. A failing test prints what it got next to what the golden holds: read the difference, and when the new text is the intended one, copy it into the fenced block by hand. A change to the id column or the wording of a rule moves `edit/goldens/rules.md`, `style.md` and `style-terminal.md` together.

- **The README:** it is also the extension's page on the Marketplace, without its `## A tour` section. Links in it must be absolute (`https://github.com/jimvekemans/dbt-s2-vscode/...`): `scripts/package.sh` fails on a relative one. The only relative links are the images of `## A tour`, which is cut from the package, so a new screenshot goes into that section. `extension/README.md` is that page: `scripts/package.sh` writes it (`awk '/^## /{ skip = ($0 == "## A tour") } !skip' README.md > extension/README.md`, in the repository root) and git ignores it; do not edit it.

- **Screenshots (`docs/images/`):** `tour-<what>.png`, 1440x900 (the size of the e2e window), VS Code's default dark theme, the window title `[Extension Development Host] style_vault` (a copy of `server/fixtures/style_vault`, with a git repository whose author is a made-up name where a shot needs one), under 300 KB, and nothing of yours in them: no path of your home, no name, no other project. `.claude/skills/run-dbt-s2-vscode/drive.sh` makes them (`start`, `open`, `command`, `shot <name>`, see its `SKILL.md`). The text captures are `cli-<what>.txt`, the terminal output of the command; the README shows the instructive part as a `text` block. A picture is as wide as the README (the `## A tour` section) shows it, so keep the shot to what the sentence above it names. The pictures of the getting-started tour are not crops of these: a step's picture is `extension/media/walkthrough/<step>.png`, one thing happening, taken with `window.zoomLevel` 2 in the fixture's settings and cropped to 400 to 760 pixels wide, so that its text is shown about as large as the tour's own when the pane is 450 pixels wide; there are no Markdown pages, and a step that needs a warehouse has no step.

## Code style & architecture

Review `DECISIONS.md` before making structural changes. Key invariants:

- **Sync-by-default:** Everything in `server/` except `s2-engine` (`runtime.rs`) stays synchronous.
- **Read-only warehouse guarantee:** `Warehouse` (`s2-warehouse/src/guard.rs`) only accepts validated `&ReadOnlySql` queries (`query` and `describe`); never introduce mutating warehouse execution paths.
- **CLI exit codes:** Preserve the five exit codes (`0` done, `1` finding/error, `2` usage error, `3` cannot connect, `130` interrupted).
- **Lints:** `server/Cargo.toml` enforces `unsafe_code = "warn"`, `clippy::all`, `fn_params_excessive_bools`, `dbg_macro`, and `todo` under `-D warnings`.

## Sending a change

1. Fork the repository and branch from `master`. Keep the change focused, with tests; a change in behavior comes with the golden or the test that shows it.
2. Run the checklist above, or let the CI lanes tell you what to fix.
3. Sign off every commit with `git commit -s`. That adds a `Signed-off-by:` line, by which you certify the [Developer Certificate of Origin](https://developercertificate.org/). `git rebase --signoff origin/master` signs a whole branch.
4. Open a pull request to `master`; the template lists what to tick. Add a line to `CHANGELOG.md` when users will notice the change.
5. Your contribution is licensed under the Apache License 2.0, as section 5 of the licence says; there is no separate contributor agreement.

## Release process (maintainers)

A release is made on the maintainer's machine. The workflow that a tag starts only checks that a clean checkout builds.

1. Bump the version consistently across `extension/package.json`, `server/Cargo.toml`, and `CHANGELOG.md` (with a `## <version>` heading), then verify:

   ```sh
   scripts/check-versions.sh <version>
   python3 scripts/third-party-notices.py --check
   scripts/check-pins.sh
   ```

   `scripts/check-pins.sh` fails while a pinned fork revision has no `dbt-s2/v<version>` tag; it prints the command that creates it.

2. Ensure `docs/releases-repo/README.md` is up to date, and synced to `jimvekemans/dbt-s2` as its `README.md`.
3. Run `scripts/release.sh <version> [--publish]`. It builds the server and the driver, creates the GitHub release in `jimvekemans/dbt-s2` (a draft unless `--publish`), checks that every asset downloads with the checksum `binaries.json` names, and cuts the thin Marketplace `.vsix`.
4. Publish that `.vsix` once the release assets are live (not a draft):

   ```sh
   (cd extension && npx --no-install vsce publish --packagePath dbt-s2-linux-x64-<version>.vsix)
   ```

5. Push the tag `v<version>`. `.github/workflows/release.yml` rebuilds from a clean checkout (about an hour) and keeps the artifacts. It publishes only when the repository secrets `VSCE_PAT` and `RELEASES_TOKEN` exist (they do not today). If you ever set them, release through the tag alone: a tag run after a local release of the same version stops at the existing release.
