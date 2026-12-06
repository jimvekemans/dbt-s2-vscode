//! `types`: how many columns of models have a type offline, and why the others have
//! none. Stdout carries counts and SingleStore's function names only; the project's
//! names go to `--details`.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::Path;
use std::time::Instant;

use s2_graph::{IndexedProject, NodeLineage};
use s2_project::NodeKind;
use s2_sql::sqlparser::ast::{Expr, Ident, Visit, Visitor};
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::parser::Parser;
use s2_types::{ColumnTypes, SqlType, TypeAnswer, WhyNot, infer_expression_type};

use crate::load;
use crate::stats::DetailsFile;

const TOP_FUNCTIONS: usize = 30;
const LABEL_WIDTH: usize = 40;

pub struct TypesOptions<'a> {
    pub artifacts: &'a Path,
    pub project: Option<&'a Path>,
    pub details: Option<&'a Path>,
}

/// Why a column has no type, as the report counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Untyped {
    Because(WhyNot),
    /// No render of the model traced: its columns are the YAML's.
    ModelNotTraced,
}

#[derive(Debug, Default)]
struct TypesCount {
    columns: usize,
    typed: usize,
    untyped: BTreeMap<String, usize>,
    /// Calls in untyped columns of a SingleStore function `s2-types` has no rule for.
    without_rule: BTreeMap<String, usize>,
    not_singlestore: usize,
}

pub fn run_types(options: &TypesOptions) -> Result<(), String> {
    let started = Instant::now();
    let indexed = load::load_artifacts(options.artifacts, options.project)?;
    let mut details =
        DetailsFile::open(options.details).map_err(|error| error.to_string())?;
    let count = count_types(&indexed, &mut details);
    print!("{}", render_count(&count, started.elapsed().as_millis()));
    Ok(())
}

fn count_types(indexed: &IndexedProject, details: &mut DetailsFile) -> TypesCount {
    let mut count = TypesCount::default();
    for node in indexed.lineage.nodes() {
        if !matches!(node.summary.kind, NodeKind::Model | NodeKind::Snapshot) {
            continue;
        }
        for column in &node.columns {
            count.columns += 1;
            if column.data_type.is_some() {
                count.typed += 1;
                continue;
            }
            let (why, expression) = explain_untyped(node, &column.name);
            *count
                .untyped
                .entry(describe_untyped(why).to_string())
                .or_default() += 1;
            if let Some(expression) = &expression {
                count_calls(expression, &mut count);
            }
            details.write_line(&format!(
                "{}\t{}\t{}\t{}",
                node.summary.name,
                column.name,
                describe_untyped(why),
                expression
                    .as_deref()
                    .unwrap_or("")
                    .replace(['\n', '\r', '\t'], " "),
            ));
        }
    }
    count
}

/// From the first render that has the column.
fn explain_untyped(node: &NodeLineage, name: &str) -> (Untyped, Option<String>) {
    let output = node
        .variants
        .iter()
        .flat_map(|variant| &variant.lineage.outputs)
        .find(|output| output.name.eq_ignore_ascii_case(name));
    match output {
        Some(output) => {
            let why = output
                .type_not_known
                .unwrap_or(WhyNot::ExpressionNotCovered);
            (Untyped::Because(why), Some(output.expression.clone()))
        }
        None => (Untyped::ModelNotTraced, None),
    }
}

fn describe_untyped(why: Untyped) -> &'static str {
    match why {
        Untyped::Because(why) => match why {
            WhyNot::ColumnTypeNotKnown => "its input has no type",
            WhyNot::ArgumentNotKnown => "an argument has no type",
            WhyNot::NotAFunction => "not a SingleStore function",
            WhyNot::NoRuleForFunction => "no rule for the function",
            WhyNot::ArgumentsNotMeasured => "arguments not measured",
            WhyNot::WindowNotMeasured => "window form not measured",
            WhyNot::BranchesDiffer => "branches differ",
            WhyNot::CastTargetNotMeasured => "cast target not measured",
            WhyNot::LiteralNotMeasured => "literal not measured",
            WhyNot::OperatorNotMeasured => "operator not measured",
            WhyNot::ExpressionNotCovered => "expression not covered",
        },
        Untyped::ModelNotTraced => "model not traced",
    }
}

/// Every call in the expression, asked alone: `s2-types` says whether the name is
/// SingleStore's and has a rule before it looks at any argument.
fn count_calls(expression: &str, count: &mut TypesCount) {
    let parsed = Parser::new(&SingleStoreDialect {})
        .try_with_sql(expression)
        .and_then(|mut parser| parser.parse_expr());
    let Ok(parsed) = parsed else {
        return;
    };
    let mut calls = CallVisitor { calls: Vec::new() };
    let _ = parsed.visit(&mut calls);
    for call in calls.calls {
        match infer_expression_type(&call, &NoColumns) {
            TypeAnswer::NotKnown(WhyNot::NoRuleForFunction) => {
                let Expr::Function(function) = &call else {
                    continue;
                };
                let name = function.name.to_string().to_lowercase();
                *count.without_rule.entry(name).or_default() += 1;
            }
            TypeAnswer::NotKnown(WhyNot::NotAFunction) => count.not_singlestore += 1,
            _ => {}
        }
    }
}

struct CallVisitor {
    calls: Vec<Expr>,
}

impl Visitor for CallVisitor {
    type Break = ();

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if matches!(expr, Expr::Function(_)) {
            self.calls.push(expr.clone());
        }
        ControlFlow::Continue(())
    }
}

struct NoColumns;

impl ColumnTypes for NoColumns {
    fn find_column_type(&self, _name: &[Ident]) -> Option<SqlType> {
        None
    }
}

/// Most frequent first, then by name.
fn rank_counts(counts: &BTreeMap<String, usize>) -> Vec<(&str, usize)> {
    let mut ranked: Vec<(&str, usize)> = counts
        .iter()
        .map(|(name, count)| (name.as_str(), *count))
        .collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(right.0)));
    ranked
}

fn render_count(count: &TypesCount, elapsed_ms: u128) -> String {
    let line = |label: &str, value: String| format!("{label:<LABEL_WIDTH$}{value}\n");
    let share = match count.columns {
        0 => 0,
        columns => count.typed * 100 / columns,
    };
    let mut text = line("columns of models", count.columns.to_string());
    text.push_str(&line(
        "  with a type",
        format!("{}   ({share}%)", count.typed),
    ));
    text.push_str("  without, by reason\n");
    for (reason, number) in rank_counts(&count.untyped) {
        text.push_str(&line(&format!("    {reason}"), number.to_string()));
    }
    text.push_str("functions without a rule, by name\n");
    for (name, number) in rank_counts(&count.without_rule)
        .into_iter()
        .take(TOP_FUNCTIONS)
    {
        text.push_str(&line(&format!("    {name}"), number.to_string()));
    }
    text.push_str(&line(
        "functions that are not SingleStore's",
        count.not_singlestore.to_string(),
    ));
    text.push_str(&line("time", format!("{elapsed_ms} ms")));
    text
}
