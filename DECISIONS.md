# Project Decisions

Where dbt S2 departs from the Rust house style (`rust-building-blocks`) on purpose, and why. New code
follows the house style; a departure not listed here is drift to fix.

| Date | Topic | Decision | Rationale |
|---|---|---|---|
| 2026-12-08 | Async runtime (opt-out) | One `tokio` runtime, confined to `s2-engine` (`runtime.rs`). Everything else, the language server included, stays sync. | The embedded dbt v2 engine exposes an async API and needs its worker threads. The language server is a threaded sync loop and needs no runtime. |
| 2026-12-08 | Process-wide statics in the engine (opt-out) | `NOTES`, `REPORTED`, `TOKIO`, `TRACING`, `TRACING_SETUP` and the `thread_local!` caches in `s2-engine` stay. | The engine reaches us through global tracing and thread-bound task state, so a per-call context cannot hold them. A new static outside `s2-engine` needs an entry here. |
| 2026-12-08 | Read-only warehouse port (variation) | `Warehouse` has `query` and `describe` over `&ReadOnlySql` and no `execute`. | dbt S2 never changes the warehouse. The guard in `s2-warehouse/src/guard.rs` is the safety property; ADBC stays the only driver path. |
| 2026-12-08 | Logging facade (opt-out) | `kit-log` instead of a `tracing` subscriber; `s2-engine` emits `tracing` events for the engine's own subscriber. | The dbt engine owns the global `tracing` subscriber; a second one would collide. |
| 2026-12-08 | Secret type (opt-out) | `s2_warehouse::Secret` and the redaction in `s2-adbc/src/errors.rs` instead of `secrecy::SecretString`. | It hides Debug and Display and is covered by tests. Revisit if zeroize-on-drop is wanted. |
| 2026-12-08 | CLI configuration (opt-out) | Flags plus `DBT_S2_*` environment variables; dbt's `profiles.yml` and the VS Code settings are the third key. No dbt S2 config file. | Connection details belong to the user's dbt profile; a second config file would drift from it. |
| 2026-12-08 | Signatures dictated by the dbt engine (opt-out) | `AdapterFactory::create_adapter` (11 parameters) and other traits of the engine keep their signatures. | The signature belongs to `dbt-adapter`, not to dbt S2. |
| 2026-12-08 | Dependency `signal-hook` (added) | `bins/dbt-s2` uses `signal-hook` to turn Ctrl-C into exit code 130. | Its core `signal-hook-registry` was already in the tree through `tokio`; a hand-written handler would need `unsafe` libc calls. |
| 2026-12-08 | Preview as adapter swap (confirmed) | Warehouse previews use the `PrintSqlWarehouse` and `LoggedWarehouse` decorators. The `dry_run` branch in `rename` is the one inline branch, to be migrated. | Reads pass through; the decorators capture statements. |
| 2026-12-09 | Hidden `--output editor` of `dbt-s2 relations` (variation) | The value is hidden (`hide = true`), so neither `--help` nor `help relations` lists it. It prints the list as `json` does and, besides, where the target connects with its password in the clear. On a terminal it is refused with a usage error (exit 2) before any work. | It is the pipe between the server and its own child: the engine holds one project per process, and the server needs the password to connect to another target. Elsewhere the password stays a `Secret`. In the help it would read as a feature to script; the help contract test walks flags, variables and subcommands, not values, so it stays green. The child's failure text is built from its standard error only and the server never logs its standard output. A redirect to a file still works; no guard is added for it. |
| 2026-12-09 | Look-up errors in `s2-lsp`, not in the binary | The causes of a failed `dbt-s2 relations` child are variants of `s2-lsp`'s `SharedBuildError`, which the binary returns straight to the connector port. | The binary has no `thiserror` dependency and gets none; the port's error type is the library's. A missing target is told by its name and its profile alone; every other failure keeps the child's last line. |
| 2026-12-09 | Target names stay `String` (review S3, left) | No `TargetName` newtype. `ReadCount` carries the count of whole reads in the run-on-another-target code only; `State.full_reads` and the older jobs stay `u64`. `run_scratch(job, live, statement, kept)` keeps its four positionals. | A target name never sits next to another string in the new signatures. The counter is crate-wide: moving it is some twenty edits in six files for no new check. The four of `run_scratch` have four different types, and the statement is a parameter because it is the one filled in with the other target's names. |
| 2026-12-09 | One session test for running on another target (review C3, left) | `a_scratch_statement_runs_on_another_target_over_its_own_connection` stays one test. | Consent, drift, refusal, reuse and offline closing are steps of one live session, each depending on the connections the one before left. `run_target.rs` now has unit tests for the single behaviours. |
| 2026-12-09 | Fallback target keeps its failure (review C4, left in `SharedBuilds`) | Only `RunTargets` asks a failed look-up again; `SharedBuilds` still keeps a failure until the next whole read. | `a_failing_shared_build_is_asked_once` states it, and the warning is logged once per kept failure. |

## Migrations agreed (in this order)

1. Done 2026-12-08 (`m1-house-style`): exit codes 0/1/2/3/130 mapped in one place in `main`, and a help contract test over every flag and
   environment variable.
2. Done 2026-12-08: clippy lints `fn_params_excessive_bools`, `dbg_macro`, `todo`; the four boolean parameters become enums.
3. Environment reads gathered into one value built in `main` and passed down.
4. Typed errors instead of `Result<_, String>` in `s2-lsp`, `s2-sql`, `s2-refactor`, one crate at a time.
   `s2-lsp` done 2026-12-08 (`s2-lsp/src/errors.rs`); `s2-sql` and `s2-refactor` to go. The binary's
   `relations.rs` done 2026-12-09; `actual.rs` and the clap value parsers of `cli.rs` still return `String`.
5. Named-field structs for functions with six or more positional parameters; `rename`'s dry run as a
   writer swap.
