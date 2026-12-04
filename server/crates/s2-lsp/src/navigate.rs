//! What is at a template position, and where it leads: one hop upstream (definition)
//! or downstream (references).

use std::collections::BTreeSet;

use s2_graph::ColumnId;
use s2_lineage::{SymbolKind, UsageRole};
use s2_project::NodeId;
use s2_sourcemap::TextSpan;
use s2_sql::locate_span;

use crate::analysis::{
    Analysis, CompiledHit, FileIndex, LocatedSymbol, LocatedTarget, RenderIndex,
};
use crate::jinja::{JinjaSpot, find_jinja_spot};
use crate::protocol::{ColumnAt, ColumnAtKind, FileLocation};

/// The thing under the cursor.
pub enum Spot<'a> {
    Symbol {
        file: &'a FileIndex,
        render: &'a RenderIndex,
        symbol: &'a LocatedSymbol,
    },
    /// A select item: the cursor is on its alias, or in a macro call that renders it.
    Item {
        file: &'a FileIndex,
        render: &'a RenderIndex,
        item: TextSpan,
        macro_name: Option<String>,
    },
    /// `ref(...)`, `source(...)` or a string naming a model.
    Node(NodeId),
    Macro(String),
    /// Inside a macro call whose output is not one select item.
    MacroOutput {
        render: &'a RenderIndex,
        output: TextSpan,
        macro_name: Option<String>,
    },
}

pub fn find_spot<'a>(
    analysis: &'a Analysis,
    file: &'a FileIndex,
    offset: usize,
) -> Option<Spot<'a>> {
    if let Some(jinja) = find_jinja_spot(file.template.as_str(), offset) {
        return find_spot_in_jinja(analysis, file, offset, jinja);
    }
    for render in &file.renders {
        for hit in render.compiled_hits(offset) {
            let CompiledHit::Exact(compiled) = hit else {
                continue;
            };
            if let Some(symbol) = render.symbol_at(compiled) {
                return Some(Spot::Symbol {
                    file,
                    render,
                    symbol,
                });
            }
            let point = TextSpan::new(compiled, compiled);
            if let Some(item) = render.item_holding(point) {
                return Some(Spot::Item {
                    file,
                    render,
                    item,
                    macro_name: None,
                });
            }
        }
    }
    None
}

fn find_spot_in_jinja<'a>(
    analysis: &'a Analysis,
    file: &'a FileIndex,
    offset: usize,
    jinja: JinjaSpot,
) -> Option<Spot<'a>> {
    if let Some(node) = resolve_named_node(analysis, &jinja) {
        return Some(Spot::Node(node));
    }
    for render in &file.renders {
        for hit in render.compiled_hits(offset) {
            match hit {
                CompiledHit::Exact(compiled) => {
                    if let Some(symbol) = render.symbol_at(compiled) {
                        return Some(Spot::Symbol {
                            file,
                            render,
                            symbol,
                        });
                    }
                }
                CompiledHit::MacroOutput(output) => {
                    let macro_name = jinja.outer_call.clone();
                    return Some(match find_item_of_output(render, output) {
                        Some(item) => Spot::Item {
                            file,
                            render,
                            item,
                            macro_name,
                        },
                        None => Spot::MacroOutput {
                            render,
                            output,
                            macro_name,
                        },
                    });
                }
            }
        }
    }
    let on_macro_name = jinja.identifier.filter(|name| analysis.has_macro(name));
    on_macro_name.map(Spot::Macro)
}

/// The select item a macro's output is part of, or the one item it renders whole
/// (whitespace around it aside).
fn find_item_of_output(render: &RenderIndex, output: TextSpan) -> Option<TextSpan> {
    let text = render.compiled.slice(output);
    let leading = text.len() - text.trim_start().len();
    let trailing = text.len() - text.trim_end().len();
    let trimmed = TextSpan::new(output.start + leading, output.end - trailing);
    if let Some(item) = render.item_holding(trimmed) {
        return Some(item);
    }
    let inside: Vec<TextSpan> = render
        .items
        .iter()
        .copied()
        .filter(|item| trimmed.contains(*item))
        .collect();
    match inside.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// `ref('m')`, `source('s', 't')`, or a string that names a model, seed or source
/// (as in a list of dependencies).
fn resolve_named_node(analysis: &Analysis, jinja: &JinjaSpot) -> Option<NodeId> {
    let call = jinja.call.as_deref().unwrap_or_default();
    match call {
        "ref" => analysis.find_node_named(jinja.arguments.last()?),
        "source" if jinja.arguments.len() >= 2 => {
            analysis.find_source(&jinja.arguments[0], &jinja.arguments[1])
        }
        _ => {
            let text = jinja.string.as_deref()?;
            match text.split_once('.') {
                Some((source_name, table)) => analysis.find_source(source_name, table),
                None => analysis.find_node_named(text),
            }
        }
    }
}

/// One hop upstream.
pub fn find_definitions(analysis: &Analysis, spot: &Spot) -> Vec<FileLocation> {
    match spot {
        Spot::Symbol {
            file,
            render,
            symbol,
        } => {
            let through_star = symbol.targets.iter().any(|target| {
                matches!(target, LocatedTarget::Definition(span) if is_star(render, *span))
            });
            let upstream = match through_star {
                true => gather_item_sources(analysis, render, symbol.at),
                false => Vec::new(),
            };
            if !upstream.is_empty() {
                return upstream
                    .iter()
                    .filter_map(|column| analysis.column_location(column))
                    .collect();
            }
            symbol
                .targets
                .iter()
                .filter_map(|target| locate_target(analysis, file, render, target))
                .collect()
        }
        Spot::Item {
            macro_name: Some(name),
            ..
        }
        | Spot::MacroOutput {
            macro_name: Some(name),
            ..
        } if analysis.has_macro(name) => {
            analysis.macro_location(name).into_iter().collect()
        }
        Spot::Item {
            file, render, item, ..
        } => {
            let mut locations = Vec::new();
            for symbol in render.symbols_within(*item) {
                for target in &symbol.targets {
                    let found = locate_target(analysis, file, render, target);
                    if let Some(location) =
                        found.filter(|found| !locations.contains(found))
                    {
                        locations.push(location);
                    }
                }
            }
            locations
        }
        Spot::Node(node) => analysis.node_location(node).into_iter().collect(),
        Spot::Macro(name) => analysis.macro_location(name).into_iter().collect(),
        Spot::MacroOutput { .. } => Vec::new(),
    }
}

fn locate_target(
    analysis: &Analysis,
    file: &FileIndex,
    render: &RenderIndex,
    target: &LocatedTarget,
) -> Option<FileLocation> {
    match target {
        LocatedTarget::Definition(span) => {
            analysis.location_in_file(file, render, *span)
        }
        LocatedTarget::Column(column) => analysis.column_location(column),
        LocatedTarget::Node(node) => analysis.node_location(node),
    }
}

/// The column a spot is about, in the terms of the project graph.
pub enum SpotColumn {
    /// A model or source column.
    Model(ColumnId),
    /// A CTE or subquery column of this file: its select item (or the star it comes
    /// through), its name, and the span its sources are resolved from.
    Step {
        item: TextSpan,
        name: String,
        origin: TextSpan,
    },
}

pub fn find_spot_column(spot: &Spot) -> Option<SpotColumn> {
    match spot {
        Spot::Symbol { symbol, render, .. } => {
            if !matches!(symbol.kind, SymbolKind::Column | SymbolKind::ColumnAlias) {
                return None;
            }
            match symbol.targets.first()? {
                LocatedTarget::Column(column) => {
                    Some(SpotColumn::Model(column.clone()))
                }
                LocatedTarget::Definition(item) => {
                    let origin = symbol.at;
                    Some(classify_item(spot, render, *item, &symbol.name, origin))
                }
                LocatedTarget::Node(_) => None,
            }
        }
        Spot::Item { render, item, .. } => {
            let name = name_of_item(render, *item);
            Some(classify_item(spot, render, *item, &name, *item))
        }
        _ => None,
    }
}

fn classify_item(
    spot: &Spot,
    render: &RenderIndex,
    item: TextSpan,
    name: &str,
    origin: TextSpan,
) -> SpotColumn {
    let node = match spot {
        Spot::Symbol { file, .. } | Spot::Item { file, .. } => &file.node,
        _ => unreachable!("only symbols and items hold columns"),
    };
    match render.find_output(item) {
        Some(output) => SpotColumn::Model(ColumnId::new(node, &output.name)),
        None => SpotColumn::Step {
            item,
            name: name.to_lowercase(),
            origin,
        },
    }
}

pub fn describe_column_at(analysis: &Analysis, spot: &Spot) -> Option<ColumnAt> {
    let name = match spot {
        Spot::Symbol { symbol, .. } => symbol.name.clone(),
        Spot::Item { render, item, .. } => name_of_item(render, *item),
        _ => return None,
    };
    let (kind, columns) = match find_spot_column(spot)? {
        SpotColumn::Model(column) => {
            let is_here = match spot {
                Spot::Symbol { file, .. } | Spot::Item { file, .. } => {
                    file.node == column.node
                }
                _ => false,
            };
            let kind = match is_here {
                true => ColumnAtKind::Output,
                false => ColumnAtKind::Upstream,
            };
            (kind, vec![column])
        }
        SpotColumn::Step { origin, .. } => {
            let (Spot::Symbol { render, .. } | Spot::Item { render, .. }) = spot else {
                return None;
            };
            (
                ColumnAtKind::Step,
                gather_item_sources(analysis, render, origin),
            )
        }
    };
    Some(ColumnAt {
        name,
        kind,
        columns: columns
            .iter()
            .map(|column| analysis.column_ref(column))
            .collect(),
        stale: analysis.is_stale(),
    })
}

/// Downstream: where the column is read in the models that read this one, plus the
/// uses of a CTE column inside its own file.
pub fn find_references(
    analysis: &Analysis,
    spot: &Spot,
    include_declaration: bool,
) -> Vec<FileLocation> {
    let mut locations = Vec::new();
    if include_declaration {
        locations.extend(find_definitions_of_spot_itself(analysis, spot));
    }
    match find_spot_column(spot) {
        Some(SpotColumn::Model(column)) => {
            locations.extend(gather_downstream_uses(analysis, &column));
        }
        Some(SpotColumn::Step { item, name, .. }) => {
            let (Spot::Symbol { file, render, .. } | Spot::Item { file, render, .. }) =
                spot
            else {
                return locations;
            };
            locations.extend(gather_local_uses(analysis, file, render, item, &name));
        }
        None => {}
    }
    let mut seen = BTreeSet::new();
    locations.retain(|location| seen.insert(location_key(location)));
    locations
}

fn location_key(location: &FileLocation) -> (String, u32, u32) {
    let start = location.range.start;
    (location.uri.clone(), start.line, start.character)
}

fn find_definitions_of_spot_itself(
    analysis: &Analysis,
    spot: &Spot,
) -> Vec<FileLocation> {
    match find_spot_column(spot) {
        Some(SpotColumn::Model(column)) => {
            analysis.column_location(&column).into_iter().collect()
        }
        Some(SpotColumn::Step { item, .. }) => match spot {
            Spot::Symbol { file, render, .. } | Spot::Item { file, render, .. } => {
                analysis
                    .location_in_file(file, render, item)
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

/// Every symbol in the models reading `column.node` that resolves to `column`; where a
/// reading model has none (a star), its output that takes the value.
pub fn gather_downstream_uses(
    analysis: &Analysis,
    column: &ColumnId,
) -> Vec<FileLocation> {
    let mut locations = Vec::new();
    for child in analysis.children_of(&column.node) {
        let Some(file) = analysis.file_index(child) else {
            continue;
        };
        let before = locations.len();
        for render in &file.renders {
            for symbol in &render.symbols {
                if symbol_reads(analysis, render, symbol, column) {
                    locations
                        .extend(analysis.location_in_file(file, render, symbol.at));
                }
            }
        }
        if locations.len() > before {
            continue;
        }
        for edge in analysis.project.lineage.downstream_edges(column) {
            if edge.to.node == *child {
                locations.extend(analysis.output_location(&edge.to));
            }
        }
    }
    locations
}

/// The symbol names the column directly, or through CTEs and stars of its file.
pub fn symbol_reads(
    analysis: &Analysis,
    render: &RenderIndex,
    symbol: &LocatedSymbol,
    column: &ColumnId,
) -> bool {
    if !matches!(symbol.kind, SymbolKind::Column | SymbolKind::ColumnAlias) {
        return false;
    }
    let wanted = LocatedTarget::Column(column.clone());
    if symbol.targets.contains(&wanted) {
        return true;
    }
    let through_definition = symbol
        .targets
        .iter()
        .any(|target| matches!(target, LocatedTarget::Definition(_)));
    through_definition
        && gather_item_sources(analysis, render, symbol.at).contains(column)
}

/// The first place in `node`'s file that reads `column`: a column reference, else the
/// relation it is read from.
pub fn find_use_in(
    analysis: &Analysis,
    node: &NodeId,
    column: &ColumnId,
) -> Option<FileLocation> {
    let file = analysis.file_index(node)?;
    for render in &file.renders {
        let symbol = render
            .symbols
            .iter()
            .find(|symbol| symbol_reads(analysis, render, symbol, column));
        if let Some(symbol) = symbol {
            return analysis.location_in_file(file, render, symbol.at);
        }
    }
    let wanted = LocatedTarget::Node(column.node.clone());
    file.renders.iter().find_map(|render| {
        let symbol = render
            .symbols
            .iter()
            .find(|symbol| symbol.targets.contains(&wanted))?;
        analysis.location_in_file(file, render, symbol.at)
    })
}

/// Where `node` filters or joins on `column` in the given role, else any use of it.
pub fn find_row_use_in(
    analysis: &Analysis,
    node: &NodeId,
    column: &ColumnId,
    role: UsageRole,
) -> Option<FileLocation> {
    let lineage = &analysis.project.lineage;
    let file = analysis.file_index(node)?;
    let found = file.renders.iter().find_map(|render| {
        let query = analysis.query_lineage(node, render.variant)?;
        let usage = query.row_dependencies.iter().find(|usage| {
            usage.role == role && lineage.resolve_column(&usage.column) == *column
        })?;
        let at = locate_span(&render.compiled, usage.at)?;
        analysis.location_in_file(file, render, at)
    });
    found.or_else(|| find_use_in(analysis, node, column))
}

fn gather_local_uses(
    analysis: &Analysis,
    file: &FileIndex,
    render: &RenderIndex,
    item: TextSpan,
    name: &str,
) -> Vec<FileLocation> {
    let mut locations = Vec::new();
    let through_star = is_star(render, item);
    for symbol in &render.symbols {
        let same_name = !through_star || symbol.name.eq_ignore_ascii_case(name);
        if same_name && symbol.targets.contains(&LocatedTarget::Definition(item)) {
            locations.extend(analysis.location_in_file(file, render, symbol.at));
        }
    }
    let outputs = gather_outputs_fed_by(render, item)
        .into_iter()
        .filter(|output| !through_star || output.eq_ignore_ascii_case(name));
    for output in outputs {
        let column = ColumnId::new(&file.node, &output);
        locations.extend(gather_downstream_uses(analysis, &column));
    }
    locations
}

/// The model columns a select item takes its value from, following CTEs and stars
/// inside the file.
pub fn gather_item_sources(
    analysis: &Analysis,
    render: &RenderIndex,
    item: TextSpan,
) -> Vec<ColumnId> {
    let mut sources = Vec::new();
    let mut visited = BTreeSet::from([(item.start, item.end)]);
    gather_sources_into(analysis, render, item, &mut visited, &mut sources);
    sources
}

fn gather_sources_into(
    analysis: &Analysis,
    render: &RenderIndex,
    item: TextSpan,
    visited: &mut BTreeSet<(usize, usize)>,
    sources: &mut Vec<ColumnId>,
) {
    let column_kinds = [SymbolKind::Column, SymbolKind::ColumnAlias];
    let symbols: Vec<&LocatedSymbol> = render
        .symbols_within(item)
        .filter(|symbol| column_kinds.contains(&symbol.kind))
        .collect();
    for symbol in symbols {
        for target in &symbol.targets {
            match target {
                LocatedTarget::Column(column) => {
                    if !sources.contains(column) {
                        sources.push(column.clone());
                    }
                }
                LocatedTarget::Definition(definition) => {
                    if !visited.insert((definition.start, definition.end)) {
                        continue;
                    }
                    match is_star(render, *definition) {
                        true => gather_star_sources(
                            analysis,
                            render,
                            *definition,
                            &symbol.name,
                            visited,
                            sources,
                        ),
                        false => gather_sources_into(
                            analysis,
                            render,
                            *definition,
                            visited,
                            sources,
                        ),
                    }
                }
                LocatedTarget::Node(_) => {}
            }
        }
    }
}

pub fn is_star(render: &RenderIndex, span: TextSpan) -> bool {
    render.is_star(span)
}

/// A column that comes through `select *`: from the relations named right after the
/// star, before the next column reference (the `from` of that select).
fn gather_star_sources(
    analysis: &Analysis,
    render: &RenderIndex,
    star: TextSpan,
    column: &str,
    visited: &mut BTreeSet<(usize, usize)>,
    sources: &mut Vec<ColumnId>,
) {
    let following = render
        .symbols
        .iter()
        .filter(|symbol| symbol.at.start >= star.end)
        .take_while(|symbol| {
            !matches!(symbol.kind, SymbolKind::Column | SymbolKind::ColumnAlias)
        })
        .filter(|symbol| matches!(symbol.kind, SymbolKind::Relation | SymbolKind::Cte));
    for symbol in following {
        for target in &symbol.targets {
            match target {
                LocatedTarget::Node(node) => {
                    let candidate = ColumnId::new(node, column);
                    let known = analysis
                        .find_lineage(node)
                        .is_none_or(|lineage| lineage.find_column(column).is_some());
                    if known && !sources.contains(&candidate) {
                        sources.push(candidate);
                    }
                }
                LocatedTarget::Definition(cte) => {
                    let body = render.find_cte_body(*cte);
                    let inner = render.items.iter().copied().find(|item| {
                        body.is_some_and(|body| body.contains(*item))
                            && name_of_item(render, *item).eq_ignore_ascii_case(column)
                    });
                    if let Some(inner) = inner
                        && visited.insert((inner.start, inner.end))
                    {
                        gather_sources_into(analysis, render, inner, visited, sources);
                    }
                }
                LocatedTarget::Column(_) => {}
            }
        }
    }
}

/// The outputs of the model whose value passes through the select item.
pub fn gather_outputs_fed_by(render: &RenderIndex, item: TextSpan) -> Vec<String> {
    render
        .outputs
        .iter()
        .filter(|output| {
            let mut visited = BTreeSet::new();
            reaches_item(render, output.computed, item, &mut visited)
        })
        .map(|output| output.name.clone())
        .collect()
}

fn reaches_item(
    render: &RenderIndex,
    from: TextSpan,
    wanted: TextSpan,
    visited: &mut BTreeSet<(usize, usize)>,
) -> bool {
    if from == wanted {
        return true;
    }
    if !visited.insert((from.start, from.end)) {
        return false;
    }
    let definitions: Vec<TextSpan> = render
        .symbols_within(from)
        .flat_map(|symbol| &symbol.targets)
        .filter_map(|target| match target {
            LocatedTarget::Definition(span) => Some(*span),
            _ => None,
        })
        .collect();
    definitions
        .into_iter()
        .any(|definition| reaches_item(render, definition, wanted, visited))
}

/// The alias of `expression as alias`, else the last name of the expression.
pub fn name_of_item(render: &RenderIndex, item: TextSpan) -> String {
    if let Some(output) = render.find_output(item) {
        return output.name.clone();
    }
    let text = render.compiled.slice(item).trim();
    let (_, alias) = split_alias(text);
    let name = alias
        .unwrap_or_else(|| text.rsplit(['.', ' ', '\n', '\t']).next().unwrap_or(text));
    name.trim_matches(['`', '"']).to_lowercase()
}

/// `(expression, alias)` of a select item's text.
pub fn split_alias(text: &str) -> (&str, Option<&str>) {
    let lowered = text.to_ascii_lowercase();
    let Some(position) = lowered.rfind(" as ").or_else(|| lowered.rfind("\nas "))
    else {
        return (text, None);
    };
    let alias = text[position + 4..].trim();
    let is_name = !alias.is_empty()
        && alias
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '`' || c == '"');
    match is_name {
        true => (text[..position].trim_end(), Some(alias)),
        false => (text, None),
    }
}
