//! Engine spike: link the dbt v2 fork in-process and compile `fixtures/mini_vault` offline.
//! Prints a PASS/FAIL table for gates A-H. See FINDINGS.md.

mod catalog;
mod spans;

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use dbt_clap_core::{Cli, CliParser, CliParserFactory as _, from_lib};
use dbt_common::cancellation::{CancellationToken, CancellationTokenSource};
use dbt_common::io_args::EvalArgs;
use dbt_common::node_selector::IndirectSelection;
use dbt_common::tracing::invocation::create_invocation_attributes;
use dbt_common::tracing::{FsTraceConfigBuilder, create_root_info_span};
use dbt_common::{ErrorCode, FsResult};
use dbt_compilation::schedule::{
    DbtCustomScheduleDescription, DbtScheduleDescription, IncrementalChanges,
};
use dbt_compilation::traits::{
    CompilationCache, CompilationDriver as _, CompiledProject, TaskExecutionDriver as _,
};
use dbt_features::cli::DefaultCliParserFactory;
use dbt_features::feature_stack::{FeatureStack, FeatureStackConfig};
use dbt_features::feature_stack_builder::FeatureStackBuilder;
use dbt_features::tracing::TracingFeature;
use dbt_jinja_utils::listener::{
    DefaultJinjaTypeCheckEventListenerFactory, JinjaTypeCheckingEventListenerFactory,
};
use dbt_main::compilation::DbtProjectCompilation;
use dbt_main::{DbtCompilationDriver, DbtTaskExecutionDriver};
use dbt_tasks_core::RunTaskResults;
use sha2::{Digest, Sha256};
use tracing::Instrument as _;

use catalog::{CatalogAdapterFactory, CatalogClient};
use spans::{SpanCtxFactory, SpanRecordingFactory};

const TARGET_ROOT: &str = "/home/jim/.cache/dbt-s2/spike-target";
const GITIGNORE: &str = "target/\nlogs/\ndbt_packages/\n";
const STACK_SIZE: usize = 8 * 1024 * 1024;

thread_local! {
    static DBT_RT_GUARD: Cell<Option<dbt_runtime::SetCurrentGuard>> = const { Cell::new(None) };
}

struct Gate {
    id: &'static str,
    name: &'static str,
    pass: bool,
    note: String,
}

struct Ctx {
    fs: Arc<FeatureStack>,
    parser: CliParser,
    client: Arc<CatalogClient>,
    factory: Arc<CatalogAdapterFactory>,
    spans: Arc<SpanRecordingFactory>,
    fixture: PathBuf,
    token: CancellationToken,
    tc: Arc<dyn JinjaTypeCheckingEventListenerFactory>,
}

/// One compile + schedule + run_tasks.
struct Pass {
    compiled: Arc<dyn CompiledProject>,
    cache: Arc<dyn CompilationCache>,
    results: RunTaskResults,
    scheduled: usize,
    changes: Option<String>,
    elapsed: Duration,
}

fn main() {
    // SAFETY: before any thread is spawned.
    unsafe {
        std::env::set_var("S2_HOST", "placeholder.invalid");
        std::env::set_var("S2_USER", "placeholder");
        std::env::set_var("S2_PASSWORD", "placeholder");
        // SingleStore is an experimental adapter: allowed by default only in debug builds
        // (dbt-adapter/src/lib.rs:89-103), so release builds need this.
        std::env::set_var("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true");
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mini_vault")
        .canonicalize()
        .expect("fixture dir");
    let _ = std::fs::remove_dir_all(TARGET_ROOT);
    std::fs::create_dir_all(TARGET_ROOT).unwrap();

    // The loader appends `dbt_internal_packages/` to an existing .gitignore. Start from
    // the committed text so every run shows it, and put it back afterwards.
    let gitignore = fixture.join(".gitignore");
    std::fs::write(&gitignore, GITIGNORE).unwrap();
    let before = tree_hash(&fixture);

    let parser = DefaultCliParserFactory.create("dbt-oss", "2.0.11");
    let tracing = init_tracing(&parser, &fixture);
    let client = Arc::new(CatalogClient::mini_vault());
    let factory = Arc::new(CatalogAdapterFactory::new(client.clone()));
    let spans = Arc::new(SpanRecordingFactory::default());
    let fs: Arc<FeatureStack> = {
        let mut stack = FeatureStackBuilder::new(tracing).build();
        stack.adapter.adapter_factory = factory.clone();
        stack.task_runner.rendering_listener_factory = spans.clone();
        stack.task_runner.task_runner_ctx_factory = Arc::new(SpanCtxFactory {
            inner: stack.task_runner.task_runner_ctx_factory.clone(),
            listeners: spans.clone(),
        });
        let config = FeatureStackConfig {
            send_anonymous_usage_stats: false,
        };
        stack.configure(&config).into()
    };

    // Runtimes as in dbt-main/src/main_impl.rs:147-186.
    let dbt_rt = dbt_runtime::builder::Builder::new()
        .max_blocking_threads(dbt_runtime::builder::DEFAULT_MAX_BLOCKING_THREADS)
        .thread_stack_size(STACK_SIZE)
        .on_thread_stop(dbt_adapter::connection::close_thread_local_connection)
        .build();
    let handle = dbt_rt.handle().clone();
    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(512)
        .thread_stack_size(STACK_SIZE)
        .on_thread_start(move || {
            // SAFETY: released in on_thread_stop, as the fork does.
            let guard = unsafe { handle.enter_owned() };
            DBT_RT_GUARD.set(Some(guard));
        })
        .on_thread_stop(|| DBT_RT_GUARD.set(None))
        .build()
        .unwrap();

    let cts = CancellationTokenSource::new();
    let ctx = Ctx {
        fs,
        parser,
        client,
        factory,
        spans,
        fixture: fixture.clone(),
        token: cts.token(),
        tc: Arc::new(DefaultJinjaTypeCheckEventListenerFactory::default()),
    };
    // Spawned, not block_on'd: the fork needs the dbt blocking-pool runtime entered on the
    // thread that polls it, which on_thread_start only does for tokio workers.
    let ctx = Arc::new(ctx);
    let task = tokio_rt.spawn({
        let ctx = ctx.clone();
        async move { run(&ctx).await }
    });
    let mut gates = tokio_rt.block_on(task).expect("spike task panicked");

    let after = tree_hash(&fixture);
    let diffs: Vec<String> = before
        .keys()
        .chain(after.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|k| before.get(*k) != after.get(*k))
        .cloned()
        .collect();
    let gitignore_only = diffs.iter().all(|d| d == ".gitignore");
    let gitignore_note = if diffs.is_empty() {
        "no file changed".to_string()
    } else {
        let gi =
            std::fs::read_to_string(fixture.join(".gitignore")).unwrap_or_default();
        format!(
            "changed: {diffs:?}; .gitignore now ends {:?}",
            gi.lines().last()
        )
    };
    gates.push(Gate {
        id: "H",
        name: "fixture untouched",
        pass: gitignore_only,
        note: gitignore_note,
    });
    std::fs::write(&gitignore, GITIGNORE).unwrap();

    println!("\n{:<3} {:<44} {:<5} NOTE", "", "GATE", "");
    for g in &gates {
        println!(
            "{:<3} {:<44} {:<5} {}",
            g.id,
            g.name,
            if g.pass { "PASS" } else { "FAIL" },
            g.note
        );
    }
    // Leave the runtime the way the CLI does: no graceful shutdown wait.
    tokio_rt.shutdown_timeout(Duration::from_secs(1));
    std::mem::forget(dbt_rt);
}

/// The fork needs a tracing subscriber and a current span (span_manager.rs:481), so
/// tracing is initialised as in dbt-sa-cli/src/main.rs, quiet unless SPIKE_VERBOSE is set.
fn init_tracing(parser: &CliParser, fixture: &Path) -> TracingFeature {
    let cli = parser
        .try_parse_from(argv(fixture, "main", &[]))
        .expect("argv");
    let sys = from_lib(&cli);
    let quiet = std::env::var_os("SPIKE_VERBOSE").is_none();
    let trace_config =
        FsTraceConfigBuilder::from_io_args("dbt", parser.command_name(), &sys.io)
            .with_command(sys.command)
            .with_project_dir(cli.project_dir().as_ref())
            .with_target_path(cli.target_path().as_ref())
            .with_query_log_enabled(true)
            .with_quiet(quiet)
            .build();
    let provider = trace_config.create_config_provider();
    let handle = trace_config
        .init(Arc::clone(&provider))
        .expect("tracing init");
    TracingFeature::default()
        .with_config_provider(provider)
        .with_shutdown_handle(handle)
}

fn argv(fixture: &Path, target: &str, extra: &[&str]) -> Vec<String> {
    let fx = fixture.display().to_string();
    let mut v: Vec<String> = [
        "dbt",
        "compile",
        "--project-dir",
        &fx,
        "--profiles-dir",
        &fx,
        "--target-path",
        &format!("{TARGET_ROOT}/{target}"),
        "--log-path",
        &format!("{TARGET_ROOT}/{target}/logs"),
        "--no-send-anonymous-usage-stats",
        "--no-version-check",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if std::env::var_os("SPIKE_VERBOSE").is_none() {
        v.push("--quiet".into());
    }
    v.extend(extra.iter().map(|s| s.to_string()));
    v
}

fn eval_args(ctx: &Ctx, argv: &[String]) -> FsResult<(Box<Cli>, EvalArgs)> {
    let cli = ctx
        .parser
        .try_parse_from(argv)
        .map_err(|e| dbt_common::fs_err!(ErrorCode::InvalidArgument, "argv: {e}"))?;
    let mut arg = cli.to_eval_args(from_lib(&cli))?;
    // SPIKE_RUN_HOOKS=1 is the control for gate F: hooks on, to show the client would see them.
    let hooks = std::env::var_os("SPIKE_RUN_HOOKS").is_some();
    arg.skip_on_run_start_hooks = !hooks;
    arg.skip_post_hooks = !hooks;
    arg.skip_checkpoints = true;
    arg.io.send_anonymous_usage_stats = false;
    Ok((cli, arg))
}

async fn compile_pass(
    ctx: &Ctx,
    cli: &Cli,
    arg: &EvalArgs,
    prev: Option<Arc<dyn CompiledProject>>,
    prev_cache: Option<Arc<dyn CompilationCache>>,
) -> FsResult<Pass> {
    let span = create_root_info_span(create_invocation_attributes("dbt", arg));
    compile_pass_inner(ctx, cli, arg, prev, prev_cache)
        .instrument(span)
        .await
}

async fn compile_pass_inner(
    ctx: &Ctx,
    cli: &Cli,
    arg: &EvalArgs,
    prev: Option<Arc<dyn CompiledProject>>,
    prev_cache: Option<Arc<dyn CompilationCache>>,
) -> FsResult<Pass> {
    let start = Instant::now();
    let (compiled, jinja_env, changes) = DbtCompilationDriver::new(ctx.fs.clone())
        .compile(arg, cli, ctx.tc.clone(), prev, &ctx.token)
        .await?;
    let concrete = compiled
        .as_any()
        .downcast_ref::<DbtProjectCompilation>()
        .expect("DbtProjectCompilation");
    // The fork no longer has a `CacheChanges` schedule, which picked the impacted
    // files by path. The impacted nodes with everything up- and downstream of them
    // come close (s2-engine selects by file: `gather_changed_schedule`).
    let custom = changes.as_ref().map(|c| {
        let mut unique_ids: Vec<String> = c.impacted_nodes().iter().cloned().collect();
        unique_ids.sort_unstable();
        DbtCustomScheduleDescription {
            unique_ids,
            include_parents: true,
            include_children: true,
            indirect_selection: IndirectSelection::Eager,
        }
    });
    let desc = match &custom {
        Some(c) => DbtScheduleDescription::Custom(c),
        None => DbtScheduleDescription::Default,
    };
    let schedule = concrete
        .create_schedule(cli, arg, desc, HashSet::new(), &ctx.token)
        .await?;
    let (_run_args, results, cache) = DbtTaskExecutionDriver::new(ctx.fs.clone())
        .run_tasks(
            compiled.as_ref(),
            arg,
            cli,
            SystemTime::now(),
            jinja_env,
            &schedule,
            changes.as_ref(),
            prev_cache,
            ctx.tc.clone(),
            ctx.fs.task_runner.hooks_factory.as_ref(),
            &ctx.token,
        )
        .await?;
    Ok(Pass {
        compiled,
        cache,
        results,
        scheduled: schedule.selected_nodes.len(),
        changes: changes.as_ref().map(describe_changes),
        elapsed: start.elapsed(),
    })
}

fn describe_changes(c: &IncrementalChanges) -> String {
    format!(
        "changed_files={:?} new_files={:?} deleted_files={:?} changed_nodes={:?}",
        c.changed_files(),
        c.new_files(),
        c.deleted_files(),
        c.changed_nodes()
    )
}

fn code<'a>(r: &'a RunTaskResults, uid: &str) -> Option<&'a str> {
    r.stats.run.compiled_code.get(uid).map(|s| &**s)
}

fn print_compiled(label: &str, r: &RunTaskResults) {
    let mut keys: Vec<_> = r.stats.run.compiled_code.keys().collect();
    keys.sort();
    println!("--- {label}: compiled_code keys: {keys:?}");
}

async fn run(ctx: &Ctx) -> Vec<Gate> {
    let mut gates = vec![Gate {
        id: "A",
        name: "fork links from external workspace",
        pass: true,
        note: "this binary runs".into(),
    }];

    // ---- B: normal offline compile --------------------------------------------------------
    let (cli, arg) =
        eval_args(ctx, &argv(&ctx.fixture, "main", &[])).expect("eval args");
    let p1 = match compile_pass(ctx, &cli, &arg, None, None).await {
        Ok(p) => p,
        Err(e) => {
            gates.push(Gate {
                id: "B",
                name: "server-mode compile offline",
                pass: false,
                note: format!("{e}"),
            });
            dump_log(ctx);
            return gates;
        }
    };
    print_compiled("pass 1", &p1.results);
    let n_code = p1.results.stats.run.compiled_code.len();
    gates.push(Gate {
        id: "B",
        name: "server-mode compile offline",
        pass: n_code >= 7,
        note: format!(
            "{} ms, {} scheduled, {} compiled_code entries, adapters built by our factory: {:?}",
            p1.elapsed.as_millis(),
            p1.scheduled,
            n_code,
            ctx.factory.created_for.lock().unwrap()
        ),
    });
    let rendered_p1 = ctx.spans.take_render_counts();

    // ---- C: hub columns came from the catalog -----------------------------------------------
    let hub = code(&p1.results, "model.mini_vault.hub_customer").unwrap_or("");
    println!("--- hub_customer compiled:\n{hub}");
    let asked = ctx
        .client
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.starts_with("get_columns(") && l.contains("hub_customer"))
        .cloned()
        .collect::<Vec<_>>();
    gates.push(Gate {
        id: "C",
        name: "hub columns derived from catalog",
        pass: hub
            .contains("substring_index(customer_bk, '|', 1) as customer_bk_system"),
        note: format!("client saw {asked:?}"),
    });

    // ---- G: compiled SQL in memory + spans --------------------------------------------------
    gates.push(span_gate(ctx, &p1.results, &rendered_p1));

    // ---- D (first half): incremental branch --------------------------------------------------
    let inc = code(&p1.results, "model.mini_vault.fct_orders")
        .unwrap_or("")
        .to_string();
    println!("--- fct_orders (normal):\n{inc}");

    // ---- E: compile(prev) ---------------------------------------------------------------------
    let mut e_notes = Vec::new();
    let mut e_pass = true;
    // idle
    match compile_pass(
        ctx,
        &cli,
        &arg,
        Some(p1.compiled.clone()),
        Some(p1.cache.clone()),
    )
    .await
    {
        Err(e) => {
            e_pass &= e.code == ErrorCode::NoFilesChanged;
            e_notes.push(format!("idle -> Err({:?}: {})", e.code, e));
        }
        Ok(p) => {
            e_pass = false;
            e_notes.push(format!("idle -> Ok({:?})", p.changes));
        }
    }
    ctx.spans.take_render_counts();
    // touch one model
    let touched = ctx.fixture.join("models/marts/dim_customer.sql");
    let f = std::fs::File::options().write(true).open(&touched).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(2))
        .unwrap();
    drop(f);
    let mut latest = p1.compiled.clone();
    match compile_pass(
        ctx,
        &cli,
        &arg,
        Some(p1.compiled.clone()),
        Some(p1.cache.clone()),
    )
    .await
    {
        Ok(p) => {
            let rendered = ctx.spans.take_render_counts();
            let mut models: Vec<_> = rendered
                .keys()
                .map(|k| k.display().to_string())
                .filter(|k| k.ends_with(".sql"))
                .collect();
            models.sort();
            e_pass &= models.len() == 1 && models[0].ends_with("dim_customer.sql");
            e_notes.push(format!(
                "touch dim_customer -> Ok, {} ms, scheduled {}, rendered {:?}, {}",
                p.elapsed.as_millis(),
                p.scheduled,
                models,
                p.changes.unwrap_or_default()
            ));
            print_compiled("touch pass", &p.results);
            latest = p.compiled.clone();
        }
        Err(e) => {
            e_pass = false;
            e_notes.push(format!("touch -> Err({:?}: {})", e.code, e));
        }
    }
    // add a file
    let added = ctx.fixture.join("models/marts/zz_added.sql");
    std::fs::write(&added, "select 1 as one\n").unwrap();
    match compile_pass(ctx, &cli, &arg, Some(latest), None).await {
        Err(e) => e_notes.push(format!("add file -> Err({:?}: {})", e.code, e)),
        Ok(p) => e_notes.push(format!("add file -> Ok({:?})", p.changes)),
    }
    std::fs::remove_file(&added).unwrap();
    ctx.spans.take_render_counts();
    gates.push(Gate {
        id: "E",
        name: "compile(prev): idle / touch / add",
        pass: e_pass,
        note: e_notes.join(" | "),
    });

    // ---- F: on-run-end hook did not run -------------------------------------------------------
    let statements: Vec<String> = ctx
        .client
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.starts_with("execute"))
        .cloned()
        .collect();
    let hook_ran = statements.iter().any(|s| s.contains("run_audit"));
    let hook_stats: Vec<String> = p1
        .results
        .stats
        .run
        .stats
        .iter()
        .map(|s| s.unique_id.clone())
        .filter(|u| u.contains("hook") || u.contains("on-run"))
        .collect();
    gates.push(Gate {
        id: "F",
        name: "on-run-end hook did not run",
        pass: !hook_ran,
        note: format!(
            "{} statements reached the client, none mention run_audit: {}; hook stats: {hook_stats:?}",
            statements.len(),
            !hook_ran
        ),
    });

    // ---- D (second half): --full-refresh in a separate target --------------------------------
    let d_gate = match eval_args(
        ctx,
        &argv(
            &ctx.fixture,
            "full_refresh",
            &[
                "--full-refresh",
                "--select",
                "config.materialized:incremental",
            ],
        ),
    ) {
        Err(e) => Gate {
            id: "D",
            name: "incremental: both branches",
            pass: false,
            note: format!("{e}"),
        },
        Ok((cli2, arg2)) => match compile_pass(ctx, &cli2, &arg2, None, None).await {
            Err(e) => Gate {
                id: "D",
                name: "incremental: both branches",
                pass: false,
                note: format!("full-refresh pass: {e}"),
            },
            Ok(p2) => {
                let fr = code(&p2.results, "model.mini_vault.fct_orders")
                    .unwrap_or("")
                    .to_string();
                println!("--- fct_orders (--full-refresh):\n{fr}");
                print_compiled("full-refresh pass", &p2.results);
                let normal_ok = inc.contains("select max(order_ts) from")
                    && !inc.contains("2020-01-01");
                let fr_ok =
                    fr.contains("'2020-01-01'") && !fr.contains("max(order_ts)");
                Gate {
                    id: "D",
                    name: "incremental: both branches",
                    pass: normal_ok && fr_ok,
                    note: format!(
                        "normal pass incremental branch: {normal_ok}; full-refresh pass ({} ms, {} scheduled) other branch: {fr_ok}",
                        p2.elapsed.as_millis(),
                        p2.scheduled
                    ),
                }
            }
        },
    };
    gates.push(d_gate);
    gates.sort_by_key(|g| g.id);
    dump_log(ctx);
    gates
}

fn span_gate(
    ctx: &Ctx,
    results: &RunTaskResults,
    rendered: &std::collections::HashMap<PathBuf, usize>,
) -> Gate {
    let mut names: Vec<_> = rendered.keys().map(|k| k.display().to_string()).collect();
    names.sort();
    println!("--- listener renders (pass 1): {names:?}");
    let rel = "models/raw_vault/sat_customer_details.sql";
    let template = std::fs::read_to_string(ctx.fixture.join(rel)).unwrap();
    let compiled = code(results, "model.mini_vault.sat_customer_details").unwrap_or("");
    let Some((path, s)) = ctx.spans.spans_for_suffix(rel) else {
        return Gate {
            id: "G",
            name: "in-memory SQL + spans",
            pass: false,
            note: "no spans recorded".into(),
        };
    };
    let slice =
        |t: &str, a: u32, b: u32| t.get(a as usize..b as usize).map(str::to_string);
    let raw = &s.macro_spans.raw_source_spans;
    let ok = raw
        .iter()
        .filter(|(src, exp)| {
            slice(&template, src.start_offset, src.end_offset).is_some()
                && slice(&template, src.start_offset, src.end_offset)
                    == slice(compiled, exp.start_offset, exp.end_offset)
        })
        .count();
    for (src, exp) in raw.iter().filter(|(src, exp)| {
        slice(&template, src.start_offset, src.end_offset)
            != slice(compiled, exp.start_offset, exp.end_offset)
    }) {
        println!(
            "    mismatch: template[{}..{}]={:?} compiled[{}..{}]={:?}",
            src.start_offset,
            src.end_offset,
            slice(&template, src.start_offset, src.end_offset),
            exp.start_offset,
            exp.end_offset,
            slice(compiled, exp.start_offset, exp.end_offset)
        );
    }
    let macro_items: Vec<String> = s
        .macro_spans
        .items
        .iter()
        .map(|(src, exp)| {
            format!(
                "{:?} -> {}..{}",
                slice(&template, src.start_offset, src.end_offset).unwrap_or_default(),
                exp.start_offset,
                exp.end_offset
            )
        })
        .collect();
    println!(
        "--- spans for {}:\n    macro items: {macro_items:#?}",
        path.display()
    );
    for model in [
        rel,
        "models/marts/dim_customer.sql",
        "models/marts/fct_orders.sql",
    ] {
        print_ref_spans(ctx, model);
    }
    Gate {
        id: "G",
        name: "in-memory SQL + spans",
        pass: !compiled.is_empty() && !raw.is_empty() && ok == raw.len(),
        note: format!(
            "{rel}: compiled_code {} bytes; macro spans {}, literal spans {} ({ok} verify by text equality), ref/source/this {}",
            compiled.len(),
            s.macro_spans.items.len(),
            raw.len(),
            s.ref_source_this.len()
        ),
    }
}

/// ref/source/this spans are raw byte ranges of the whole `{{ ... }}` (or bare `this`) in
/// the template where it was written: for a call inside a macro that is the macro file,
/// and the span does not say which file.
fn print_ref_spans(ctx: &Ctx, model: &str) {
    let Some((_, s)) = ctx.spans.spans_for_suffix(model) else {
        return;
    };
    let mut files = vec![model.to_string()];
    for e in walkdir::WalkDir::new(ctx.fixture.join("macros"))
        .into_iter()
        .filter_map(Result::ok)
    {
        if e.file_type().is_file() {
            files.push(
                e.path()
                    .strip_prefix(&ctx.fixture)
                    .unwrap()
                    .display()
                    .to_string(),
            );
        }
    }
    for (a, b) in &s.ref_source_this {
        let hits: Vec<String> = files
            .iter()
            .filter_map(|f| {
                let t = std::fs::read_to_string(ctx.fixture.join(f)).ok()?;
                let text = t.get(*a as usize..*b as usize)?;
                let inner = text
                    .trim_start_matches("{{")
                    .trim_start_matches('-')
                    .trim_start();
                let plausible = ["ref(", "source(", "this"]
                    .iter()
                    .any(|k| inner.starts_with(k));
                plausible.then(|| format!("{f}: {text:?}"))
            })
            .collect();
        println!("    {model} ref/source/this [{a}..{b}] -> {hits:?}");
    }
}

fn dump_log(ctx: &Ctx) {
    let log = ctx.client.log.lock().unwrap();
    let path = format!("{TARGET_ROOT}/client-log.txt");
    let _ = std::fs::write(&path, log.join("\n"));
    println!("--- catalog client: {} calls, written to {path}", log.len());
}

fn tree_hash(root: &Path) -> BTreeMap<String, String> {
    walkdir::WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() || e.file_type().is_dir())
        .map(|e| {
            let rel = e.path().strip_prefix(root).unwrap().display().to_string();
            let digest = if e.file_type().is_dir() {
                "dir".to_string()
            } else {
                format!("{:x}", Sha256::digest(std::fs::read(e.path()).unwrap()))
            };
            (rel, digest)
        })
        .collect()
}
