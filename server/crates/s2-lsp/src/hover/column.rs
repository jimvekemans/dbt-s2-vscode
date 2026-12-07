//! The facts of a column: of a model, a source or a seed, or of a select item of the
//! file being read.

use std::collections::BTreeSet;

use s2_cards::{Caveat, ColumnFacts, Feeds, Linked, Made, ReadFrom};
use s2_graph::{ColumnCoverage, ColumnId};
use s2_lineage::{
    Block, BlockOutput, Confidence, InputRole, InputSource, OutputSource, Transform,
};
use s2_project::{NodeKind, ProjectNode};
use s2_sourcemap::{TextSpan, UNKNOWN_TAG};
use s2_sql::locate_span;

use crate::analysis::{Analysis, FileIndex, LocatedSymbol, LocatedTarget, RenderIndex};
use crate::describe::explain_untraced;
use crate::hover::link::{link_column, link_node, write_place};
use crate::hover::typing::ItemTypes;
use crate::hover::written::{find_written_column_description, show_yaml_text};
use crate::navigate::{gather_item_sources, name_of_item, split_alias};

/// One render of a model's file, with the project around it.
pub struct ItemView<'a> {
    pub analysis: &'a Analysis,
    pub file: &'a FileIndex,
    pub render: &'a RenderIndex,
}

impl<'a> ItemView<'a> {
    pub fn new(
        analysis: &'a Analysis,
        file: &'a FileIndex,
        render: &'a RenderIndex,
    ) -> ItemView<'a> {
        ItemView {
            analysis,
            file,
            render,
        }
    }

    fn types(&self) -> ItemTypes<'a> {
        ItemTypes::new(self.analysis, self.render, &self.file.node)
    }
}

/// A column of a model, source or seed. A model's own select item gives more of it
/// (where it reads the column from), so it is described through its item.
pub fn describe_column(analysis: &Analysis, column: &ColumnId) -> ColumnFacts {
    let item = analysis.file_index(&column.node).and_then(|file| {
        let render = file.renders.first()?;
        let output = render
            .outputs
            .iter()
            .find(|output| output.name.eq_ignore_ascii_case(&column.column))?;
        Some((file, render, output.defined))
    });
    match item {
        Some((file, render, item)) => {
            describe_item(&ItemView::new(analysis, file, render), item, None)
        }
        None => describe_lineage_column(analysis, column),
    }
}

/// A select item: the model column when it is an output, else a step inside the file.
/// `read` is the use of a name that led here, whose ambiguity is told.
pub fn describe_item(
    view: &ItemView,
    item: TextSpan,
    read: Option<&LocatedSymbol>,
) -> ColumnFacts {
    let analysis = view.analysis;
    let render = view.render;
    let text = render.compiled.slice(item).trim();
    let (expression, _) = split_alias(text);
    let mut facts = match render.find_output(item) {
        Some(output) => {
            let column = ColumnId::new(&view.file.node, &output.name);
            let mut facts = describe_lineage_column(analysis, &column);
            facts.expression = (!expression.ends_with('*'))
                .then(|| show_expression(view, item, expression.len()))
                .or(facts.expression);
            facts
        }
        None => describe_step(view, item, expression),
    };
    let copies_a_name = !expression.is_empty()
        && expression
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '`');
    if copies_a_name || matches!(facts.made, Some(Made::Copied | Made::Renamed)) {
        facts.expression = None;
        facts.read_from = find_read_from(view, item);
    }
    facts
        .caveats
        .extend(read.and_then(describe_ambiguity(analysis)));
    drop_repeated_read(&mut facts);
    facts
}

/// The first `length` bytes of the select item without the white space before it, as
/// a card quotes them.
fn show_expression(view: &ItemView, item: TextSpan, length: usize) -> String {
    let written = view.render.compiled.slice(item);
    let start = item.start + (written.len() - written.trim_start().len());
    view.render
        .show_compiled(&view.file.template, TextSpan::new(start, start + length))
        .trim()
        .to_string()
}

/// The column a name leads to, with the ambiguity of the name told.
pub fn describe_column_read(
    analysis: &Analysis,
    column: &ColumnId,
    read: &LocatedSymbol,
) -> ColumnFacts {
    let mut facts = describe_column(analysis, column);
    facts.caveats.extend(describe_ambiguity(analysis)(read));
    facts
}

/// A column that a `select *` passes on, read at `symbol`.
pub fn describe_star_column(view: &ItemView, symbol: &LocatedSymbol) -> ColumnFacts {
    let analysis = view.analysis;
    let sources = gather_item_sources(analysis, view.render, symbol.at);
    let mut facts = ColumnFacts {
        name: symbol.name.clone(),
        made: Some(Made::Copied),
        data_type: view
            .types()
            .find_expression_type(symbol.at)
            .map(|found| found.to_string()),
        description: sources
            .first()
            .and_then(|source| find_description(analysis, source)),
        comes_from: gather_origins(analysis, &sources),
        ..ColumnFacts::default()
    };
    facts.read_from = find_cte_around_star(view, symbol).zip(sources.first()).map(
        |(input, source)| ReadFrom {
            input,
            column: link_column(analysis, source),
        },
    );
    drop_repeated_read(&mut facts);
    facts
}

/// What the YAML says of the column, or of the column it only copies.
fn find_description(analysis: &Analysis, column: &ColumnId) -> Option<String> {
    let mut current = column.clone();
    for _ in 0..MAX_COPIES {
        let node = analysis.find_project_node(&current.node)?;
        let declared = node
            .declared_columns
            .iter()
            .find(|declared| declared.name.eq_ignore_ascii_case(&current.column));
        let text = declared.map(|declared| declared.description.trim());
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            let written =
                find_written_column_description(analysis, node, &current.column);
            return Some(show_yaml_text(analysis, written, text.to_string()));
        }
        let copies =
            analysis
                .find_lineage(&current.node)
                .and_then(|lineage| lineage.variants.first())
                .and_then(|variant| {
                    variant.lineage.outputs.iter().find(|output| {
                        output.name.eq_ignore_ascii_case(&current.column)
                    })
                })
                .is_some_and(|output| {
                    matches!(output.transform, Transform::Copied | Transform::Renamed)
                });
        let parents = find_value_parents(analysis, &current);
        match (copies, parents.as_slice()) {
            (true, [only]) => current = only.clone(),
            _ => return None,
        }
    }
    None
}

/// A chain of copies this long is a loop.
const MAX_COPIES: usize = 32;

/// "Read from X, which takes it from Y" says nothing new when Y is where it comes from.
fn drop_repeated_read(facts: &mut ColumnFacts) {
    let repeated = facts
        .read_from
        .as_ref()
        .is_some_and(|read| facts.comes_from == [read.column.clone()]);
    if repeated {
        facts.read_from = None;
    }
}

/// What the lineage knows of a model, source or seed column.
fn describe_lineage_column(analysis: &Analysis, column: &ColumnId) -> ColumnFacts {
    let lineage = analysis.find_lineage(&column.node);
    let node_column = lineage.and_then(|node| node.find_column(&column.column));
    let node = analysis.find_project_node(&column.node);
    let output = lineage
        .and_then(|node| node.variants.first())
        .and_then(|variant| {
            variant
                .lineage
                .outputs
                .iter()
                .find(|output| output.name.eq_ignore_ascii_case(&column.column))
        });
    let made = match (node.map(|node| node.kind), output) {
        (Some(NodeKind::Source), _) => Some(Made::SourceColumn),
        (Some(NodeKind::Seed), _) => Some(Made::SeedColumn),
        (_, Some(output)) => Some(describe_made(output.transform)),
        _ => None,
    };
    let declared = node.and_then(|node| {
        node.declared_columns
            .iter()
            .find(|declared| declared.name.eq_ignore_ascii_case(&column.column))
    });
    let description = find_description(analysis, column);
    let parents: Vec<ColumnId> = find_value_parents(analysis, column);
    ColumnFacts {
        name: node_column.map_or(column.column.clone(), |found| found.name.clone()),
        made,
        data_type: analysis
            .find_engine_type(&column.node, &column.column)
            .map(str::to_string)
            .or_else(|| node_column.and_then(|found| found.data_type.clone()))
            .or_else(|| declared.and_then(|declared| declared.data_type.clone())),
        description,
        expression: output
            .map(|output| output.expression.clone())
            .filter(|expression| !expression.is_empty())
            .map(|expression| show_lineage_expression(node, expression)),
        read_from: None,
        comes_from: gather_origins(analysis, &parents),
        feeds: Some(count_feeds(analysis, column)),
        caveats: node_column
            .map(|found| describe_coverage(found.coverage, found.detail.as_deref()))
            .unwrap_or_default(),
    }
}

/// The lineage keeps an expression's text without its place in the compiled SQL: a
/// model that read the environment shows none of it.
fn show_lineage_expression(node: Option<&ProjectNode>, expression: String) -> String {
    let reads = node.is_some_and(|node| {
        node.renders.iter().any(|render| {
            render
                .source_map
                .as_ref()
                .is_none_or(|source_map| source_map.reads_environment())
        })
    });
    match reads {
        true => UNKNOWN_TAG.to_string(),
        false => expression,
    }
}

fn describe_made(transform: Transform) -> Made {
    match transform {
        Transform::Constant => Made::Constant,
        Transform::Copied => Made::Copied,
        Transform::Renamed => Made::Renamed,
        Transform::Cast => Made::Cast,
        Transform::Computed => Made::Computed,
        Transform::Aggregated => Made::Aggregated,
        Transform::Windowed => Made::Window,
    }
}

/// A column computed inside the file, before the model's own output.
fn describe_step(view: &ItemView, item: TextSpan, expression: &str) -> ColumnFacts {
    let analysis = view.analysis;
    let name = name_of_item(view.render, item);
    let made = describe_made_by_text(expression, &name);
    let sources = match made {
        Made::Window => Vec::new(),
        _ => gather_item_sources(analysis, view.render, item),
    };
    let copied = matches!(made, Made::Copied | Made::Renamed);
    let description = match (copied, sources.as_slice()) {
        (true, [only]) => find_description(analysis, only),
        _ => None,
    };
    ColumnFacts {
        data_type: view
            .types()
            .find_item_type(item)
            .map(|found| found.to_string()),
        description,
        expression: Some(show_expression(view, item, expression.len())),
        made: Some(made),
        comes_from: gather_origins(analysis, &sources),
        name,
        ..ColumnFacts::default()
    }
}

/// How a step is made, from the text of its expression.
fn describe_made_by_text(expression: &str, name: &str) -> Made {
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
            true => Made::Copied,
            false => Made::Renamed,
        };
    }
    if lowered.starts_with('\'') || lowered.parse::<f64>().is_ok() || lowered == "null"
    {
        return Made::Constant;
    }
    let compact: String = lowered.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.contains(" over (") || compact.contains(" over(") {
        return Made::Window;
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
        return Made::Aggregated;
    }
    let cast_of_name = compact
        .split_once(" :> ")
        .is_some_and(|(value, _)| is_name(value.trim()));
    if compact.starts_with("cast(") || cast_of_name {
        return Made::Cast;
    }
    Made::Computed
}

/// The input an item copies one column from, and the column it takes it from.
fn find_read_from(view: &ItemView, item: TextSpan) -> Option<ReadFrom> {
    let analysis = view.analysis;
    let render = view.render;
    let lineage = analysis.query_lineage(&view.file.node, render.variant)?;
    let shape = &lineage.shape;
    for block in &shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for output in &select.outputs {
            let BlockOutput::Column {
                from: OutputSource::Copy(copied),
                at,
                ..
            } = output
            else {
                continue;
            };
            if locate_span(&render.compiled, *at) != Some(item) {
                continue;
            }
            let input = select.inputs.get(copied.input)?;
            let sources = gather_item_sources(analysis, render, item);
            let [source] = sources.as_slice() else {
                return None;
            };
            let input = match &input.source {
                InputSource::Block(_) => {
                    describe_cte_input(view, input.at, &input.name)
                }
                InputSource::Relation(_) => {
                    describe_relation_input(analysis, &input.name, source)
                }
                InputSource::Opaque => return None,
            }?;
            return Some(ReadFrom {
                input,
                column: link_column(analysis, source),
            });
        }
    }
    None
}

/// The input as written in the FROM, linked to the model it reads.
fn describe_relation_input(
    analysis: &Analysis,
    written: &str,
    source: &ColumnId,
) -> Option<Linked> {
    let linked = link_node(analysis, &source.node);
    Some(Linked {
        text: written.to_string(),
        target: linked.target,
    })
}

/// A CTE read in a FROM: linked to where the CTE is defined.
fn describe_cte_input(
    view: &ItemView,
    from_item: s2_sql::sqlparser::tokenizer::Span,
    written: &str,
) -> Option<Linked> {
    let at = locate_span(&view.render.compiled, from_item)?;
    let definition = view
        .render
        .symbols_within(at)
        .find_map(|symbol| match symbol.targets.as_slice() {
            [LocatedTarget::Definition(definition)]
                if symbol.kind == s2_lineage::SymbolKind::Cte =>
            {
                Some(*definition)
            }
            _ => None,
        })?;
    Some(link_definition_in_file(view, definition, written))
}

/// The CTE whose body holds the star `symbol` reads through.
fn find_cte_around_star(view: &ItemView, symbol: &LocatedSymbol) -> Option<Linked> {
    let [LocatedTarget::Definition(star)] = symbol.targets.as_slice() else {
        return None;
    };
    let cte = view
        .render
        .symbols
        .iter()
        .filter_map(|other| match other.targets.as_slice() {
            [LocatedTarget::Definition(definition)]
                if other.kind == s2_lineage::SymbolKind::Cte =>
            {
                Some((*definition, other.name.clone()))
            }
            _ => None,
        })
        .find(|(definition, _)| {
            view.render
                .find_cte_body(*definition)
                .is_some_and(|body| body.contains(*star))
        })?;
    Some(link_definition_in_file(view, cte.0, &cte.1))
}

/// A place in this render's SQL, as a link into the template.
pub fn link_definition_in_file(view: &ItemView, at: TextSpan, text: &str) -> Linked {
    match view.analysis.location_in_file(view.file, view.render, at) {
        Some(location) => Linked::new(text, write_place(&location)),
        None => Linked::plain(text),
    }
}

fn describe_ambiguity(
    analysis: &Analysis,
) -> impl Fn(&LocatedSymbol) -> Option<Caveat> + '_ {
    move |symbol| {
        if symbol.targets.len() < 2 {
            return None;
        }
        let columns: Vec<Linked> = symbol
            .targets
            .iter()
            .filter_map(|target| match target {
                LocatedTarget::Column(column) => Some(link_column(analysis, column)),
                _ => None,
            })
            .collect();
        Some(Caveat::Ambiguous(columns))
    }
}

fn describe_coverage(coverage: ColumnCoverage, detail: Option<&str>) -> Vec<Caveat> {
    match coverage {
        ColumnCoverage::Declared => Vec::new(),
        ColumnCoverage::Traced(Confidence::Certain) => Vec::new(),
        ColumnCoverage::Traced(Confidence::ThroughUnknownColumns) => {
            vec![Caveat::ThroughUnknownColumns]
        }
        ColumnCoverage::Traced(Confidence::Ambiguous) => {
            vec![Caveat::Ambiguous(Vec::new())]
        }
        ColumnCoverage::Untraced(reason) => {
            let (reason, fix) = explain_untraced(reason, detail);
            vec![Caveat::NotTraced { reason, fix }]
        }
    }
}

/// The columns whose value flows into `column`, one model up.
fn find_value_parents(analysis: &Analysis, column: &ColumnId) -> Vec<ColumnId> {
    let mut parents: Vec<ColumnId> = Vec::new();
    for edge in analysis.upstream_edges(column) {
        if edge.role == InputRole::Value && !parents.contains(&edge.from) {
            parents.push(edge.from.clone());
        }
    }
    parents
}

/// Where the values of `columns` start: the columns no other column feeds.
fn gather_origins(analysis: &Analysis, columns: &[ColumnId]) -> Vec<Linked> {
    let mut seen: BTreeSet<ColumnId> = BTreeSet::new();
    let mut origins: Vec<ColumnId> = Vec::new();
    let mut waiting: Vec<ColumnId> = columns.iter().rev().cloned().collect();
    while let Some(column) = waiting.pop() {
        if !seen.insert(column.clone()) {
            continue;
        }
        let parents = find_value_parents(analysis, &column);
        match parents.is_empty() {
            true => origins.push(column),
            false => waiting.extend(parents.into_iter().rev()),
        }
    }
    origins
        .iter()
        .map(|origin| link_column(analysis, origin))
        .collect()
}

fn count_feeds(analysis: &Analysis, column: &ColumnId) -> Feeds {
    let counts = analysis.project.lineage.count_impact(column);
    Feeds {
        columns: counts.columns,
        models: counts.models,
        row_use_models: counts.row_use_models,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_classified_from_their_text() {
        assert_eq!(describe_made_by_text("s.amount", "amount"), Made::Copied);
        assert_eq!(describe_made_by_text("s.amount", "total"), Made::Renamed);
        assert_eq!(
            describe_made_by_text("sum(s.amount)", "total"),
            Made::Aggregated
        );
        assert_eq!(
            describe_made_by_text("lead(a) over (order by b)", "x"),
            Made::Window
        );
        assert_eq!(describe_made_by_text("s.d :> datetime(6)", "d"), Made::Cast);
        assert_eq!(describe_made_by_text("a + b", "c"), Made::Computed);
        assert_eq!(describe_made_by_text("'x'", "c"), Made::Constant);
    }
}
