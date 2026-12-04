//! Process-wide runtimes and tracing, built as `dbt-main/src/main_impl.rs:147-186`
//! builds them. Both are global in the fork, so they are created once per process.

use std::cell::Cell;
use std::future::Future;
use std::sync::{Arc, OnceLock};

use dbt_clap_core::{CliParser, from_lib};
use dbt_common::tracing::FsTraceConfigBuilder;
use dbt_common::tracing::TracingConfigProvider;
use dbt_features::tracing::TracingFeature;

use crate::EngineError;
use crate::driver::PassArgs;

const STACK_SIZE: usize = 8 * 1024 * 1024;
const MAX_BLOCKING_THREADS: usize = 512;

thread_local! {
    static DBT_RUNTIME_GUARD: Cell<Option<dbt_runtime::SetCurrentGuard>> =
        const { Cell::new(None) };
}

static TOKIO: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static TRACING: OnceLock<Arc<dyn TracingConfigProvider>> = OnceLock::new();

fn tokio_runtime() -> Result<&'static tokio::runtime::Runtime, EngineError> {
    if let Some(runtime) = TOKIO.get() {
        return Ok(runtime);
    }
    let dbt_runtime = dbt_runtime::builder::Builder::new()
        .max_blocking_threads(dbt_runtime::builder::DEFAULT_MAX_BLOCKING_THREADS)
        .thread_stack_size(STACK_SIZE)
        .on_thread_stop(dbt_adapter::connection::close_thread_local_connection)
        .build();
    let dbt_handle = dbt_runtime.handle().clone();
    // Lives as long as the process, like the fork's own CLI runtime.
    std::mem::forget(dbt_runtime);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(MAX_BLOCKING_THREADS)
        .thread_stack_size(STACK_SIZE)
        .on_thread_start(move || {
            // SAFETY: the guard is dropped on the same thread in on_thread_stop, as
            // the fork does.
            #[allow(unsafe_code)]
            let guard = unsafe { dbt_handle.enter_owned() };
            DBT_RUNTIME_GUARD.set(Some(guard));
        })
        .on_thread_stop(|| DBT_RUNTIME_GUARD.set(None))
        .build()
        .map_err(|error| EngineError::Crashed {
            step: "starting the runtime".to_string(),
            message: error.to_string(),
        })?;
    Ok(TOKIO.get_or_init(|| runtime))
}

/// Runs `future` on a tokio worker and waits for it. Workers have entered the fork's
/// blocking-pool runtime; the calling thread has not (`compilation.rs:2593` panics
/// there), so the future must not be polled on the caller.
pub(crate) fn run_on_engine<T: Send + 'static>(
    step: &str,
    future: impl Future<Output = T> + Send + 'static,
) -> Result<T, EngineError> {
    let runtime = tokio_runtime()?;
    let task = runtime.spawn(future);
    runtime
        .block_on(task)
        .map_err(|join_error| EngineError::Crashed {
            step: step.to_string(),
            message: describe_panic(join_error),
        })
}

fn describe_panic(join_error: tokio::task::JoinError) -> String {
    let Ok(payload) = join_error.try_into_panic() else {
        return "cancelled".to_string();
    };
    if let Some(text) = payload.downcast_ref::<&str>() {
        return text.to_string();
    }
    if let Some(text) = payload.downcast_ref::<String>() {
        return text.clone();
    }
    "panicked".to_string()
}

/// The fork needs a subscriber and a current span (`span_manager.rs:481`). Set up
/// once, quiet, logging under the first project's log path.
pub(crate) fn prepare_tracing(
    parser: &CliParser,
    first_pass: &PassArgs,
) -> Result<TracingFeature, EngineError> {
    let provider = match TRACING.get() {
        Some(provider) => provider.clone(),
        None => {
            let system_args = from_lib(&first_pass.cli);
            let config = FsTraceConfigBuilder::from_io_args(
                "dbt",
                parser.command_name(),
                &system_args.io,
            )
            .with_command(system_args.command)
            .with_project_dir(first_pass.cli.project_dir().as_ref())
            .with_target_path(first_pass.cli.target_path().as_ref())
            .with_query_log_enabled(false)
            .with_quiet(true)
            .build();
            let provider = config.create_config_provider();
            let handle = config.init(Arc::clone(&provider)).map_err(|error| {
                EngineError::Crashed {
                    step: "setting up tracing".to_string(),
                    message: error.to_string(),
                }
            })?;
            // Dropping the handle shuts tracing down for the whole process.
            std::mem::forget(handle);
            TRACING.get_or_init(|| provider).clone()
        }
    };
    Ok(TracingFeature::default().with_config_provider(provider))
}
