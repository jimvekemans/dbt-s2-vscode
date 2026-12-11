# Contributing to dbt S2

This guide covers setting up the repository, running local build and test loops, following project conventions, and cutting releases.

## Repository layout

- `server/` — Rust workspace (edition 2024, Rust `1.96` pinned in `server/rust-toolchain.toml`):
  - `bins/dbt-s2/` — the CLI and LSP entrypoint (`dbt-s2`).
  - `crates/` — `kit-log` and the `s2-*` libraries (`s2-engine`, `s2-sql`, `s2-lineage`, `s2-refactor`, `s2-lint`, `s2-complete`, `s2-diagnose`, `s2-format`, `s2-cards`, `s2-warehouse`, `s2-adbc`, `s2-live`, `s2-lsp`, etc.).
- `extension/` — VS Code extension (TypeScript client + esbuild webviews for Lineage, Query Plan, and Results) and unit/E2E harnesses (`test/`, `e2e/`, `dev/`).
- `scripts/` — Docker build, SingleStore ADBC driver build, packaging, E2E, and release scripts.
- `server/fixtures/` — synthetic dbt projects (`mini_vault`, `lint_vault`, `style_vault`, `live_shop`, etc.) and golden test files (`edit/goldens/`, `lint/goldens/`, `live/goldens/`).
- `DECISIONS.md` — architecture decisions, intentional exceptions to house style, and planned migrations.

## Prerequisites

- **Rust `1.96`** (`rustup` with `rustfmt` and `clippy`, matching `server/rust-toolchain.toml`) plus native build dependencies (`protobuf-compiler`, `libprotobuf-dev`, `cmake`, `pkg-config`, `clang`, `build-essential`, `perl`, `git`) for running Rust builds/tests directly on Linux. On a cold git fetch of the forked crates, set `CARGO_NET_GIT_FETCH_WITH_CLI=true` if `cargo` struggles with libgit2.
- **Node.js 24** (`npm ci` inside `extension/`).
- **Docker**, `unzip`, `jq`, `curl`, `gzip`, and `sha256sum` for Linux release builds, SingleStore ADBC driver builds, and containerized VS Code E2E tests.

## Upstream dependencies

The Rust workspace links against pinned git revisions of public repositories (declared in `server/Cargo.toml`):

- `https://github.com/jimvekemans/dbt` — embedded dbt v2 engine fork (note `server/Cargo.toml` mirrors its `[patch.crates-io]` entries from `sdf-labs/ring`, `sdf-labs/datafusion`, `sdf-labs/datafusion-sqlparser-rs`, and `sdf-labs/arrow-rs`).
- `https://github.com/jimvekemans/sqlparser-rs` — SingleStore dialect fork.
- `https://github.com/singlestore-labs/singlestore-adbc-connector` — built in Go via `scripts/build-driver.sh` with `scripts/driver-patches/*.patch`.

## Local development loops

### Fast Rust loop

```sh
(cd server && cargo build -p dbt-s2)
DBT_S2_BIN=server/target/debug/dbt-s2 .claude/skills/run-dbt-s2-vscode/smoke-cli.sh
```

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

Shared caches live under `${DBT_S2_CACHE:-$HOME/.cache/dbt-s2}`, and `CARGO_BUILD_JOBS` overrides parallel build jobs in `scripts/build-server.sh`.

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

2. **Extension build, typecheck, and unit tests:**

   ```sh
   (cd extension && npm run build && npx tsc --noEmit && npm test)
   ```

3. **CLI break-it suite:**

   ```sh
   server/scripts/breakit.sh
   ```

4. **Containerized VS Code E2E tests:**

   ```sh
   scripts/e2e.sh mini
   ```

   Other offline scenarios: `packages`, `download`, `editor`, `lint`, `language`, `typing`, `completion`, `reading`, `format`, `rename`, `style` (plus `corpus` when `E2E_CORPUS=/path/to/dbt-project` is set). Once VS Code has been cached by a prior run, pass `E2E_NETWORK=none` to run offline. Reports and screenshots are written to `${E2E_REPORT_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/dbt-s2/reports/e2e}/<scenario>/`.

### Optional live SingleStore tests

Tests marked `#[ignore]` in `s2-adbc`, `s2-live`, and `dbt-s2` (plus `scripts/e2e.sh live` and `scripts/e2e.sh running`) require a local SingleStore instance (default container `singlestore`, or `SINGLESTORE_CONTAINER=""` for a direct client):

```sh
SINGLESTORE_ADMIN_PASSWORD=<pw> server/scripts/fixture-warehouse.sh up
server/scripts/fixture-warehouse.sh run --as ro -- cargo test --manifest-path server/Cargo.toml -p s2-live -- --ignored
SINGLESTORE_ADMIN_PASSWORD=<pw> server/scripts/fixture-warehouse.sh down
```

## Keeping generated files & goldens in sync

- **LSP TypeScript protocol types (`extension/src/generated/`):** Regenerate whenever `server/crates/s2-lsp/src/protocol.rs` or related types change:

  ```sh
  (cd server && cargo run -p s2-lsp --example export_typescript)
  ```

- **Third-party notices (`THIRD-PARTY-NOTICES.txt`):** Regenerate after any `server/Cargo.lock` change (verified by `scripts/release.sh` and CI):

  ```sh
  python3 scripts/third-party-notices.py
  python3 scripts/third-party-notices.py --check
  ```

- **Golden files (`server/fixtures/{edit,lint,live}/goldens/*.md`):** Fenced blocks inside golden Markdown files are asserted verbatim by tests; inspect failing diffs carefully rather than editing goldens blindly.

## Code style & architecture

Review `DECISIONS.md` before making structural changes. Key invariants:

- **Sync-by-default:** Everything in `server/` except `s2-engine` (`runtime.rs`) stays synchronous.
- **Read-only warehouse guarantee:** `Warehouse` (`s2-warehouse/src/guard.rs`) only accepts validated `&ReadOnlySql` queries (`query` and `describe`); never introduce mutating warehouse execution paths.
- **CLI exit codes:** Preserve the five exit codes (`0` done, `1` finding/error, `2` usage error, `3` cannot connect, `130` interrupted).
- **Lints:** `server/Cargo.toml` enforces `unsafe_code = "warn"`, `clippy::all`, `fn_params_excessive_bools`, `dbg_macro`, and `todo` under `-D warnings`.

## Release process (maintainers)

1. Bump the version consistently across `extension/package.json`, `server/Cargo.toml`, and `CHANGELOG.md` (with a `## <version>` heading), then verify:

   ```sh
   scripts/check-versions.sh <version>
   python3 scripts/third-party-notices.py --check
   ```

2. Ensure `docs/releases-repo/README.md` is up to date (and synced to `jimvekemans/dbt-s2` `README.md`).
3. Run `scripts/release.sh <version> [--publish]` (or push a `v<version>` tag for `.github/workflows/release.yml`, which requires `VSCE_PAT` and `RELEASES_TOKEN` repository secrets to publish automatically).
4. Publish the resulting thin Marketplace `.vsix` once the public GitHub release assets are live (no longer draft):

   ```sh
   (cd extension && npx --no-install vsce publish --packagePath dbt-s2-linux-x64-<version>.vsix)
   ```
