//! `dbt-s2 corpus --explain-previews`: EXPLAIN of the statement `preview` would send,
//! for every model and every CTE of its main query. Counts on stdout; names only in
//! the private report.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use miette::{IntoDiagnostic, miette};
use s2_adbc::{AdbcWarehouse, locate_driver};
use s2_catalog::RelationKey;
use s2_graph::IndexedProject;
use s2_live::{
    CannotResolve, PreviewShape, StatementRequest, StatementScope, TableLookup,
    VariantChoice, WarehouseTables, gather_main_query_ctes, resolve_statement,
    shape_preview,
};
use s2_project::{NodeId, NodeKind};
use s2_warehouse::{
    Channel, ConnectionDetails, QueryLimits, SessionSetup, StatementLog, Warehouse,
    WarehouseError, explain_statement,
};
use serde_json::{Value, json};

use crate::live::{CANNOT_CONNECT, report_failure};

/// The preview's default row limit.
const ROW_LIMIT: usize = 200;

struct Item {
    node: NodeId,
    cte: Option<String>,
}

#[derive(Default)]
struct Tally {
    total: usize,
    resolved: usize,
    not_sent: BTreeMap<String, usize>,
    table_missing: usize,
    not_resolved: usize,
    accepted: usize,
    rejected: BTreeMap<i32, usize>,
}

pub fn explain_previews(
    cli: &crate::cli::Cli,
    project: &IndexedProject,
    details: &ConnectionDetails,
    driver: Option<&Path>,
    cache_dir: &Path,
    report: Option<&Path>,
) -> miette::Result<ExitCode> {
    let started = Instant::now();
    let executable = std::env::current_exe().into_diagnostic()?;
    let driver = match locate_driver(driver, &executable) {
        Ok(driver) => driver,
        Err(error) => return report_failure(cli, &[], error),
    };
    let log_path = cache_dir.join("live/statements.sql");
    let log = StatementLog::open(&log_path)
        .map(Arc::new)
        .map_err(|error| {
            miette!("cannot write the statement log: {error}; nothing was sent")
        })?;
    let setup = SessionSetup::default().statement_log(log);
    let warehouse = match AdbcWarehouse::connect(details, &driver, &setup) {
        Ok(warehouse) => warehouse,
        Err(error) => return report_failure(cli, &[], error),
    };
    let items = gather_items(project);
    let request = |item: &Item| StatementRequest {
        project: &project.snapshot,
        model: item.node.clone(),
        variant: VariantChoice::Auto,
        scope: match &item.cte {
            Some(name) => StatementScope::Cte(name.clone()),
            None => StatementScope::Model,
        },
        session_database: Some(details.database()),
        target: details.target().to_string(),
        user: details.user(),
        upstream: s2_live::UpstreamPolicy::default(),
    };
    let asked = AskedTables::default();
    for item in &items {
        let _ = resolve_statement(&request(item), &project.lineage, &asked);
    }
    let names: Vec<RelationKey> = asked.names.into_inner().into_iter().collect();
    let tables = WarehouseTables {
        warehouse: &warehouse,
    };
    let existing = match tables.find_existing(&names) {
        Ok(existing) => existing.iter().map(fold).collect(),
        Err(error) => {
            let _ = warehouse.close();
            return report_failure(cli, &[], error);
        }
    };
    let known = KnownTables { existing };

    let (mut models, mut ctes) = (Tally::default(), Tally::default());
    let mut shapes: BTreeMap<PreviewShape, usize> = BTreeMap::new();
    let mut unqualified = 0;
    let mut entries: Vec<Value> = Vec::new();
    for item in &items {
        let tally = match item.cte {
            Some(_) => &mut ctes,
            None => &mut models,
        };
        tally.total += 1;
        let entry = |outcome: &str, code: Option<i32>, message: String| {
            json!({"node": item.node.0, "cte": item.cte, "outcome": outcome,
                   "code": code, "message": message})
        };
        let resolved = match resolve_statement(&request(item), &project.lineage, &known)
        {
            Ok(resolved) => resolved,
            Err(refused) => {
                let outcome = match &refused {
                    CannotResolve::NotReadOnly { refusal, .. } => {
                        *tally
                            .not_sent
                            .entry(refusal.reason.code().to_string())
                            .or_default() += 1;
                        "not sent"
                    }
                    CannotResolve::TableMissing(_) => {
                        tally.table_missing += 1;
                        "table missing"
                    }
                    _ => {
                        tally.not_resolved += 1;
                        "not resolved"
                    }
                };
                entries.push(entry(outcome, None, refused.message()));
                continue;
            }
        };
        tally.resolved += 1;
        unqualified += usize::from(!resolved.unqualified_reads.is_empty());
        let shaped = shape_preview(&resolved, ROW_LIMIT);
        *shapes.entry(shaped.shape).or_default() += 1;
        let explain =
            explain_statement(&shaped.statement).map_err(|error| miette!("{error}"))?;
        match warehouse.query(&explain, Channel::Interactive, &QueryLimits::catalog()) {
            Ok(_) => {
                tally.accepted += 1;
                entries.push(entry("accepted", None, shaped.shape.name().to_string()));
            }
            Err(WarehouseError::Rejected { code, message, .. }) => {
                *tally.rejected.entry(code).or_default() += 1;
                entries.push(entry("rejected", Some(code), message));
            }
            Err(error) => {
                let _ = warehouse.close();
                eprintln!("{error}");
                return Ok(ExitCode::from(CANNOT_CONNECT));
            }
        }
    }
    let _ = warehouse.close();
    print!(
        "{}",
        render_counts(
            &models,
            &ctes,
            &shapes,
            unqualified,
            started.elapsed().as_secs_f64()
        )
    );
    if let Some(path) = report {
        write_private_report(path, &json!({"explain_previews": entries}))?;
    }
    let rejected: usize = models.rejected.values().chain(ctes.rejected.values()).sum();
    Ok(match rejected {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::from(1),
    })
}

/// Every enabled model, then each CTE of its main query.
fn gather_items(project: &IndexedProject) -> Vec<Item> {
    let mut items = Vec::new();
    let models = project
        .snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Model && !node.renders.is_empty());
    for node in models {
        items.push(Item {
            node: node.id.clone(),
            cte: None,
        });
        for cte in gather_main_query_ctes(&node.renders[0].sql) {
            items.push(Item {
                node: node.id.clone(),
                cte: Some(cte.name),
            });
        }
    }
    items
}

/// Answers that every table exists, and remembers what was asked.
#[derive(Default)]
struct AskedTables {
    names: RefCell<BTreeSet<RelationKey>>,
}

impl TableLookup for AskedTables {
    fn find_existing(
        &self,
        relations: &[RelationKey],
    ) -> Result<BTreeSet<RelationKey>, WarehouseError> {
        self.names.borrow_mut().extend(relations.iter().cloned());
        Ok(relations.iter().cloned().collect())
    }
}

fn fold(relation: &RelationKey) -> RelationKey {
    RelationKey::new(
        &relation.database.to_lowercase(),
        &relation.table.to_lowercase(),
    )
}

/// The answer of the one lookup made up front, its keys lowercased.
struct KnownTables {
    existing: BTreeSet<RelationKey>,
}

impl TableLookup for KnownTables {
    fn find_existing(
        &self,
        relations: &[RelationKey],
    ) -> Result<BTreeSet<RelationKey>, WarehouseError> {
        Ok(relations
            .iter()
            .filter(|relation| self.existing.contains(&fold(relation)))
            .cloned()
            .collect())
    }
}

fn render_counts(
    models: &Tally,
    ctes: &Tally,
    shapes: &BTreeMap<PreviewShape, usize>,
    unqualified: usize,
    seconds: f64,
) -> String {
    let mut text = String::from("EXPLAIN of every preview statement\n");
    for (label, tally) in [("models", models), ("main-query CTEs", ctes)] {
        let not_sent: usize = tally.not_sent.values().sum();
        let rejected: usize = tally.rejected.values().sum();
        let _ = writeln!(
            text,
            "  {label}: {} total, {} resolved, {not_sent} not sent, {} table missing, {} \
             not resolved, {} accepted by SingleStore, {rejected} rejected",
            tally.total,
            tally.resolved,
            tally.table_missing,
            tally.not_resolved,
            tally.accepted
        );
        for (reason, count) in &tally.not_sent {
            let _ = writeln!(text, "    not sent, {reason:<26} {count:>7}");
        }
        for (code, count) in &tally.rejected {
            let _ = writeln!(text, "    rejected, SingleStore {code:<14} {count:>7}");
        }
    }
    let shown: Vec<String> = shapes
        .iter()
        .map(|(shape, count)| format!("{} {count}", shape.name()))
        .collect();
    let _ = writeln!(text, "  shapes: {}", shown.join(", "));
    let _ = writeln!(
        text,
        "  statements naming a table without its database: {unqualified}"
    );
    let _ = writeln!(text, "  elapsed: {seconds:.1} s");
    text
}

/// Mode 600: it names the project's models.
pub fn write_private_report(path: &Path, report: &Value) -> miette::Result<()> {
    use std::io::Write as _;
    let text = serde_json::to_string_pretty(report).into_diagnostic()?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(path)
        .map_err(|error| miette!("cannot write the report: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    file.write_all(text.as_bytes())
        .map_err(|error| miette!("cannot write the report: {error}"))
}
