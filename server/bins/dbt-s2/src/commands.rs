use std::process::ExitCode;

use miette::{IntoDiagnostic, WrapErr, miette};
use s2_engine::ConnectionStatus;
use s2_graph::{ColumnId, Depth, NodeLineage, ProjectLineage};
use s2_project::RenderVariant;

use crate::actual;
use crate::cli::{
    Cli, CompiledArgs, CorpusArgs, Direction, ImpactArgs, LineageArgs, LspArgs,
    OutputFormat, TraceArgs, VariantArg,
};
use crate::guard_report;
use crate::output;
use crate::source::{
    EngineOutput, apply_offline_environment, engine_output_of, find_cache_dir,
    load_project, report_placeholders,
};
use crate::{explain, shadow};

pub fn run_lsp(_cli: &Cli, args: &LspArgs) -> miette::Result<()> {
    let session = s2_lsp::connect_to_pipe(&args.pipe).into_diagnostic()?;
    // Still no other thread runs, and only now is the project known.
    let engine_options = session.options().engine_options();
    let placeholders = match apply_offline_environment(&engine_options) {
        Ok(placeholders) => placeholders,
        Err(error) => {
            kit_log::warn("no offline placeholders set", &[("reason", &error)]);
            Vec::new()
        }
    };
    report_placeholders(&placeholders, EngineOutput::Everything);
    let placeholders: Vec<_> = placeholders
        .into_iter()
        .filter(|placeholder| {
            placeholder.name != s2_engine::EXPERIMENTAL_ADAPTERS_VARIABLE
        })
        .collect();
    let connector = std::sync::Arc::new(crate::live::AdbcConnector);
    session.serve(&placeholders, connector).into_diagnostic()
}

pub fn export_lineage(cli: &Cli, args: &LineageArgs) -> miette::Result<()> {
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        engine_output_of(cli),
    )?;
    let export = output::lineage_to_json(&project.indexed);
    let text = serde_json::to_string_pretty(&export).into_diagnostic()?;
    match &args.output {
        Some(path) => std::fs::write(path, text)
            .into_diagnostic()
            .wrap_err_with(|| format!("cannot write {}", path.display())),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

pub fn show_trace(cli: &Cli, args: &TraceArgs) -> miette::Result<()> {
    let depth = parse_depth(&args.depth)?;
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        engine_output_of(cli),
    )?;
    let lineage = &project.indexed.lineage;
    let start = find_column(lineage, &args.model, &args.column)?;
    let trace = match args.direction {
        Direction::Upstream => lineage.trace_upstream(&start, depth),
        Direction::Downstream => lineage.trace_downstream(&start, depth),
    };
    match cli.format {
        OutputFormat::Text => {
            print!("{}", output::render_trace(lineage, &trace, args.direction))
        }
        OutputFormat::Json => println!("{:#}", output::trace_to_json(&trace)),
    }
    Ok(())
}

pub fn show_impact(cli: &Cli, args: &ImpactArgs) -> miette::Result<()> {
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        engine_output_of(cli),
    )?;
    let lineage = &project.indexed.lineage;
    let columns = args
        .columns
        .iter()
        .map(|column| find_column(lineage, &args.model, column))
        .collect::<miette::Result<Vec<_>>>()?;
    let impact = lineage.gather_impact(&columns);
    match cli.format {
        OutputFormat::Text => print!("{}", output::render_impact(lineage, &impact)),
        OutputFormat::Json => println!("{:#}", output::impact_to_json(&impact)),
    }
    Ok(())
}

pub fn summarize_corpus(cli: &Cli, args: &CorpusArgs) -> miette::Result<ExitCode> {
    if args.shadow_ddl.is_some() || args.explain_previews {
        return run_without_names(cli, args);
    }
    summarize_coverage(cli, args).map(|()| ExitCode::SUCCESS)
}

/// The shadow's DDL and the EXPLAIN check: counts on stdout, names only in files.
fn run_without_names(cli: &Cli, args: &CorpusArgs) -> miette::Result<ExitCode> {
    let Some(project_dir) = &args.source.project else {
        return Err(miette!(
            "--shadow-ddl and --explain-previews need --project"
        ));
    };
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        EngineOutput::Nothing,
    )?;
    if let Some(dir) = &args.shadow_ddl {
        let counts =
            shadow::write_shadow_ddl(&project.indexed, dir).into_diagnostic()?;
        print!("{}", shadow::render_shadow_counts(&counts));
    }
    if !args.explain_previews {
        return Ok(ExitCode::SUCCESS);
    }
    let details = match project.connection {
        Some(ConnectionStatus::Ready(details)) => details,
        Some(refused) => {
            return Err(miette!(
                "{}",
                refused
                    .describe_refusal_on_the_command_line()
                    .unwrap_or_default()
            ));
        }
        None => return Err(miette!("the profile names no connection")),
    };
    let cache_dir = find_cache_dir(&args.source.engine, project_dir);
    explain::explain_previews(
        cli,
        &project.indexed,
        &details,
        args.driver.as_deref(),
        &cache_dir,
        args.report.as_deref(),
    )
}

fn summarize_coverage(cli: &Cli, args: &CorpusArgs) -> miette::Result<()> {
    let actual = args
        .actual_columns
        .as_deref()
        .map(actual::read_actual_columns)
        .transpose()?;
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        engine_output_of(cli),
    )?;
    let coverage = project.indexed.summarize_coverage();
    let comparison =
        actual.map(|actual| actual::compare_columns(&project.indexed.lineage, &actual));
    let summary = output::CorpusSummary {
        project: &project,
        coverage: &coverage,
    };
    let guard = args
        .guard
        .then(|| guard_report::check_compiled_models(&project.indexed.snapshot));
    let previews = args.guard.then(|| {
        let session_database = match &project.connection {
            Some(ConnectionStatus::Ready(details)) => Some(details.database()),
            _ => None,
        };
        guard_report::check_previews(
            &project.indexed.snapshot,
            &project.indexed.lineage,
            session_database,
        )
    });
    if let Some(report_path) = &args.report {
        let mut report = output::corpus_to_json(&summary);
        if let Some(comparison) = &comparison {
            report["actual_columns"] = actual::comparison_to_json(comparison);
        }
        if let Some(guard) = &guard {
            report["guard"] = guard_report::guard_to_json(guard);
        }
        if let Some(previews) = &previews {
            report["guard"]["previews"] = guard_report::previews_to_json(previews);
        }
        let text = serde_json::to_string_pretty(&report).into_diagnostic()?;
        std::fs::write(report_path, text)
            .into_diagnostic()
            .wrap_err_with(|| format!("cannot write {}", report_path.display()))?;
    }
    match cli.format {
        OutputFormat::Text => {
            print!(
                "{}",
                output::render_corpus(&summary, args.report.as_deref())
            );
            if let Some(guard) = &guard {
                print!("{}", guard_report::render_guard(guard));
            }
            if let Some(previews) = &previews {
                print!("{}", guard_report::render_previews(previews));
            }
        }
        OutputFormat::Json => {
            let mut totals = output::corpus_totals_to_json(&summary);
            if let Some(comparison) = &comparison {
                totals["actual_columns"] = actual::comparison_to_json(comparison);
            }
            if let Some(guard) = &guard {
                let mut counts = guard_report::guard_to_json(guard);
                counts["refused"] = serde_json::Value::Null;
                if let Some(previews) = &previews {
                    let mut checked = guard_report::previews_to_json(previews);
                    checked["refused"] = serde_json::Value::Null;
                    counts["previews"] = checked;
                }
                totals["guard"] = counts;
            }
            println!("{totals:#}")
        }
    }
    let (Some(comparison), Some(dump)) = (comparison, &args.actual_columns) else {
        return Ok(());
    };
    if cli.format == OutputFormat::Text {
        print!("{}", actual::render_comparison(&comparison, dump));
    }
    match comparison.differing() {
        0 => Ok(()),
        differing => Err(miette!(
            "{differing} relations differ from the columns in {}",
            dump.display()
        )),
    }
}

pub fn show_compiled(cli: &Cli, args: &CompiledArgs) -> miette::Result<()> {
    let variant = match args.variant {
        VariantArg::Normal => RenderVariant::Normal,
        VariantArg::FullRefresh => RenderVariant::FullRefresh,
    };
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        engine_output_of(cli),
    )?;
    let snapshot = &project.indexed.snapshot;
    let node = snapshot.find_node(&args.model).ok_or_else(|| {
        miette!(
            "model {:?} is not in the project (or is disabled)",
            args.model
        )
    })?;
    if let Some(render) = node.find_render(variant) {
        print!("{}", render.sql);
        if !render.sql.ends_with('\n') {
            println!();
        }
        return Ok(());
    }
    let reason = snapshot
        .problems
        .iter()
        .find(|problem| problem.node == node.id && problem.variant == variant)
        .map(|problem| problem.message.clone())
        .unwrap_or_else(|| "it has no render of this variant".to_string());
    Err(miette!("{} has no compiled SQL: {reason}", node.name))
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

fn parse_depth(text: &str) -> miette::Result<Depth> {
    if text == "all" {
        return Ok(Depth::Unlimited);
    }
    text.parse::<u32>().map(Depth::Hops).map_err(|_| {
        miette!("--depth must be a number or \"all\", got {text:?}\nTry: dbt-s2 trace --help")
    })
}
