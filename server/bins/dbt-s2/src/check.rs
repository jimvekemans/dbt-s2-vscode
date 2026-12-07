//! `dbt-s2 check`: SingleStore's verdict on a model's SQL, or on every model's: its
//! result shape without rows, a rejection placed on the template, and lineage's
//! columns compared with the engine's.

use std::process::ExitCode;
use std::sync::Arc;

use miette::{IntoDiagnostic, miette};
use s2_adbc::{AdbcWarehouse, locate_driver, prepare_connection};
use s2_engine::{ConnectionStatus, EngineProject};
use s2_graph::index_project;
use s2_live::{
    CannotResolve, CheckOutcome, OnTheFly, StatementRequest, StatementScope,
    UpstreamPolicy, VariantChoice, WarehouseTables, check_against_warehouse,
    resolve_statement,
};
use s2_lsp::diagnose::Diagnoser;
use s2_project::{NodeId, NodeKind, ProjectSource, SourceColumns};
use s2_warehouse::{PrintSqlWarehouse, SessionSetup, StatementLog, Warehouse};

use crate::cli::{CheckArgs, Cli};
use crate::live::{CANNOT_CONNECT, describe_driver, describe_profile, report_failure};
use crate::preview::EveryTableExists;
use crate::relations::{SharedBuildAsk, read_shared_build};
use crate::source::{
    EngineOutput, apply_kept_columns, engine_messages, find_cache_dir,
    prepare_engine_options, report_engine_output,
};

/// Exit code when a model is rejected, differs, or could not be sent.
const FOUND: u8 = 1;

pub fn run_check(cli: &Cli, args: &CheckArgs) -> miette::Result<ExitCode> {
    let options = prepare_engine_options(&args.engine, &args.project)
        .messages(engine_messages(cli));
    let mut engine = EngineProject::open(options).into_diagnostic()?;
    let details = match engine.connection_details().into_diagnostic()? {
        ConnectionStatus::Ready(details) => details,
        refused => {
            let message = refused
                .describe_refusal_on_the_command_line()
                .unwrap_or_default();
            return Err(miette!("{message}"));
        }
    };
    let plan = prepare_connection(&details).map_err(|error| miette!("{error}"))?;
    let mut project =
        index_project(&mut engine, SourceColumns::Auto).into_diagnostic()?;
    let cache_dir = find_cache_dir(&args.engine, &args.project);
    if let Some(note) = apply_kept_columns(&mut project, &mut engine, &cache_dir)? {
        eprintln!("{note}");
    }
    report_engine_output(
        cli,
        &project,
        &engine.gather_introspected_relations(),
        EngineOutput::Everything,
    );
    let models = gather_models(&project.snapshot, args)?;
    let root = engine.project_dir().to_path_buf();
    let diagnoser = Diagnoser::new(engine, project, root);
    let project = diagnoser.project();
    let request = |node: &NodeId, upstream: UpstreamPolicy| StatementRequest {
        project: &project.snapshot,
        model: node.clone(),
        variant: VariantChoice::Auto,
        scope: StatementScope::Model,
        session_database: Some(details.database()),
        target: details.target().to_string(),
        user: details.user(),
        upstream,
    };

    if args.print_sql {
        sayln!(
            "-- dbt-s2 check: what would be sent to {} as {}, each statement asked for \
             its columns only. No connection was opened; every table is assumed to exist.",
            details.address(),
            details.user()
        );
        let printer = PrintSqlWarehouse::new(std::io::stdout());
        let tables = EveryTableExists {
            printer: Some(&printer),
        };
        for node in &models {
            let upstream = UpstreamPolicy::default();
            match resolve_statement(&request(node, upstream), &project.lineage, &tables)
            {
                Ok(resolved) => sayln!("{};", resolved.statement.as_str()),
                Err(refused) => sayln!("-- {}", refused.message()),
            }
        }
        return Ok(ExitCode::SUCCESS);
    }

    let mut known = describe_profile(&details, &plan);
    let executable = std::env::current_exe().into_diagnostic()?;
    let driver = match locate_driver(args.driver.as_deref(), &executable) {
        Ok(driver) => driver,
        Err(error) => return report_failure(cli, &known, error),
    };
    known.extend(describe_driver(&driver));
    let log_path = cache_dir.join("live/statements.sql");
    let log = StatementLog::open(&log_path)
        .map(Arc::new)
        .map_err(|error| {
            miette!(
                "cannot write the statement log {}: {error}; nothing was sent",
                log_path.display()
            )
        })?;
    let setup = SessionSetup::default().statement_log(log);
    let warehouse = match AdbcWarehouse::connect(&details, &driver, &setup) {
        Ok(warehouse) => warehouse,
        Err(error) => return report_failure(cli, &known, error),
    };
    let shared = args.fallback_target.as_deref().and_then(|target| {
        let ask = SharedBuildAsk {
            project_dir: &args.project,
            profiles_dir: args.engine.profiles_dir.as_deref(),
            vars: args.engine.vars.as_deref(),
            target,
            cache_dir: &cache_dir,
        };
        read_shared_build(&ask, &|| false)
            .inspect_err(|reason| {
                eprintln!(
                    "The shared build is not used: {reason}. Missing upstream models \
                     are computed on the fly."
                )
            })
            .ok()
    });
    let tables = WarehouseTables {
        warehouse: &warehouse,
    };
    let mut found = 0;
    for node in &models {
        let name = &project.snapshot.nodes[node].name;
        let upstream = UpstreamPolicy::default()
            .shared(shared.clone())
            .on_the_fly(OnTheFly::UpTo(s2_live::INLINE_LIMIT));
        let resolved = match resolve_statement(
            &request(node, upstream),
            &project.lineage,
            &tables,
        ) {
            Ok(resolved) => resolved,
            Err(CannotResolve::Lookup(error)) => {
                let _ = warehouse.close();
                return report_failure(cli, &known, error);
            }
            Err(refused) => {
                found += 1;
                sayln!("{name} · not sent");
                sayln!("  {}", refused.message());
                if let Some(command) = refused.command() {
                    sayln!("  {command}");
                }
                continue;
            }
        };
        let traced = diagnoser.traced_columns(node);
        let outcome = match check_against_warehouse(&warehouse, &resolved, &traced) {
            Ok(outcome) => outcome,
            Err(error) => {
                let _ = warehouse.close();
                eprintln!("{error}");
                return Ok(ExitCode::from(CANNOT_CONNECT));
            }
        };
        let Some(problem) = outcome.describe() else {
            sayln!(
                "{name} · clean · {}",
                describe_columns(outcome.columns().len())
            );
            continue;
        };
        found += 1;
        let verdict = match outcome {
            CheckOutcome::Rejected { .. } => "rejected",
            _ => "differs",
        };
        sayln!("{name} · {verdict}");
        match diagnoser.locate_check_problem(node, &resolved, &outcome) {
            Some((path, range, more)) => sayln!(
                "  {}:{}:{}: {}",
                path.display(),
                range.start.line + 1,
                range.start.character + 1,
                more.unwrap_or(problem)
            ),
            None => sayln!("  {problem}"),
        }
    }
    let _ = warehouse.close();
    Ok(match found {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::from(FOUND),
    })
}

/// The model named, or with `--all` every enabled model that is not ephemeral.
fn gather_models(
    snapshot: &s2_project::ProjectSnapshot,
    args: &CheckArgs,
) -> miette::Result<Vec<NodeId>> {
    if let Some(model) = &args.model {
        let node = snapshot.find_node(model).ok_or_else(|| {
            miette!("model {model:?} is not in the project (or is disabled)")
        })?;
        return Ok(vec![node.id.clone()]);
    }
    Ok(snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Model && !node.renders.is_empty())
        .filter(|node| {
            node.config.materialization != s2_project::Materialization::Ephemeral
        })
        .map(|node| node.id.clone())
        .collect())
}

fn describe_columns(count: usize) -> String {
    match count {
        1 => "1 column".to_string(),
        count => format!("{count} columns"),
    }
}
