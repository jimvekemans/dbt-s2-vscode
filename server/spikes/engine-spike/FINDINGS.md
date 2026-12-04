# engine-spike: findings

Goal: prove that a Rust process can link the dbt v2 fork in-process and compile a
SingleStore project fully offline, with compiled SQL and source-map spans in memory.

Fork: `https://github.com/jimvekemans/dbt` @ `47296345b0ddbbf4a9e7e4f2f5d3510884575dd5`
(branch `feat/backfill-hardening-pr`). All `file:line` references below are into that commit.

Run: `cd server && cargo run -p engine-spike` (or `--release`). `SPIKE_VERBOSE=1` turns on
the fork's console output; `SPIKE_RUN_HOOKS=1` is the control run for gate F (hooks on).

## Result (debug and release builds alike)

| Gate | What | Result | Evidence |
|---|---|---|---|
| A | Fork links and builds from this workspace | PASS | git-rev deps, mirrored `[patch.crates-io]`, lock seeded from the fork |
| B | Server-mode compile offline with our `AdapterFactory` | PASS | 8/8 models in `compiled_code`; our factory built 1 SingleStore adapter |
| C | Hub SQL uses columns from our catalog | PASS | client log `get_columns(raw_vault.raw_vault.hub_customer) -> 4 columns`; SQL has `substring_index(customer_bk, '\|', 1) as customer_bk_system` |
| D | Incremental: both branches | PASS | normal pass renders `max(order_ts) from \`analytics\`.\`fct_orders\``; `--full-refresh --select config.materialized:incremental` with its own target renders `>= '2020-01-01'` |
| E | `compile(prev)` | PASS | idle -> `Err(NoFilesChanged)`; touch -> `Ok`, only `dim_customer.sql` re-rendered; add file -> `Err(CacheError)` |
| F | on-run-end hook did not run | PASS | 0 statements reached `SidecarClient::execute`. Control (`SPIKE_RUN_HOOKS=1`): the hook's `insert into raw_vault.run_audit ...` does reach `execute` (once per pass) |
| G | Compiled SQL in memory + spans | PASS | `sat_customer_details`: 2 macro spans, 10 literal-text spans, all 10 satisfy template slice == compiled slice; 2 ref/source spans |
| H | Fixture untouched | PASS | only change: `.gitignore` gets `dbt_internal_packages/` appended (the spike resets `.gitignore` before and restores it after, so every run shows it) |

## Build facts

- Dependencies: git rev over https works (first fetch with `CARGO_NET_GIT_FETCH_WITH_CLI=true`).
  Path deps were not needed.
- `server/Cargo.toml` mirrors the fork's `[patch.crates-io]` (fork `Cargo.toml:126-186`)
  verbatim. The 4 `datafusion*` patches warn "not used in the crate graph" (harmless: nothing
  we pull depends on datafusion).
- `Cargo.lock` seeded from the fork's lock; cargo then pruned it (-1824/+199 lines: unused
  packages dropped, fork crates switched from path to git source). Versions stay pinned.
- Dev profile mirrored from the fork (`split-debuginfo = "unpacked"`, deps at `opt-level = 1`).
  Release profile is cargo's default (the fork's thin-LTO/codegen-units=1 profile not copied).
- `dbt-main` with `default-features = false` (drops `embed-ui`, the docs UI bundle).
- Machine: 20 cores, 30 GB RAM, toolchain 1.96, edition 2024.
- Cold dev build incl. git fetch: **3 min 25 s, 710 crates**. Cold release build (deps already
  fetched): **3 min 1 s**. Rebuild after editing the spike: ~3-5 s.
- Binary size: dev **503,619,872 B** (+ separate `.dwo`), release **194,441,424 B**,
  release stripped **156,547,744 B**.

## Runtime facts

- Full compile of the 8-model fixture (load + parse + resolve + render: `compile` +
  `create_schedule` + `run_tasks`): **~100-136 ms dev, ~70 ms release**, in-process, cold.
  Idle `compile(prev)` ~8 ms; touched-file recompile 70-100 ms; 1-node full-refresh pass
  67-97 ms. Whole process (5 passes): 0.33 s dev, 0.23 s release.
- **Release builds refuse SingleStore** unless `DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true`:
  `experimental_adapters_allowed()` defaults to `cfg!(debug_assertions)`
  (`crates/dbt-adapter/src/lib.rs:89-103`, gate in `enforce_adapter_gating`, `:106-136`).
  The error is `Configuration Error: The 'singlestore' adapter is not yet supported by dbt`.
  The spike sets the variable at startup; the real engine must too.
- stdout with `--quiet`: release: nothing from the fork. Dev: `debug:warning=static analysis
  for adapter: SingleStore is disabled` once per compile, a bare `println!` under
  `#[cfg(debug_assertions)]` (`crates/dbt-common/src/io_args.rs:824-829`). The same code
  forces `static_analysis = Off` for SingleStore: the fork does no SQL analysis of it, so
  `with (materialize = off)` is never parsed.
- stdout without `--quiet`: `Loading profiles.yml`, `Using 4 threads (target: dev)`, and an
  `Execution Summary` block per compile. stderr: nothing.
- Files written: only under `--target-path`: `compiled/`, `ephemeral/<model>.sql`
  (ephemeral bodies, from `inject_and_persist_ephemeral_models_for_adapter`),
  `generic_tests/`, `snapshots/`, `semantic_manifest.json`; under `--log-path`: `dbt.log`
  (~15 KB) and an empty `query_log.sql`. In the project: only the `.gitignore` line
  (`crates/dbt-loader/src/loader.rs:264-276`). Internal packages load embedded
  (`InternalPackageMode::Embedded`, default): no `dbt_internal_packages/` dir is created.
- Tracing is process-global: initialised once, so later passes log to the first pass's
  `--log-path` even with a different `--target-path`.

## Exact wiring (what the real `s2-engine` should copy)

### 1. Runtimes (copy of `crates/dbt-main/src/main_impl.rs:147-186`)

```rust
let dbt_rt = dbt_runtime::builder::Builder::new()
    .max_blocking_threads(dbt_runtime::builder::DEFAULT_MAX_BLOCKING_THREADS) // 48
    .thread_stack_size(8 * 1024 * 1024)
    .on_thread_stop(dbt_adapter::connection::close_thread_local_connection)
    .build();
// tokio multi-thread, 8 MB stacks, max_blocking_threads(512),
// on_thread_start: `unsafe { handle.enter_owned() }` stored in a thread_local
//   Cell<Option<dbt_runtime::SetCurrentGuard>>; on_thread_stop: set it to None.
// (on_tokio_thread_start/stop and FS_DEFAULT_* are private in dbt-main: copied.)
```

**Gotcha:** the engine future must run on a tokio *worker* (`tokio_rt.spawn(fut)`, then
`block_on(join_handle)`). `tokio_rt.block_on(fut)` polls on the main thread, which never
entered the dbt runtime, and panics in `set_runtime_max_parallelism`
(`crates/dbt-main/src/compilation.rs:2593`, "there is no blocking-pool runtime set").

### 2. Tracing (mandatory)

Without a subscriber and a current span, `run_tasks` panics: `SpanManager::new_empty`
expects `Span::current().id()` (`crates/dbt-tasks-core/src/span_manager.rs:481`, "Span
manager must be created within a span"). `TracingFeature::default()` (noop provider) is not
enough. Copy of `crates/dbt-sa-cli/src/main.rs:18-40`:

```rust
let cli = parser.try_parse_from(&argv)?;          // Box<Cli>
let sys = dbt_clap_core::from_lib(&cli);          // SystemArgs (also re-exported as dbt_main::from_lib)
let trace_config = dbt_common::tracing::FsTraceConfigBuilder::from_io_args("dbt", parser.command_name(), &sys.io)
    .with_command(sys.command)
    .with_project_dir(cli.project_dir().as_ref())
    .with_target_path(cli.target_path().as_ref())
    .with_query_log_enabled(true)
    .with_quiet(true)
    .build();
let provider = trace_config.create_config_provider();
let handle = trace_config.init(Arc::clone(&provider))?;     // once per process
let tracing = dbt_features::tracing::TracingFeature::default()
    .with_config_provider(provider).with_shutdown_handle(handle);
```

Each compile runs inside a root span, as `setup_and_execute_fs` does
(`crates/dbt-main/src/dbt_lib.rs:251`):

```rust
let span = dbt_common::tracing::create_root_info_span(
    dbt_common::tracing::invocation::create_invocation_attributes("dbt", &eval_arg));
compile_pass(...).instrument(span).await   // tracing::Instrument
```

### 3. Feature stack

```rust
let parser = dbt_features::cli::DefaultCliParserFactory.create("dbt-oss", "2.0.11"); // dbt_clap_core::CliParserFactory
let mut stack: Box<FeatureStack> = FeatureStackBuilder::new(tracing).build();
stack.adapter.adapter_factory = Arc::new(CatalogAdapterFactory::new(client));    // pub field
stack.task_runner.rendering_listener_factory = spans.clone();                     // not read, see 7
stack.task_runner.task_runner_ctx_factory = Arc::new(SpanCtxFactory {
    inner: stack.task_runner.task_runner_ctx_factory.clone(), listeners: spans.clone() });
let fs: Arc<FeatureStack> = stack.configure(&FeatureStackConfig { send_anonymous_usage_stats: false }).into();
```

`FeatureStackBuilder::build` already sets `version_check_enabled(false)` and
`SidecarFeature { factory: None }`.

### 4. Args

```
dbt compile --project-dir P --profiles-dir P --target-path T --log-path T/logs
  --no-send-anonymous-usage-stats --no-version-check --quiet [--full-refresh --select ...]
```

```rust
let cli: Box<Cli> = parser.try_parse_from(&argv)?;        // Result<_, clap::Error>
let mut arg: EvalArgs = cli.to_eval_args(from_lib(&cli))?; // creates T, validates P
arg.skip_on_run_start_hooks = true;
arg.skip_post_hooks = true;          // this is what skips on-run-end (dbt-tasks-sa/src/task_runner.rs:115-125)
arg.skip_checkpoints = true;
arg.io.send_anonymous_usage_stats = false;
```

`arg.local_execution_backend` stays `Remote` (`Execute::Remote`). `init_env_before_parse()`
is not called (it loads `.env` from the cwd). Env set before any thread starts:
`DBT_ALLOW_EXPERIMENTAL_ADAPTERS=true` and the profile's `env_var()` inputs.

### 5. Compile, schedule, run

```rust
use dbt_compilation::traits::{CompilationDriver as _, TaskExecutionDriver as _};
let tc: Arc<dyn JinjaTypeCheckingEventListenerFactory> =
    Arc::new(DefaultJinjaTypeCheckEventListenerFactory::default());

// -> FsResult<(Arc<dyn CompiledProject>, JinjaEnv, Option<DbtProjectCompilationCacheChanges>)>
let (compiled, jinja_env, changes) = dbt_main::DbtCompilationDriver::new(fs.clone())
    .compile(&arg, &cli, tc.clone(), prev /* Option<Arc<dyn CompiledProject>> */, &token).await?;

// create_schedule is not on the CompiledProject trait: downcast to the public concrete type.
let concrete = compiled.as_any().downcast_ref::<dbt_main::compilation::DbtProjectCompilation>().unwrap();
let desc = match &changes {
    Some(c) => DbtScheduleDescription::CacheChanges(c),   // dbt_compilation::schedule
    None => DbtScheduleDescription::Default,
};
let schedule: Schedule<String> = concrete.create_schedule(&cli, &arg, desc, HashSet::new(), &token).await?;

// -> FsResult<(Arc<RunTasksArgs>, RunTaskResults, Arc<dyn CompilationCache>)>
let (_, results, cache) = dbt_main::DbtTaskExecutionDriver::new(fs.clone()).run_tasks(
    compiled.as_ref(), &arg, &cli, SystemTime::now(), jinja_env, &schedule,
    changes.as_ref(), prev_cache /* Option<Arc<dyn CompilationCache>> */, tc.clone(),
    fs.task_runner.hooks_factory.as_ref(), &token).await?;

// HashMap<String, Arc<str>> keyed by unique_id; includes injected ephemeral CTEs.
let sql = &results.stats.run.compiled_code["model.mini_vault.hub_customer"];
```

Token: `dbt_common::cancellation::CancellationTokenSource::new().token()`.
`write_metadata` was not called; nothing needed it.

### 6. Offline adapter (`src/catalog.rs`)

`AdapterFactory::create_adapter(&self, adapter_type: AdapterType, config: dbt_yaml::Mapping,
type_ops_factory: Arc<dyn TypeOpsFactory>, replay_mode: Option<ReplayMode>, flags:
BTreeMap<String, minijinja::Value>, schema_cache: Option<Arc<dyn SchemaStoreTrait>>,
quoting: ResolvedQuoting, query_comment: Option<QueryComment>, token: CancellationToken,
cloud_config: Option<&ResolvedCloudConfig>, threads: Option<usize>) -> FsResult<Arc<Adapter>>`
(trait at `crates/dbt-adapter/src/adapter/adapter_factory.rs:63`) builds exactly what
`build_adapter` builds for the sidecar case (`crates/dbt-compilation/src/core.rs:825-840`):

```rust
let engine = SidecarEngine::new(adapter_type, Backend::DuckDBExtended, client, quoting,
    AdapterConfig::default(), type_ops_factory.create(adapter_type), self.stmt_splitter(),
    QueryCommentConfig::from_query_comment(None, adapter_type, false, None),
    Arc::new(RelationCache::default()));
let adapter_impl = AdapterImpl::new(Arc::new(engine) as Arc<dyn AdapterEngine>, schema_cache);
Arc::new(Adapter::new(Arc::new(adapter_impl), None, token))
```

`stmt_splitter` and `create_relation_from_node` delegate to `DefaultAdapterFactory`.
`AdapterConfig::default()` (as `build_adapter` does), so profile credentials never reach the
adapter. The factory was called **once per compile** (the parse phase does not use it).
Because `build_adapter` only reaches the factory on its last branch, this works only while
introspection is on and `Execute::Remote`.

`SidecarClient` (`dbt_adapter::engine::SidecarClient`, trait at
`crates/dbt-adapter-engine/src/sidecar_client.rs:43`): `execute -> Ok(None)`,
`new_connection -> Ok(Box::new(dbt_adapter_engine::noop_connection::NoopConnection))`,
`shutdown -> Ok(())`, plus `get_relation_type`, `get_columns`, `list_relations`. Every call
of a full run:

```
new_connection(Some("model.mini_vault.fct_orders"))
list_relations(analytics.) -> 7            # schema arrives EMPTY for SingleStore
get_relation_type(raw_vault.raw_vault.hub_customer) -> Some(Table)
get_columns(raw_vault.raw_vault.hub_customer) -> 4 columns
new_connection(Some("model.mini_vault.fct_orders"))   # full-refresh pass
list_relations(analytics.) -> 7
```

- SingleStore relations copy the database into the schema
  (`crates/dbt-adapter/src/relation/relation_impl.rs:369-373`), so `get_columns` receives
  `raw_vault.raw_vault.hub_customer`, built by `sidecar_relation_name` (DuckDB identifier
  rules: a part may be double-quoted). `list_relations` receives `("analytics", "")`.
- `get_columns_in_relation` asks `get_relation_type` first and returns no columns for
  `None` (`adapter_impl.rs:2571-2600`).
- `is_incremental()` / `{{ this }}` existence came from **`list_relations`** (cached per
  schema), not `get_relation_type`. The client must return complete lists.
- `ColumnInfo { name: String, data_type: String }` (`dbt_adapter_engine::sidecar_client`).
- Rendered relations are backticked: `` `raw_vault`.`hub_customer` ``.

### 7. Spans (`src/spans.rs`)

- **Blocker + workaround:** `FeatureStack.task_runner.rendering_listener_factory` is never
  read by the fork. The task runner takes its factory from
  `TaskRunnerCtxFactory::rendering_listener_factory()`
  (`crates/dbt-tasks-core/src/context_factory.rs:69`), and the default implementation,
  `DefaultTaskRunnerCtxFactory`, is private (`crates/dbt-features/src/feature_stack_builder.rs:41`).
  Workaround: `SpanCtxFactory` wraps the existing `Arc<dyn TaskRunnerCtxFactory>`, overrides
  `rendering_listener_factory()`, delegates `sources_extractor`, `sql_rewriter` and
  `build_node_hashes`; the trait's default `build` picks up our factory.
- **Blocker + workaround:** `DefaultRenderingEventListenerFactory::create_listeners_with_tracker`
  always calls `.without_raw_source_spans()` (`crates/dbt-jinja-utils/src/listener.rs:138`).
  Our factory creates `DefaultRenderingEventListener::with_tracker(quiet,
  Rc::new(OutputTrackerLocation::default()))` itself (raw spans on by default), clones
  `macro_spans` (`minijinja::MacroSpans { items, raw_source_spans }`, both
  `Vec<(Span, Span)>`) and `ref_source_this_spans: Vec<(u32, u32)>` in `destroy_listener`,
  then forwards to an inner `DefaultRenderingEventListenerFactory` so the fork's
  `drain_macro_spans` / `drain_ref_source_this_spans` keep working. With raw spans on, the
  fork's own pipeline still compiles fine.
- Listener key: the project-relative path, e.g. `models/raw_vault/sat_customer_details.sql`.
- Literal-text spans: `(source Span, expanded Span)`, byte `start_offset`/`end_offset`, one
  pair per line of raw template text. For `sat_customer_details` all 10 verify against
  `compiled_code` by text equality (that model has no ephemeral injection or rewrite).
- Macro spans (`items`): one pair per top-level `{{ ... }}` in the model (source span in the
  model, expanded range in the output).
- **Surprise:** `ref_source_this` spans are the byte range of the whole `{{ ... }}` (or a bare
  `this`) **in whatever template contains it, without saying which file.** In
  `sat_customer_details` both index `macros/import_dependencies.sql`
  (`{{ source(parts[0], parts[1]) }}`, `{{ ref(dep) }}`); in `fct_orders` three are the
  `this.database/schema/table` inside the internal `is_incremental` macro and one is the
  model's own `{{ this }}`. Verify each against the model text before trusting it.
- Render cache: in the touched-file recompile only `dim_customer.sql` reached the
  listeners; the 3 upstream nodes in that schedule came from the compiled-SQL cache
  (`dbt-tasks-sa/src/renderable/renderable/default.rs:60`, no listener events).

## `compile(prev)` behaviour (gate E)

- Idle: `Err(FsError { code: ErrorCode::NoFilesChanged, .. })` "No files changed", ~8 ms.
  An `Err`, not `Ok`: match on `e.code`.
- One model touched (mtime only): `Ok`; `changes`: `changed_files={models/marts/dim_customer.sql}`,
  `changed_nodes={model.mini_vault.dim_customer}`, `new_files`/`deleted_files` empty. The
  `CacheChanges` schedule held 4 nodes (the node plus its upstream); `compiled_code` had
  those 4; only 1 was re-rendered. `prev_cache` = the previous pass's `CompilationCache`.
- File added: `Err(CacheError: "File count changed in package 'mini_vault' kind 'ModelPaths'
  ...")`. The kind named varies between runs (`ModelPaths`/`DocsPaths`, HashMap order). Fall
  back to a full compile with `prev = None`.
- `load_cache` requires the target dir to exist (`dbt-compilation/src/core.rs:405`).

## Incremental models (gate D)

Second pass: its own argv with `--full-refresh --select config.materialized:incremental` and
its own `--target-path`, `prev = None`, same process, same feature stack. No global-state
conflict was observed (only the log path stays the first one's). 1 node scheduled.

## Not verified

- A project with `packages.yml` (auto-install writes `dbt_packages/` into the project and
  uses the network).
- Seeds, snapshots, tests, Python models; `run_query` results (our `execute` returns
  nothing, so `run_query` gets an empty result).
- Deleting a file, or editing a macro/YAML, under `compile(prev)` (expected `CacheError` per
  `core.rs:302-413`, not exercised).
- Cancellation, concurrency of two compiles, memory use, Windows/macOS.
- The fork's release profile (thin LTO, codegen-units=1): size and build time not measured.
