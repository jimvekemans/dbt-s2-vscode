use miette::{IntoDiagnostic, WrapErr, miette};
use s2_catalog::{Catalog, DatabaseName};
use s2_graph::{ColumnId, Depth, ProjectLineage};
use s2_project::NodeId;

use crate::cli::{
    Cli, CompiledArgs, CorpusArgs, Direction, ImpactArgs, LineageArgs, LspArgs,
    TraceArgs,
};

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

pub fn show_trace(_cli: &Cli, args: &TraceArgs) -> miette::Result<()> {
    let column = parse_column_id(&args.column)?;
    let depth = parse_depth(&args.depth)?;
    let lineage = ProjectLineage::default();
    let trace = match args.direction {
        Direction::Upstream => lineage.trace_upstream(&column, depth),
        Direction::Downstream => lineage.trace_downstream(&column, depth),
    };
    println!("trace: {} steps (dummy)", trace.steps.len());
    Ok(())
}

pub fn show_impact(_cli: &Cli, args: &ImpactArgs) -> miette::Result<()> {
    let columns = args
        .columns
        .iter()
        .map(|column| parse_column_id(column))
        .collect::<miette::Result<Vec<_>>>()?;
    let impact = ProjectLineage::default().gather_impact(&columns);
    println!(
        "impact: {} value flows, {} row uses (dummy)",
        impact.value_flow.len(),
        impact.row_uses.len()
    );
    Ok(())
}

pub fn summarize_corpus(_cli: &Cli, args: &CorpusArgs) -> miette::Result<()> {
    let coverage = ProjectLineage::default().summarize_coverage();
    println!(
        "corpus: {} traced, {} untraced in {} (dummy)",
        coverage.traced_columns,
        coverage.untraced.len(),
        args.compiled_dir.display()
    );
    Ok(())
}

pub fn show_compiled(_cli: &Cli, args: &CompiledArgs) -> miette::Result<()> {
    println!("compiled: no compiled SQL for {} (dummy)", args.model);
    Ok(())
}

fn parse_column_id(text: &str) -> miette::Result<ColumnId> {
    let (model, column) = text.rsplit_once('.').ok_or_else(|| {
        miette!(
            "column {text:?} must look like <model>.<column>\nTry: dbt-s2 trace --help"
        )
    })?;
    Ok(ColumnId {
        node: NodeId(model.to_string()),
        column: column.to_string(),
    })
}

fn parse_depth(text: &str) -> miette::Result<Depth> {
    if text == "all" {
        return Ok(Depth::Unlimited);
    }
    text.parse::<u32>().map(Depth::Hops).map_err(|_| {
        miette!("--depth must be a number or \"all\", got {text:?}\nTry: dbt-s2 trace --help")
    })
}
