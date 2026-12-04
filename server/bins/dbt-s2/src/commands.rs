use std::time::{Duration, Instant};

use miette::{IntoDiagnostic, WrapErr, miette};
use s2_catalog::{Catalog, DatabaseName};
use s2_graph::{ColumnId, Depth, NodeLineage, ProjectLineage, build_project_lineage};
use s2_project::{
    ArtifactProject, ProjectSnapshot, ProjectSource, SourceColumns,
    gather_declared_schemas,
};

use crate::cli::{
    ArtifactArgs, Cli, CompiledArgs, CorpusArgs, Direction, ImpactArgs, LineageArgs,
    LspArgs, OutputFormat, SourceColumnsArg, TraceArgs,
};
use crate::output;

pub fn run_lsp(_cli: &Cli, args: &LspArgs) -> miette::Result<()> {
    println!("lsp: would serve on {} (dummy)", args.pipe.display());
    Ok(())
}

pub fn show_lineage(_cli: &Cli, args: &LineageArgs) -> miette::Result<()> {
    let sql = std::fs::read_to_string(&args.sql_file)
        .into_diagnostic()
        .wrap_err_with(|| format!("cannot read {}", args.sql_file.display()))?;
    let parsed = s2_sql::parse_statements(&sql);
    let Some(query) = s2_sql::find_model_query(&parsed) else {
        println!("lineage: no model query found (dummy)");
        return Ok(());
    };
    let catalog = Catalog::new();
    let context = s2_lineage::LineageContext {
        schemas: &catalog,
        default_database: DatabaseName(String::new()), // dummy
        model: None,
        injected_models: &[],
    };
    let lineage = s2_lineage::trace_query(query, &context);
    println!("lineage: {} output columns (dummy)", lineage.outputs.len());
    Ok(())
}

pub fn show_trace(cli: &Cli, args: &TraceArgs) -> miette::Result<()> {
    let depth = parse_depth(&args.depth)?;
    let project = load_project(cli, &args.artifacts)?;
    let start = find_column(&project.lineage, &args.model, &args.column)?;
    let trace = match args.direction {
        Direction::Upstream => project.lineage.trace_upstream(&start, depth),
        Direction::Downstream => project.lineage.trace_downstream(&start, depth),
    };
    match cli.format {
        OutputFormat::Text => {
            let text = output::render_trace(&project.lineage, &trace, args.direction);
            print!("{text}")
        }
        OutputFormat::Json => println!("{:#}", output::trace_to_json(&trace)),
    }
    Ok(())
}

pub fn show_impact(cli: &Cli, args: &ImpactArgs) -> miette::Result<()> {
    let project = load_project(cli, &args.artifacts)?;
    let columns = args
        .columns
        .iter()
        .map(|column| find_column(&project.lineage, &args.model, column))
        .collect::<miette::Result<Vec<_>>>()?;
    let impact = project.lineage.gather_impact(&columns);
    match cli.format {
        OutputFormat::Text => {
            print!("{}", output::render_impact(&project.lineage, &impact))
        }
        OutputFormat::Json => println!("{:#}", output::impact_to_json(&impact)),
    }
    Ok(())
}

pub fn summarize_corpus(cli: &Cli, args: &CorpusArgs) -> miette::Result<()> {
    let project = load_project(cli, &args.artifacts)?;
    let coverage = project.lineage.summarize_coverage();
    let summary = output::CorpusSummary {
        snapshot: &project.snapshot,
        lineage: &project.lineage,
        coverage: &coverage,
        load_time: project.load_time,
        trace_time: project.trace_time,
    };
    if let Some(report_path) = &args.report {
        let report = output::corpus_to_json(&summary);
        let text = serde_json::to_string_pretty(&report).into_diagnostic()?;
        std::fs::write(report_path, text)
            .into_diagnostic()
            .wrap_err_with(|| format!("cannot write {}", report_path.display()))?;
    }
    match cli.format {
        OutputFormat::Text => print!(
            "{}",
            output::render_corpus(&summary, args.report.as_deref())
        ),
        OutputFormat::Json => println!("{:#}", output::corpus_totals_to_json(&summary)),
    }
    Ok(())
}

struct LoadedProject {
    snapshot: ProjectSnapshot,
    lineage: ProjectLineage,
    load_time: Duration,
    trace_time: Duration,
}

/// `--project-dir` is used only when it holds `dbt_project.yml`.
fn load_project(cli: &Cli, args: &ArtifactArgs) -> miette::Result<LoadedProject> {
    let started = Instant::now();
    let mut source = ArtifactProject::open(&args.artifacts);
    if cli.project_dir.join("dbt_project.yml").is_file() {
        source = source.with_project_directory(&cli.project_dir);
    }
    let snapshot = source.load_project().into_diagnostic()?;
    let load_time = started.elapsed();
    let source_columns = match args.source_columns {
        SourceColumnsArg::Complete => SourceColumns::Complete,
        SourceColumnsArg::Partial => SourceColumns::Partial,
    };
    let mut catalog = gather_declared_schemas(&snapshot, source_columns);
    let lineage = build_project_lineage(&snapshot, &mut catalog);
    let trace_time = started.elapsed() - load_time;
    kit_log::debug(
        "project loaded",
        &[
            ("nodes", &snapshot.nodes.len()),
            ("load_ms", &load_time.as_millis()),
            ("trace_ms", &trace_time.as_millis()),
        ],
    );
    Ok(LoadedProject {
        snapshot,
        lineage,
        load_time,
        trace_time,
    })
}

fn find_column(
    lineage: &ProjectLineage,
    model: &str,
    column: &str,
) -> miette::Result<ColumnId> {
    let node: &NodeLineage = lineage.find_node_named(model).ok_or_else(|| {
        miette!("model {model:?} is not in the project (or is disabled)")
    })?;
    if node.find_column(column).is_none() && !node.columns.is_empty() {
        let known: Vec<&str> = node
            .columns
            .iter()
            .take(30)
            .map(|known| known.name.as_str())
            .collect();
        return Err(miette!(
            "{model} has no column {column:?}; it has: {}",
            known.join(", ")
        ));
    }
    Ok(ColumnId::new(&node.summary.id, column))
}

pub fn show_compiled(_cli: &Cli, args: &CompiledArgs) -> miette::Result<()> {
    println!("compiled: no compiled SQL for {} (dummy)", args.model);
    Ok(())
}

fn parse_depth(text: &str) -> miette::Result<Depth> {
    if text == "all" {
        return Ok(Depth::Unlimited);
    }
    text.parse::<u32>().map(Depth::Hops).map_err(|_| {
        miette!("--depth must be a number or \"all\", got {text:?}\nTry: dbt-s2 trace --help")
    })
}
