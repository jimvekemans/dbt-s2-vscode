//! `dbt-s2 preview`: the first rows of a model or one of its CTEs, or the statements
//! that would be sent.

use crate::exit::Exit;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use miette::{IntoDiagnostic, miette};
use s2_adbc::{AdbcWarehouse, locate_driver, prepare_connection};
use s2_catalog::RelationKey;
use s2_engine::{ConnectionStatus, EngineProject};
use s2_graph::index_project;
use s2_live::{
    CannotResolve, CellKind, HeaderFacts, OnTheFly, PreviewEnd, ResultCell, ResultPage,
    SavedState, StatementRequest, StatementScope, TableLookup, UpstreamPolicy,
    VariantChoice, WarehouseTables, describe_rejection, read_cell_text,
    render_page_json, render_result_header, resolve_statement, shape_preview_statement,
    shape_result_page,
};
use s2_project::{ProjectSource, SourceColumns};
use s2_warehouse::{
    Channel, ConnectionDetails, PrintSqlWarehouse, QueryLimits, QueryResult,
    SessionSetup, StatementLog, Warehouse, WarehouseError, list_tables_statement,
};

use crate::cli::{Cli, PreviewArgs, PreviewOutputArg, PreviewVariantArg};
use crate::live::{describe_driver, describe_profile, report_failure};
use crate::relations::{SharedBuildAsk, read_shared_build};
use crate::source::{
    EngineOutput, engine_messages, find_cache_dir, prepare_engine_options,
    report_engine_output,
};

/// Characters of a cell the table shows.
const TABLE_CELL_WIDTH: usize = 40;

pub fn run_preview(cli: &Cli, args: &PreviewArgs) -> miette::Result<Exit> {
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
    let project = index_project(&mut engine, SourceColumns::Auto).into_diagnostic()?;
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
    let request = StatementRequest {
        project: &project.snapshot,
        model: node.id.clone(),
        variant: match args.variant {
            PreviewVariantArg::Auto => VariantChoice::Auto,
            PreviewVariantArg::Incremental => VariantChoice::Incremental,
            PreviewVariantArg::FullRefresh => VariantChoice::FullRefresh,
        },
        scope: match &args.cte {
            Some(name) => StatementScope::Cte(name.clone()),
            None => StatementScope::Model,
        },
        session_database: Some(details.database()),
        target: details.target().to_string(),
        user: details.user(),
        upstream: UpstreamPolicy::default().on_the_fly(match args.inline_limit {
            0 => OnTheFly::Off,
            limit => OnTheFly::UpTo(limit as usize),
        }),
    };
    let row_limit = args.limit as usize;
    if args.print_sql {
        sayln!(
            "-- dbt-s2 preview: what would be sent to {} as {}. No connection was \
             opened; every table is assumed to exist.",
            details.address(),
            details.user()
        );
        let printer = PrintSqlWarehouse::new(std::io::stdout());
        let tables = EveryTableExists {
            printer: Some(&printer),
        };
        return match resolve_statement(&request, &project.lineage, &tables) {
            Ok(resolved) => {
                let statement = shape_preview_statement(&resolved, row_limit);
                let _ = printer.query(
                    &statement,
                    Channel::Interactive,
                    &QueryLimits::preview(),
                );
                Ok(Exit::Done)
            }
            Err(refused) => Ok(report_not_sent(&refused, None)),
        };
    }

    let mut known = describe_profile(&details, &plan);
    let executable = std::env::current_exe().into_diagnostic()?;
    let driver = match locate_driver(args.driver.as_deref(), &executable) {
        Ok(driver) => driver,
        Err(error) => return report_failure(cli, &known, error),
    };
    known.extend(describe_driver(&driver));
    let log_path =
        find_cache_dir(&args.engine, &args.project).join("live/statements.sql");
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
    let tables = WarehouseTables {
        warehouse: &warehouse,
    };
    let mut request = request;
    if let Some(target) = &args.fallback_target {
        let cache_dir = find_cache_dir(&args.engine, &args.project);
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
    let resolved = match resolve_statement(&request, &project.lineage, &tables) {
        Ok(resolved) => resolved,
        Err(CannotResolve::Lookup(error)) => {
            let _ = warehouse.close();
            return report_failure(cli, &known, error);
        }
        Err(refused) => {
            let _ = warehouse.close();
            let facts = facts_before_resolution(&details, node.name.clone(), args);
            return Ok(report_not_sent(&refused, Some(&facts)));
        }
    };
    let statement = shape_preview_statement(&resolved, row_limit);
    let limits = QueryLimits::preview()
        .max_rows(row_limit + 1)
        .timeout(Duration::from_secs(u64::from(args.timeout)));
    let started = std::time::Instant::now();
    let outcome = warehouse.query(&statement, Channel::Interactive, &limits);
    let _ = warehouse.close();
    let facts = HeaderFacts {
        model: resolved.model_name.clone(),
        cte: resolved.cte.clone(),
        target: details.target().to_string(),
        variant: resolved.describe_variant().map(str::to_string),
        substitutions: resolved.describe_substitutions(),
        saved: SavedState::Saved,
    };
    match outcome {
        Ok(result) => {
            let end = PreviewEnd::of_rows(&result, row_limit, limits.max_bytes);
            sayln!("{}", render_result_header(&facts, &end));
            print_rows(&result, row_limit, args.output);
            Ok(Exit::Done)
        }
        Err(error) => {
            let end = PreviewEnd::of_error(
                &error,
                started.elapsed(),
                u64::from(args.timeout),
            );
            sayln!("{}", render_result_header(&facts, &end));
            report_query_failure(&details, error)
        }
    }
}

/// `--print-sql` prints the lookup and assumes every table is there; the corpus
/// check assumes so silently.
pub struct EveryTableExists<'a, Out: std::io::Write + Send> {
    pub printer: Option<&'a PrintSqlWarehouse<Out>>,
}

impl<Out: std::io::Write + Send> TableLookup for EveryTableExists<'_, Out> {
    fn find_existing(
        &self,
        relations: &[RelationKey],
    ) -> Result<BTreeSet<RelationKey>, WarehouseError> {
        if let Some(printer) = self.printer {
            for statement in list_tables_statement(relations) {
                printer.query(
                    &statement,
                    Channel::Metadata,
                    &QueryLimits::catalog(),
                )?;
            }
        }
        Ok(relations.iter().cloned().collect())
    }
}

fn facts_before_resolution(
    details: &ConnectionDetails,
    model: String,
    args: &PreviewArgs,
) -> HeaderFacts {
    HeaderFacts {
        model,
        cte: args.cte.clone(),
        target: details.target().to_string(),
        variant: None,
        substitutions: None,
        saved: SavedState::Saved,
    }
}

/// The header (when there is one) on stdout, the reason and its fix on stderr.
fn report_not_sent(refused: &CannotResolve, facts: Option<&HeaderFacts>) -> Exit {
    if let Some(facts) = facts {
        sayln!("{}", render_result_header(facts, &PreviewEnd::NotSent));
    }
    eprintln!("{}", refused.message());
    if let Some(command) = refused.command() {
        eprintln!("{command}");
    }
    Exit::NotDone
}

fn report_query_failure(
    details: &ConnectionDetails,
    error: WarehouseError,
) -> miette::Result<Exit> {
    match error {
        WarehouseError::Rejected { code, message, .. } => {
            eprintln!("{}", describe_rejection(code, &message));
            Ok(Exit::NotDone)
        }
        WarehouseError::Cancelled | WarehouseError::TimedOut { .. } => {
            Ok(Exit::NotDone)
        }
        WarehouseError::Lost { .. } => {
            eprintln!(
                "The connection to {} was lost while the statement ran.",
                details.address()
            );
            Ok(Exit::CannotConnect)
        }
        other => {
            eprintln!("{other}");
            Ok(Exit::CannotConnect)
        }
    }
}

fn print_rows(result: &QueryResult, row_limit: usize, output: PreviewOutputArg) {
    let page = shape_result_page(result, row_limit);
    match output {
        PreviewOutputArg::Json => say!("{}", render_page_json(&page)),
        PreviewOutputArg::Csv => say!("{}", render_csv(result, &page)),
        PreviewOutputArg::Table => say!("{}", render_table(&page)),
    }
}

/// Every value whole; NULL is an empty field, an empty string `""`.
fn render_csv(result: &QueryResult, page: &ResultPage) -> String {
    let mut text = String::new();
    let names: Vec<String> = page
        .columns
        .iter()
        .map(|column| quote_csv(&column.name, EmptyField::Bare))
        .collect();
    text.push_str(&names.join(","));
    text.push('\n');
    for row in 0..page.rows.len() {
        let cells: Vec<String> = (0..page.columns.len())
            .map(
                |column| match read_cell_text(result, row, column).flatten() {
                    Some(value) => quote_csv(&value, EmptyField::Quoted),
                    None => String::new(),
                },
            )
            .collect();
        text.push_str(&cells.join(","));
        text.push('\n');
    }
    text
}

/// How a field of no characters is written.
enum EmptyField {
    Quoted,
    Bare,
}

fn quote_csv(value: &str, empty: EmptyField) -> String {
    let needs_quotes = value.contains([',', '"', '\n', '\r'])
        || (matches!(empty, EmptyField::Quoted) && value.is_empty());
    match needs_quotes {
        true => format!("\"{}\"", value.replace('"', "\"\"")),
        false => value.to_string(),
    }
}

/// Columns padded to their widest cell; numbers right-aligned.
fn render_table(page: &ResultPage) -> String {
    let shown: Vec<Vec<String>> = page
        .rows
        .iter()
        .map(|row| row.iter().map(show_cell).collect())
        .collect();
    let widths: Vec<usize> = page
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            shown
                .iter()
                .map(|row| row[index].chars().count())
                .chain(std::iter::once(column.name.chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: Vec<String>| -> String {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .zip(&page.columns)
            .map(|((cell, width), column)| {
                let gap = " ".repeat(width - cell.chars().count());
                match column.kind {
                    CellKind::Number => format!("{gap}{cell}"),
                    _ => format!("{cell}{gap}"),
                }
            })
            .collect();
        format!("{}\n", padded.join("  ").trim_end())
    };
    let mut text = line(
        page.columns
            .iter()
            .map(|column| column.name.clone())
            .collect(),
    );
    let rule: Vec<String> = widths.iter().map(|width| "-".repeat(*width)).collect();
    text.push_str(&format!("{}\n", rule.join("  ")));
    for row in shown {
        text.push_str(&line(row));
    }
    text
}

fn show_cell(cell: &ResultCell) -> String {
    let text = match cell {
        ResultCell::Null => return "NULL".to_string(),
        ResultCell::Text(text) => text.as_str(),
        ResultCell::Long { text, .. } => text.as_str(),
    };
    let flat: String = text
        .chars()
        .map(|character| match character.is_control() {
            true => ' ',
            false => character,
        })
        .collect();
    match flat.chars().count() > TABLE_CELL_WIDTH {
        true => {
            let kept: String = flat.chars().take(TABLE_CELL_WIDTH - 1).collect();
            format!("{kept}…")
        }
        false => flat,
    }
}

#[cfg(test)]
mod tests {
    use s2_live::ResultColumn;

    use super::*;

    fn page() -> ResultPage {
        ResultPage {
            columns: vec![
                ResultColumn {
                    name: "order_id".to_string(),
                    type_name: "bigint".to_string(),
                    kind: CellKind::Number,
                },
                ResultColumn {
                    name: "note".to_string(),
                    type_name: "text".to_string(),
                    kind: CellKind::Text,
                },
            ],
            rows: vec![
                vec![ResultCell::Text("7".to_string()), ResultCell::Null],
                vec![
                    ResultCell::Text("12345".to_string()),
                    ResultCell::Text("a\tb".to_string()),
                ],
                vec![
                    ResultCell::Text("1".to_string()),
                    ResultCell::Long {
                        text: "x".repeat(2_000),
                        length: 3_000,
                    },
                ],
            ],
        }
    }

    #[test]
    fn table_right_aligns_numbers_and_shortens_long_text() {
        let long = format!("{}…", "x".repeat(39));
        let expected = format!(
            "order_id  note\n--------  {}\n       7  NULL\n   12345  a b\n       1  {long}\n",
            "-".repeat(40)
        );
        assert_eq!(render_table(&page()), expected);
    }

    fn live_env(name: &str) -> String {
        std::env::var(name).unwrap_or_else(|_| {
            panic!(
                "{name} is not set: run through server/scripts/fixture-warehouse.sh run"
            )
        })
    }

    fn copy_directory(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            match entry.file_type().unwrap().is_dir() {
                true => copy_directory(&entry.path(), &target),
                false => {
                    std::fs::copy(entry.path(), &target).unwrap();
                }
            }
        }
    }

    /// Every live_shop model and main-query CTE whose tables exist, through EXPLAIN.
    #[test]
    #[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
    fn explain_accepts_every_model_and_cte_whose_tables_exist() {
        assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1");
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-explain-test-{}", std::process::id()));
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/live_shop");
        copy_directory(&fixture, &root.join("project"));
        let options = s2_engine::EngineOptions::for_project(&root.join("project"))
            .cache_in(&root.join("cache"));
        let mut engine = EngineProject::open(options).unwrap();
        let ConnectionStatus::Ready(details) = engine.connection_details().unwrap()
        else {
            panic!("the profile does not resolve");
        };
        let project = index_project(&mut engine, SourceColumns::Auto).unwrap();
        let driver_path = std::path::PathBuf::from(live_env("DBT_S2_DRIVER"));
        let driver =
            locate_driver(Some(&driver_path), std::path::Path::new("/nonexistent/x"))
                .unwrap();
        let warehouse =
            AdbcWarehouse::connect(&details, &driver, &SessionSetup::default())
                .unwrap();
        let tables = WarehouseTables {
            warehouse: &warehouse,
        };
        let (mut accepted, mut missing, mut computed) = (0, 0, 0);
        let models = project
            .snapshot
            .enabled_nodes()
            .filter(|node| node.kind == s2_project::NodeKind::Model)
            .filter(|node| !node.renders.is_empty());
        for node in models {
            let ctes = s2_live::gather_main_query_ctes(&node.renders[0].sql);
            let scopes = std::iter::once(StatementScope::Model)
                .chain(ctes.into_iter().map(|cte| StatementScope::Cte(cte.name)));
            for scope in scopes {
                let request = StatementRequest {
                    project: &project.snapshot,
                    model: node.id.clone(),
                    variant: VariantChoice::Auto,
                    scope: scope.clone(),
                    session_database: Some(details.database()),
                    target: details.target().to_string(),
                    user: details.user(),
                    upstream: s2_live::UpstreamPolicy::default(),
                };
                let resolved =
                    match resolve_statement(&request, &project.lineage, &tables) {
                        Ok(resolved) => resolved,
                        Err(CannotResolve::TableMissing(_)) => {
                            missing += 1;
                            continue;
                        }
                        Err(other) => {
                            panic!("{} {scope:?}: {}", node.name, other.message())
                        }
                    };
                computed += resolved.substitutions.len();
                let shaped = shape_preview_statement(&resolved, 200);
                let explain = s2_warehouse::explain_statement(&shaped).unwrap();
                if let Err(error) = warehouse.query(
                    &explain,
                    Channel::Metadata,
                    &QueryLimits::catalog(),
                ) {
                    panic!("{} {scope:?}: {error}", node.name);
                }
                accepted += 1;
            }
        }
        let _ = warehouse.close();
        let _ = std::fs::remove_dir_all(&root);
        eprintln!("EXPLAIN accepted {accepted}; {missing} have a table missing");
        assert_eq!(missing, 0);
        assert_eq!(
            computed, 1,
            "customer_orders reads stg_customers, which is not built: computed on the fly"
        );
        assert_eq!(accepted, 12, "9 models and 3 CTEs");
    }

    #[test]
    fn csv_quotes_what_needs_it() {
        assert_eq!(quote_csv("a,b", EmptyField::Quoted), "\"a,b\"");
        assert_eq!(
            quote_csv("say \"hi\"", EmptyField::Quoted),
            "\"say \"\"hi\"\"\""
        );
        assert_eq!(quote_csv("plain", EmptyField::Quoted), "plain");
    }

    #[test]
    fn csv_quotes_an_empty_value_but_not_an_empty_header_name() {
        assert_eq!(quote_csv("", EmptyField::Quoted), "\"\"");
        assert_eq!(quote_csv("", EmptyField::Bare), "");
        assert_eq!(quote_csv("a,b", EmptyField::Bare), "\"a,b\"");
    }
}
