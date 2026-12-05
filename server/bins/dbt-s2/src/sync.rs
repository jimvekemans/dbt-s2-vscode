//! `dbt-s2 sync`: read the columns of the project's sources from the warehouse, keep
//! them for the language server, and report what the YAML misses.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use miette::{IntoDiagnostic, WrapErr, miette};
use s2_adbc::{AdbcWarehouse, locate_driver, prepare_connection};
use s2_catalog::RelationKey;
use s2_engine::{ConnectionStatus, EngineProject};
use s2_graph::{IndexedProject, index_project};
use s2_live::{
    CertainShare, RelationToSync, ReportContext, WarehouseAddress, WarehouseSnapshot,
    apply_snapshot_to_project, compare_declared_with_warehouse,
    gather_relations_to_sync, measure_certain_share, prepare_snapshot_path,
    render_sync_report, sync_catalog, write_warehouse_snapshot,
};
use s2_project::{ProjectSource, SourceColumns, gather_declared_schemas};
use s2_warehouse::{
    Channel, ConnectionDetails, PrintSqlWarehouse, QueryLimits, SessionSetup,
    StatementLog, Warehouse, identify_statement, list_columns_statement,
    reading_check_statement,
};

use crate::cli::{Cli, SyncArgs};
use crate::live::{describe_driver, describe_profile, report_failure};
use crate::source::{
    EngineOutput, engine_messages, find_cache_dir, prepare_engine_options,
    report_engine_output,
};

pub fn run_sync(cli: &Cli, args: &SyncArgs) -> miette::Result<ExitCode> {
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
    report_engine_output(cli, &project, &[], EngineOutput::NotesOnly);
    let from_yaml = measure_certain_share(&project.lineage);
    let relations = gather_relations_to_sync(
        &project.snapshot,
        &engine.gather_introspected_relations(),
    );
    let keys: Vec<RelationKey> = relations.iter().map(|r| r.relation.clone()).collect();
    if args.print_sql {
        return print_sync_sql(&details, &keys);
    }

    let mut known = describe_profile(&details, &plan);
    let executable = std::env::current_exe().into_diagnostic()?;
    let driver = match locate_driver(args.driver.as_deref(), &executable) {
        Ok(driver) => driver,
        Err(error) => return report_failure(cli, &known, error),
    };
    known.extend(describe_driver(&driver));
    let cache_dir = find_cache_dir(&args.engine, &args.project);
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
    let synced = sync_catalog(&warehouse, &keys);
    let _ = warehouse.close();
    let snapshot = match synced {
        Ok(snapshot) => snapshot,
        Err(error) => return report_failure(cli, &known, error),
    };

    let address = WarehouseAddress::of(&details);
    let path = prepare_snapshot_path(&cache_dir, &address);
    write_warehouse_snapshot(&path, &address, &snapshot).into_diagnostic()?;
    let report = report_sync(
        &mut project,
        &mut engine,
        &relations,
        &snapshot,
        &details,
        from_yaml,
    )?;
    match &args.report {
        Some(file) => write_report(file, &report, &snapshot, &path)?,
        None => print!("{report}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn print_sync_sql(
    details: &ConnectionDetails,
    relations: &[RelationKey],
) -> miette::Result<ExitCode> {
    println!(
        "-- dbt-s2 sync: what would be sent to {} as {}. No connection was opened.",
        details.address(),
        details.user()
    );
    let printer = PrintSqlWarehouse::new(std::io::stdout());
    let statements = [identify_statement(), reading_check_statement()]
        .into_iter()
        .chain(list_columns_statement(relations));
    for statement in statements {
        printer
            .query(&statement, Channel::Metadata, &QueryLimits::catalog())
            .map_err(|error| miette!("{error}"))?;
    }
    Ok(ExitCode::SUCCESS)
}

/// Applies the columns, then compares them with the YAML. `from_yaml`: measured when
/// the project was indexed, before any warehouse columns.
fn report_sync(
    project: &mut IndexedProject,
    source: &mut dyn ProjectSource,
    relations: &[RelationToSync],
    snapshot: &WarehouseSnapshot,
    details: &ConnectionDetails,
    from_yaml: CertainShare,
) -> miette::Result<String> {
    let declared = gather_declared_schemas(&project.snapshot, SourceColumns::Complete);
    apply_snapshot_to_project(project, source, snapshot).into_diagnostic()?;
    let drift = compare_declared_with_warehouse(
        relations,
        &declared,
        snapshot,
        &project.lineage,
    );
    let context = ReportContext {
        project: project.snapshot.project_name.clone(),
        address: details.address(),
        user: details.user(),
        target: details.target().to_string(),
        read_at: chrono::DateTime::<chrono::Local>::from(snapshot.read_at)
            .fixed_offset(),
        from_yaml,
        with_warehouse: measure_certain_share(&project.lineage),
    };
    Ok(render_sync_report(&drift, &context))
}

fn write_report(
    file: &Path,
    report: &str,
    snapshot: &WarehouseSnapshot,
    kept_in: &Path,
) -> miette::Result<()> {
    std::fs::write(file, report)
        .into_diagnostic()
        .wrap_err_with(|| format!("cannot write {}", file.display()))?;
    let missing = snapshot.relations.len() - snapshot.count_found();
    println!(
        "{} tables asked for, {} found, {missing} not found. Report: {}",
        snapshot.relations.len(),
        snapshot.count_found(),
        file.display()
    );
    println!("Warehouse columns kept in {}", kept_in.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use s2_live::WarehouseRelation;
    use s2_warehouse::SettingValue;

    use super::*;

    fn live_env(name: &str) -> String {
        std::env::var(name).unwrap_or_else(|_| {
            panic!(
                "{name} is not set: run through server/scripts/fixture-warehouse.sh run"
            )
        })
    }

    #[test]
    #[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
    fn a_thousand_tables_sync_within_ten_seconds() {
        assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1");
        let text = |name: &str| SettingValue::Text(live_env(name));
        let details = ConnectionDetails::for_target("live_shop", "default")
            .with_setting("host", text("SINGLESTORE_HOST"))
            .with_setting("port", SettingValue::Number(live_env("SINGLESTORE_PORT")))
            .with_setting("user", text("SINGLESTORE_USER"))
            .with_setting("password", text("SINGLESTORE_PASS"))
            .with_setting("database", text("SINGLESTORE_DB"));
        let driver_path = PathBuf::from(live_env("DBT_S2_DRIVER"));
        let driver = locate_driver(Some(&driver_path), Path::new("/nonexistent/bin/x"))
            .expect("driver");
        let scale = live_env("DBT_S2_SCALE_DB");
        let relations: Vec<RelationKey> = (1..=1000)
            .map(|index| RelationKey::new(&scale, &format!("t_{index:04}")))
            .collect();

        let started = Instant::now();
        let warehouse =
            AdbcWarehouse::connect(&details, &driver, &SessionSetup::default())
                .unwrap_or_else(|error| panic!("connect: {error}"));
        let snapshot = sync_catalog(&warehouse, &relations)
            .unwrap_or_else(|error| panic!("sync: {error}"));
        let elapsed = started.elapsed();
        let _ = warehouse.close();

        eprintln!("1,000 tables synced in {} ms", elapsed.as_millis());
        assert_eq!(snapshot.count_found(), 1000);
        for relation in snapshot.relations.values() {
            let WarehouseRelation::Found(columns) = relation else {
                panic!("not found");
            };
            assert_eq!(columns.len(), 20);
        }
        assert!(elapsed <= Duration::from_secs(10), "{elapsed:?}");
    }
}
