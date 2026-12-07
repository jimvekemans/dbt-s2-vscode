//! `dbt-s2 explain` and `dbt-s2 profile`: SingleStore's plan of the statement a
//! preview would send, as a tree with flagged steps, or what each step did.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use miette::{IntoDiagnostic, miette};
use s2_adbc::{AdbcWarehouse, locate_driver, prepare_connection};
use s2_engine::{ConnectionStatus, EngineProject};
use s2_graph::index_project;
use s2_live::{
    CannotResolve, PlanFailure, ReadPlan, StatementRequest, StatementScope,
    UpstreamPolicy, VariantChoice, WarehouseTables, describe_rejection,
    explain_resolved, profile_resolved, render_profile_prompt, resolve_statement,
};
use s2_project::{ProjectSource, SourceColumns};
use s2_queryplan::render_plan_text;
use s2_warehouse::{
    Channel, PrintSqlWarehouse, QueryLimits, SessionSetup, StatementLog, Warehouse,
    WarehouseError, explain_statement, profile_statement, show_profile_statement,
};

use crate::cli::{Cli, ExplainArgs, PlanOutputArg};
use crate::live::{CANNOT_CONNECT, describe_driver, describe_profile, report_failure};
use crate::preview::EveryTableExists;
use crate::relations::{SharedBuildAsk, read_shared_build};
use crate::source::{
    EngineOutput, apply_kept_columns, engine_messages, find_cache_dir,
    prepare_engine_options, report_engine_output,
};

/// Not sent, rejected, stopped by the time limit, or a profile not confirmed.
const NOT_DONE: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAsk {
    Explain,
    /// The user said yes to running the whole statement.
    ProfileConfirmed,
    /// Only the question is printed.
    ProfileUnconfirmed,
}

pub fn run_plan(
    cli: &Cli,
    args: &ExplainArgs,
    ask: PlanAsk,
) -> miette::Result<ExitCode> {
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
    let node = project.snapshot.find_node(&args.model).ok_or_else(|| {
        miette!(
            "model {:?} is not in the project (or is disabled)",
            args.model
        )
    })?;
    let mut request = StatementRequest {
        project: &project.snapshot,
        model: node.id.clone(),
        variant: VariantChoice::Auto,
        scope: match &args.cte {
            Some(name) => StatementScope::Cte(name.clone()),
            None => StatementScope::Model,
        },
        session_database: Some(details.database()),
        target: details.target().to_string(),
        user: details.user(),
        upstream: UpstreamPolicy::default(),
    };
    let timeout = Duration::from_secs(u64::from(args.timeout));

    if args.print_sql {
        sayln!(
            "-- dbt-s2 {}: what would be sent to {} as {}. No connection was opened; every \
             table is assumed to exist.",
            match ask {
                PlanAsk::Explain => "explain",
                _ => "profile",
            },
            details.address(),
            details.user()
        );
        let printer = PrintSqlWarehouse::new(std::io::stdout());
        let tables = EveryTableExists {
            printer: Some(&printer),
        };
        let resolved = match resolve_statement(&request, &project.lineage, &tables) {
            Ok(resolved) => resolved,
            Err(refused) => {
                eprintln!("{}", refused.message());
                return Ok(ExitCode::from(NOT_DONE));
            }
        };
        let interactive = |statement| {
            let _ = printer.query(
                &statement,
                Channel::Interactive,
                &QueryLimits::catalog(),
            );
        };
        if let Ok(statement) = explain_statement(&resolved.statement) {
            interactive(statement);
        }
        if ask != PlanAsk::Explain
            && let Ok(statement) = profile_statement(&resolved.statement)
        {
            interactive(statement);
            interactive(show_profile_statement());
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
    if let Some(target) = &args.fallback_target {
        let ask = SharedBuildAsk {
            project_dir: &args.project,
            profiles_dir: args.engine.profiles_dir.as_deref(),
            vars: args.engine.vars.as_deref(),
            target,
            cache_dir: &cache_dir,
        };
        match read_shared_build(&ask, &|| false) {
            Ok(shared) => request.upstream = request.upstream.shared(Some(shared)),
            Err(reason) => eprintln!(
                "The shared build is not used: {reason}. Missing upstream models are \
                 computed on the fly."
            ),
        }
    }
    let tables = WarehouseTables {
        warehouse: &warehouse,
    };
    let resolved = match resolve_statement(&request, &project.lineage, &tables) {
        Ok(resolved) => resolved,
        Err(CannotResolve::Lookup(error)) => {
            let _ = warehouse.close();
            return report_failure(cli, &known, error);
        }
        Err(refused) => {
            let _ = warehouse.close();
            eprintln!("{}", refused.message());
            if let Some(command) = refused.command() {
                eprintln!("{command}");
            }
            return Ok(ExitCode::from(NOT_DONE));
        }
    };
    let name = resolved.cte.clone().unwrap_or(resolved.model_name.clone());
    let explained = explain_resolved(&warehouse, &resolved, timeout);
    let read = match (ask, explained) {
        (_, Err(failure)) => {
            let _ = warehouse.close();
            return report_plan_failure(failure, args.timeout);
        }
        (PlanAsk::Explain, Ok(read)) => read,
        (PlanAsk::ProfileUnconfirmed, Ok(read)) => {
            let _ = warehouse.close();
            eprintln!(
                "{}",
                render_profile_prompt(&name, &read.tree, timeout.as_secs())
            );
            eprintln!("Not run: add --yes to run it.");
            return Ok(ExitCode::from(NOT_DONE));
        }
        (PlanAsk::ProfileConfirmed, Ok(read)) => {
            eprintln!(
                "{}",
                render_profile_prompt(&name, &read.tree, timeout.as_secs())
            );
            match profile_resolved(&warehouse, &resolved, timeout) {
                Ok(profiled) => profiled,
                Err(failure) => {
                    let _ = warehouse.close();
                    return report_plan_failure(failure, args.timeout);
                }
            }
        }
    };
    let _ = warehouse.close();
    print_plan(&name, &resolved.model_name, details.target(), &read, args);
    Ok(ExitCode::SUCCESS)
}

fn print_plan(
    name: &str,
    model: &str,
    target: &str,
    read: &ReadPlan,
    args: &ExplainArgs,
) {
    if args.output == PlanOutputArg::Json {
        sayln!("{}", read.json);
        return;
    }
    let mut segments = vec![name.to_string()];
    if name != model {
        segments.push(model.to_string());
    }
    segments.push(target.to_string());
    segments.push(match read.rows {
        Some(rows) => format!("profile, {}", s2_live::describe_rows(rows)),
        None => "plan".to_string(),
    });
    segments.push(s2_warehouse::describe_duration(read.elapsed));
    sayln!("{}", segments.join(" · "));
    say!("{}", render_plan_text(&read.tree));
}

fn report_plan_failure(
    failure: PlanFailure,
    timeout_seconds: u32,
) -> miette::Result<ExitCode> {
    match failure {
        PlanFailure::Warehouse(WarehouseError::Rejected { code, message, .. }) => {
            eprintln!("{}", describe_rejection(code, &message));
            Ok(ExitCode::from(NOT_DONE))
        }
        PlanFailure::Warehouse(WarehouseError::TimedOut { .. }) => {
            eprintln!(
                "Stopped after {timeout_seconds} s, the time limit. The statement was \
                 cancelled on the server."
            );
            Ok(ExitCode::from(NOT_DONE))
        }
        PlanFailure::Warehouse(other) => {
            eprintln!("{other}");
            Ok(ExitCode::from(CANNOT_CONNECT))
        }
        PlanFailure::Unreadable(reason) => {
            eprintln!("SingleStore's plan could not be read: {reason}.");
            Ok(ExitCode::from(NOT_DONE))
        }
    }
}
