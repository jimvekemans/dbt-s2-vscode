//! The names the analysis found in one render of a model, each with what it is and
//! which thing it names: what colours and highlights are made of.

use std::collections::HashMap;

use s2_graph::ColumnId;
use s2_lineage::SymbolKind;
use s2_outline::{NameKind, NameRole};
use s2_project::NodeId;
use s2_sourcemap::{TemplateLocation, TextSpan};

use crate::analysis::{Analysis, LocatedSymbol, LocatedTarget, RenderIndex};
use crate::documents::TextChange;
use crate::navigate::split_alias;

/// One place of a name in the compiled SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundName {
    pub at: TextSpan,
    pub kind: NameKind,
    pub role: NameRole,
    pub thing: Thing,
}

/// What a name stands for; two places of the same thing are highlighted together.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Thing {
    /// A CTE, an alias or a select item of this query, by the span that defines it.
    Defined(TextSpan),
    Column(ColumnId),
    Node(NodeId),
    /// A column that a star passes on.
    ThroughStar {
        star: TextSpan,
        column: String,
    },
}

/// Uses first, then the places that define something, by start.
pub fn gather_names(analysis: &Analysis, render: &RenderIndex) -> Vec<FoundName> {
    let relations: HashMap<TextSpan, &LocatedSymbol> = render
        .symbols
        .iter()
        .filter(|symbol| matches!(symbol.kind, SymbolKind::Cte | SymbolKind::Relation))
        .map(|symbol| (symbol.at, symbol))
        .collect();
    let mut names = Vec::new();
    let mut definitions: Vec<FoundName> = Vec::new();
    let mut define = |at: TextSpan, kind: NameKind| {
        if !definitions.iter().any(|known| known.at == at) {
            definitions.push(FoundName {
                at,
                kind,
                role: NameRole::Defined,
                thing: Thing::Defined(at),
            });
        }
    };
    for symbol in &render.symbols {
        let used = |kind: NameKind, thing: Thing| FoundName {
            at: symbol.at,
            kind,
            role: NameRole::Used,
            thing,
        };
        let first = symbol.targets.first();
        match (symbol.kind, first) {
            (SymbolKind::Relation, Some(LocatedTarget::Node(node)))
                if analysis.find_project_node(node).is_some() =>
            {
                names.push(used(NameKind::Relation, Thing::Node(node.clone())));
            }
            (SymbolKind::Cte, Some(LocatedTarget::Definition(cte))) => {
                define(*cte, NameKind::Cte);
                names.push(used(NameKind::Cte, Thing::Defined(*cte)));
            }
            (SymbolKind::TableAlias, Some(LocatedTarget::Definition(alias))) => {
                let thing = match relations.get(alias) {
                    Some(relation) => thing_of_relation(analysis, relation),
                    None => {
                        define(*alias, NameKind::TableAlias);
                        Some(Thing::Defined(*alias))
                    }
                };
                if let Some(thing) = thing {
                    names.push(used(NameKind::TableAlias, thing));
                }
            }
            (SymbolKind::Column | SymbolKind::ColumnAlias, Some(target)) => {
                let kind = match symbol.kind {
                    SymbolKind::ColumnAlias => NameKind::ColumnAlias,
                    _ => NameKind::Column,
                };
                let thing = match target {
                    LocatedTarget::Definition(item) if render.is_star(*item) => {
                        Thing::ThroughStar {
                            star: *item,
                            column: symbol.name.to_lowercase(),
                        }
                    }
                    LocatedTarget::Definition(item) => Thing::Defined(*item),
                    LocatedTarget::Column(column) => Thing::Column(column.clone()),
                    LocatedTarget::Node(node) => Thing::Node(node.clone()),
                };
                names.push(used(kind, thing));
            }
            _ => {}
        }
    }
    for cte in gather_cte_names(render) {
        define(cte, NameKind::Cte);
    }
    let items = render
        .items
        .iter()
        .copied()
        .chain(render.outputs.iter().map(|output| output.defined));
    for item in items {
        if let Some(alias) = find_alias(render, item) {
            definitions.push(FoundName {
                at: alias,
                kind: NameKind::ColumnAlias,
                role: NameRole::Defined,
                thing: Thing::Defined(item),
            });
        }
    }
    definitions.dedup_by(|left, right| left.at == right.at);
    names.extend(definitions);
    names.sort_by_key(|name| (name.at.start, name.at.end));
    names.dedup_by(|left, right| left.at == right.at && left.role == right.role);
    names
}

fn thing_of_relation(analysis: &Analysis, relation: &LocatedSymbol) -> Option<Thing> {
    match relation.targets.first()? {
        LocatedTarget::Definition(cte) => Some(Thing::Defined(*cte)),
        LocatedTarget::Node(node) => analysis
            .find_project_node(node)
            .map(|_| Thing::Node(node.clone())),
        LocatedTarget::Column(_) => None,
    }
}

/// The names of the CTEs of the model's query, read or not.
pub(crate) fn gather_cte_names(render: &RenderIndex) -> Vec<TextSpan> {
    let parsed = s2_sql::parse_statements(render.compiled.as_str());
    let ctes = s2_sql::find_model_query(&parsed)
        .and_then(|query| query.with.as_ref())
        .map(|with| with.cte_tables.as_slice())
        .unwrap_or_default();
    ctes.iter()
        .filter_map(|cte| s2_sql::locate_span(&render.compiled, cte.alias.name.span))
        .collect()
}

/// The alias of `expression as alias`.
fn find_alias(render: &RenderIndex, item: TextSpan) -> Option<TextSpan> {
    let text = render.compiled.slice(item);
    let trimmed = text.trim_end();
    let (_, alias) = split_alias(trimmed);
    let alias = alias?;
    let end = item.start + trimmed.len();
    Some(TextSpan::new(end - alias.len(), end))
}

/// A place of the compiled SQL in the text on screen: only text the template holds as
/// written, and not inside what changed since the analysis.
pub fn place_on_screen(
    render: &RenderIndex,
    change: &TextChange,
    compiled: TextSpan,
) -> Option<TextSpan> {
    match render.template_location(compiled) {
        TemplateLocation::Exact(span) => change.forward_span(span),
        _ => None,
    }
}
