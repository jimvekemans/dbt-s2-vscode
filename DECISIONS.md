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

## Migrations agreed (in this order)

1. Done 2026-12-08 (`m1-house-style`): exit codes 0/1/2/3/130 mapped in one place in `main`, and a help contract test over every flag and
   environment variable.
2. Done 2026-12-08: clippy lints `fn_params_excessive_bools`, `dbg_macro`, `todo`; the four boolean parameters become enums.
3. Environment reads gathered into one value built in `main` and passed down.
4. Typed errors instead of `Result<_, String>` in `s2-lsp`, `s2-sql`, `s2-refactor`, one crate at a time.
   `s2-lsp` done 2026-12-08 (`s2-lsp/src/errors.rs`); `s2-sql` and `s2-refactor` to go.
5. Named-field structs for functions with six or more positional parameters; `rename`'s dry run as a
   writer swap.
