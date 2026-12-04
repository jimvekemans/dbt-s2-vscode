//! Plain words for lineage: hover text, edge labels, reasons and fixes.

use std::collections::BTreeSet;
use std::fmt::Write;

use s2_graph::{ColumnCoverage, ColumnId, UntracedReason};
use s2_lineage::{Confidence, InputRole, SymbolKind, Transform, UsageRole};
use s2_project::{Materialization, NodeKind};
use s2_sourcemap::TextSpan;

use crate::analysis::{Analysis, FileIndex, LocatedSymbol, LocatedTarget, RenderIndex};
use crate::navigate::{
    Spot, gather_item_sources, gather_outputs_fed_by, is_star, name_of_item,
    split_alias,
};

const MAX_EXPRESSION_LINES: usize = 3;
const MAX_COMES_FROM: usize = 5;

/// What a hover says about one column.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnSummary {
    pub name: String,
    pub how: Option<String>,
    pub data_type: Option<String>,
    pub expression: Option<String>,
    pub comes_from: Vec<LinkedName>,
    pub feeds: Option<Feeds>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedName {
    pub text: String,
    pub link: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Feeds {
    pub columns: usize,
    pub models: usize,
    pub row_use_models: usize,
}

pub fn render_hover(summary: &ColumnSummary) -> String {
    let mut heading = vec![format!("**{}**", summary.name)];
    heading.extend(summary.how.clone());
    heading.extend(summary.data_type.clone());
    let mut text = heading.join(" · ");
    text.push('\n');
    if let Some(expression) = &summary.expression {
        let _ = write!(text, "\n```sql\n{}\n```\n", shorten_expression(expression));
    }
    if !summary.comes_from.is_empty() {
        text.push_str("\nComes from\n");
        for name in summary.comes_from.iter().take(MAX_COMES_FROM) {
            let _ = match &name.link {
                Some(link) => writeln!(text, "- [{}]({link})", name.text),
                None => writeln!(text, "- {}", name.text),
            };
        }
        if summary.comes_from.len() > MAX_COMES_FROM {
            let more = summary.comes_from.len() - MAX_COMES_FROM;
            let _ = writeln!(text, "- +{more} more");
        }
    }
    if let Some(feeds) = &summary.feeds {
        let _ = writeln!(text, "\n{}", describe_feeds(feeds));
    }
    for note in &summary.notes {
        let _ = writeln!(text, "\n{note}");
    }
    text
}

fn describe_feeds(feeds: &Feeds) -> String {
    let mut sentence = match feeds.columns {
        0 => "Feeds no columns downstream".to_string(),
        columns => format!(
            "Feeds {columns} {} in {} {}",
            plural(columns, "column", "columns"),
            feeds.models,
            plural(feeds.models, "model", "models")
        ),
    };
    if feeds.row_use_models > 0 {
        let _ = write!(
            sentence,
            " · used to filter or join in {} {}",
            feeds.row_use_models,
            plural(feeds.row_use_models, "model", "models")
        );
    }
    sentence
}

pub fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    match count {
        1 => one,
        _ => many,
    }
}

/// At most three lines, common indentation removed.
fn shorten_expression(expression: &str) -> String {
    let lines: Vec<&str> = expression.trim().lines().collect();
    let indent = lines
        .iter()
        .skip(1)
        .take(MAX_EXPRESSION_LINES - 1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut kept: Vec<String> = lines
        .iter()
        .take(MAX_EXPRESSION_LINES)
        .enumerate()
        .map(|(index, line)| match index {
            0 => line.trim().to_string(),
            _ => line
                .get(indent..)
                .unwrap_or(line.trim())
                .trim_end()
                .to_string(),
        })
        .collect();
    if lines.len() > MAX_EXPRESSION_LINES
        && let Some(last) = kept.last_mut()
    {
        last.push_str(" …");
    }
    kept.join("\n")
}

pub fn transform_label(transform: Transform) -> &'static str {
    match transform {
        Transform::Constant => "constant",
        Transform::Copied => "copied",
        Transform::Renamed => "renamed",
        Transform::Cast => "cast",
        Transform::Computed => "computed",
        Transform::Aggregated => "aggregated",
        Transform::Windowed => "window",
    }
}

pub fn edge_label(transform: Transform, role: InputRole) -> &'static str {
    match role {
        InputRole::Condition => "condition",
        InputRole::Value => transform_label(transform),
    }
}

pub fn usage_label(role: UsageRole) -> &'static str {
    match role {
        UsageRole::Filter => "filter",
        UsageRole::JoinKey => "join key",
        UsageRole::GroupKey => "group key",
        UsageRole::SortKey => "sort key",
        UsageRole::Having => "having",
    }
}

pub fn confidence_note(confidence: Confidence) -> Option<&'static str> {
    match confidence {
        Confidence::Certain => None,
        Confidence::ThroughUnknownColumns => {
            Some("read from a table whose columns are not all known")
        }
        Confidence::Ambiguous => Some("may come from more than one table"),
    }
}

pub fn materialization_label(materialization: Materialization) -> &'static str {
    match materialization {
        Materialization::Table => "table",
        Materialization::View => "view",
        Materialization::Incremental => "incremental",
        Materialization::Ephemeral => "ephemeral",
        Materialization::Seed => "seed",
        Materialization::Other => "other",
    }
}

pub fn kind_label(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Model => "model",
        NodeKind::Seed => "seed",
        NodeKind::Snapshot => "snapshot",
        NodeKind::Source => "source",
    }
}

/// `(reason, fix)` for a column without lineage.
pub fn explain_untraced(
    reason: UntracedReason,
    detail: Option<&str>,
) -> (String, String) {
    let (reason_text, fix) = match reason {
        UntracedReason::NodeNotCompiled => (
            "the model did not compile",
            "fix the error shown in Problems for this model",
        ),
        UntracedReason::NodeNotParsed => (
            "the compiled SQL could not be read",
            "fix the SQL error shown in Problems for this model",
        ),
        UntracedReason::NoModelQuery => (
            "the model has no select statement",
            "end the model with the query that builds it",
        ),
        UntracedReason::TraceFailed => (
            "tracing this model failed unexpectedly",
            "report it together with the model's compiled SQL",
        ),
        UntracedReason::InputsUnresolved => (
            "none of its inputs could be found",
            "declare the columns of the tables it reads in their YAML, or sync them \
             from the warehouse",
        ),
    };
    let reason_text = detail
        .map(standardize_wording)
        .unwrap_or_else(|| reason_text.to_string());
    (reason_text, fix.to_string())
}

/// Engine and resolver messages in the extension's words: no variant or kind
/// prefixes, no "scope".
pub fn standardize_wording(message: &str) -> String {
    let mut text = message.trim();
    for _ in 0..2 {
        let prefix = text
            .split_once(": ")
            .filter(|(head, _)| head.chars().all(|c| c.is_ascii_alphabetic()));
        if let Some((_, rest)) = prefix {
            text = rest;
        }
    }
    text.replace("any relation in scope", "any table this query reads")
        .replace("in scope", "here")
        .replace(
            "open star",
            "select * over a table whose columns are not all known",
        )
}

pub fn hover_for_spot(analysis: &Analysis, spot: &Spot) -> Option<String> {
    let text = match spot {
        Spot::Symbol {
            file,
            render,
            symbol,
        } => match symbol.kind {
            SymbolKind::Column | SymbolKind::ColumnAlias => {
                let summary = match symbol.targets.first() {
                    None => ColumnSummary {
                        name: symbol.name.clone(),
                        notes: vec![
                            "Not found in the tables this query reads.".to_string(),
                        ],
                        ..ColumnSummary::default()
                    },
                    Some(LocatedTarget::Column(column)) => {
                        summarize_model_column(analysis, column, None)
                    }
                    Some(LocatedTarget::Definition(item)) if is_star(render, *item) => {
                        summarize_star_column(analysis, file, render, symbol)
                    }
                    Some(LocatedTarget::Definition(item)) => {
                        summarize_item(analysis, file, render, *item)
                    }
                    Some(LocatedTarget::Node(node)) => {
                        return Some(describe_node(analysis, node));
                    }
                };
                let mut summary = summary;
                if symbol.targets.len() > 1 {
                    summary
                        .notes
                        .push(describe_ambiguity(analysis, &symbol.targets));
                }
                render_hover(&summary)
            }
            SymbolKind::Cte => format!("**{}** · CTE\n", symbol.name),
            SymbolKind::TableAlias | SymbolKind::Relation => {
                match symbol.targets.first() {
                    Some(LocatedTarget::Node(node)) => describe_node(analysis, node),
                    Some(LocatedTarget::Definition(span)) => {
                        let definition = render.compiled.slice(*span).trim();
                        format!("**{}** · stands for `{definition}`\n", symbol.name)
                    }
                    _ => format!("**{}**\n", symbol.name),
                }
            }
        },
        Spot::Item {
            file, render, item, ..
        } => render_hover(&summarize_item(analysis, file, render, *item)),
        Spot::Node(node) => describe_node(analysis, node),
        Spot::Macro(name) => format!("**{name}** · macro\n"),
        Spot::MacroOutput { render, output, .. } => format!(
            "Renders to\n\n```sql\n{}\n```\n",
            shorten_expression(render.compiled.slice(*output))
        ),
    };
    Some(add_stale_note(analysis, text))
}

fn add_stale_note(analysis: &Analysis, mut text: String) -> String {
    if analysis.is_stale() {
        text.push_str(
            "\n_Older than your last save: the lineage of the last version that \
             compiled._\n",
        );
    }
    text
}

fn describe_ambiguity(analysis: &Analysis, targets: &[LocatedTarget]) -> String {
    let names: Vec<String> = targets
        .iter()
        .filter_map(|target| match target {
            LocatedTarget::Column(column) => Some(analysis.display_column(column)),
            _ => None,
        })
        .collect();
    match names.is_empty() {
        true => "May come from more than one table.".to_string(),
        false => format!("May come from any of {}.", names.join(", ")),
    }
}

fn describe_node(analysis: &Analysis, node: &s2_project::NodeId) -> String {
    let name = analysis.display_node(node);
    let Some(lineage) = analysis.find_lineage(node) else {
        return format!("**{name}** · outside the project\n");
    };
    let summary = &lineage.summary;
    let what = match summary.kind {
        NodeKind::Model | NodeKind::Snapshot => {
            materialization_label(summary.materialization)
        }
        kind => kind_label(kind),
    };
    format!(
        "**{name}** · {what} in {} · {} {}\n",
        summary.relation.database,
        lineage.columns.len(),
        plural(lineage.columns.len(), "column", "columns")
    )
}

/// A select item: the model column when it is an output, else a step inside the file.
pub fn summarize_item(
    analysis: &Analysis,
    file: &FileIndex,
    render: &RenderIndex,
    item: TextSpan,
) -> ColumnSummary {
    let item_text = render.compiled.slice(item);
    let (expression, _) = split_alias(item_text.trim());
    if let Some(output) = render.find_output(item) {
        let column = ColumnId::new(&file.node, &output.name);
        let expression = (!expression.ends_with('*')).then(|| expression.to_string());
        return summarize_model_column(analysis, &column, expression);
    }
    let name = name_of_item(render, item);
    let sources = gather_item_sources(analysis, render, item);
    let mut feeds = Feeds::default();
    let outputs = gather_outputs_fed_by(render, item);
    let fed: Vec<ColumnId> = outputs
        .iter()
        .map(|output| ColumnId::new(&file.node, output))
        .collect();
    if !fed.is_empty() {
        feeds = count_feeds(analysis, &fed);
        feeds.columns += fed.len();
        feeds.models += 1;
    }
    ColumnSummary {
        how: Some(guess_transform(expression, &name).to_string()),
        data_type: None,
        expression: Some(expression.to_string()),
        comes_from: sources
            .iter()
            .map(|source| link_column(analysis, source))
            .collect(),
        feeds: Some(feeds),
        notes: Vec::new(),
        name,
    }
}

/// A column that a `select *` passes on unchanged, read at `symbol`.
fn summarize_star_column(
    analysis: &Analysis,
    file: &FileIndex,
    render: &RenderIndex,
    symbol: &LocatedSymbol,
) -> ColumnSummary {
    let sources = gather_item_sources(analysis, render, symbol.at);
    let fed: Vec<ColumnId> = render
        .outputs
        .iter()
        .filter(|output| output.computed.contains(symbol.at))
        .map(|output| ColumnId::new(&file.node, &output.name))
        .collect();
    let mut feeds = count_feeds(analysis, &fed);
    if !fed.is_empty() {
        feeds.columns += fed.len();
        feeds.models += 1;
    }
    ColumnSummary {
        name: symbol.name.clone(),
        how: Some("copied".to_string()),
        comes_from: sources
            .iter()
            .map(|source| link_column(analysis, source))
            .collect(),
        feeds: Some(feeds),
        ..ColumnSummary::default()
    }
}

pub fn summarize_model_column(
    analysis: &Analysis,
    column: &ColumnId,
    expression: Option<String>,
) -> ColumnSummary {
    let lineage = &analysis.project.lineage;
    let found = analysis.find_lineage(&column.node);
    let node_column = found.and_then(|node| node.find_column(&column.column));
    let mut summary = ColumnSummary {
        name: node_column.map_or(column.column.clone(), |found| found.name.clone()),
        data_type: node_column.and_then(|found| found.data_type.clone()),
        ..ColumnSummary::default()
    };
    let output = found
        .and_then(|node| node.variants.first())
        .and_then(|variant| {
            variant
                .lineage
                .outputs
                .iter()
                .find(|output| output.name.eq_ignore_ascii_case(&column.column))
        });
    summary.how = match (found.map(|node| node.summary.kind), output) {
        (Some(NodeKind::Source), _) => Some("source column".to_string()),
        (Some(NodeKind::Seed), _) => Some("seed column".to_string()),
        (_, Some(output)) => Some(transform_label(output.transform).to_string()),
        _ => None,
    };
    summary.expression = expression.or_else(|| {
        output
            .map(|output| output.expression.clone())
            .filter(|expression| !expression.is_empty())
    });
    let mut from_columns: Vec<ColumnId> = Vec::new();
    for edge in lineage.upstream_edges(column) {
        if !from_columns.contains(&edge.from) {
            from_columns.push(edge.from.clone());
        }
    }
    summary.comes_from = from_columns
        .iter()
        .map(|source| link_column(analysis, source))
        .collect();
    summary.feeds = Some(count_feeds(analysis, std::slice::from_ref(column)));
    if let Some(node_column) = node_column {
        summary.notes.extend(describe_coverage(
            node_column.coverage,
            node_column.detail.as_deref(),
        ));
    }
    summary
}

fn describe_coverage(coverage: ColumnCoverage, detail: Option<&str>) -> Option<String> {
    match coverage {
        ColumnCoverage::Declared => None,
        ColumnCoverage::Traced(confidence) => {
            confidence_note(confidence).map(|note| format!("Partly {note}."))
        }
        ColumnCoverage::Untraced(reason) => {
            let (reason, fix) = explain_untraced(reason, detail);
            Some(format!("Not traced: {reason}. To fix: {fix}."))
        }
    }
}

fn count_feeds(analysis: &Analysis, columns: &[ColumnId]) -> Feeds {
    let impact = analysis.project.lineage.gather_impact(columns);
    let mut models = BTreeSet::new();
    let mut row_use_models = BTreeSet::new();
    let mut count = 0;
    for layer in &impact.layers {
        count += layer.value_flow.len();
        models.extend(layer.value_flow.iter().map(|item| item.column.node.clone()));
        row_use_models.extend(layer.row_uses.iter().map(|item| item.node.clone()));
    }
    Feeds {
        columns: count,
        models: models.len(),
        row_use_models: row_use_models.len(),
    }
}

pub fn link_column(analysis: &Analysis, column: &ColumnId) -> LinkedName {
    LinkedName {
        text: analysis.display_column(column),
        // With the character, the click lands on the column, where Column Trace and
        // hover pick it up; VS Code reads `#L<line>,<character>`, both from 1.
        link: analysis.column_name_location(column).map(|location| {
            let start = location.range.start;
            match start.character {
                0 => format!("{}#L{}", location.uri, start.line + 1),
                character => {
                    format!("{}#L{},{}", location.uri, start.line + 1, character + 1)
                }
            }
        }),
    }
}

/// How a CTE column is made, from its expression text.
pub fn guess_transform(expression: &str, name: &str) -> &'static str {
    let lowered = expression.trim().to_ascii_lowercase();
    let is_name = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '`')
            && !text.starts_with(|c: char| c.is_ascii_digit())
    };
    if is_name(&lowered) {
        let last = lowered.rsplit('.').next().unwrap_or(&lowered);
        return match last.trim_matches('`') == name {
            true => "copied",
            false => "renamed",
        };
    }
    if lowered.starts_with('\'') || lowered.parse::<f64>().is_ok() || lowered == "null"
    {
        return "constant";
    }
    let compact: String = lowered.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.contains(" over (") || compact.contains(" over(") {
        return "window";
    }
    const AGGREGATES: [&str; 7] = [
        "sum(",
        "count(",
        "min(",
        "max(",
        "avg(",
        "group_concat(",
        "any_value(",
    ];
    if AGGREGATES.iter().any(|call| compact.starts_with(call)) {
        return "aggregated";
    }
    let cast_of_name = compact
        .split_once(" :> ")
        .is_some_and(|(value, _)| is_name(value.trim()));
    if compact.starts_with("cast(") || cast_of_name {
        return "cast";
    }
    "computed"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_lists_five_sources_then_counts_the_rest() {
        let comes_from = (1..=7)
            .map(|index| LinkedName {
                text: format!("m.c{index}"),
                link: None,
            })
            .collect();
        let summary = ColumnSummary {
            name: "total".to_string(),
            how: Some("aggregated".to_string()),
            data_type: Some("decimal(18,2)".to_string()),
            expression: Some("sum(\n    a\n    + b\n    + c\n)".to_string()),
            comes_from,
            feeds: Some(Feeds {
                columns: 3,
                models: 2,
                row_use_models: 1,
            }),
            notes: Vec::new(),
        };
        let expected = "**total** · aggregated · decimal(18,2)\n\n```sql\nsum(\na\n+ b …\n```\n\nComes from\n- m.c1\n- m.c2\n- m.c3\n- m.c4\n- m.c5\n- +2 more\n\nFeeds 3 columns in 2 models · used to filter or join in 1 model\n";
        assert_eq!(render_hover(&summary), expected);
    }

    #[test]
    fn wording_loses_kind_prefixes_and_scope() {
        let message = "UnknownColumn: `x` is not a column of any relation in scope";
        assert_eq!(
            standardize_wording(message),
            "`x` is not a column of any table this query reads"
        );
    }

    #[test]
    fn cte_columns_are_classified_from_their_text() {
        assert_eq!(guess_transform("s.amount", "amount"), "copied");
        assert_eq!(guess_transform("s.amount", "total"), "renamed");
        assert_eq!(guess_transform("sum(s.amount)", "total"), "aggregated");
        assert_eq!(guess_transform("lead(a) over (order by b)", "x"), "window");
        assert_eq!(guess_transform("s.d :> datetime(6)", "d"), "cast");
        assert_eq!(guess_transform("a + b", "c"), "computed");
        assert_eq!(guess_transform("'x'", "c"), "constant");
    }
}
