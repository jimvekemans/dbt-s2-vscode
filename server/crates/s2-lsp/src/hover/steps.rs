//! The facts of what a model's SQL names itself: a star, a CTE, a table alias.

use s2_cards::{
    AliasFacts, AliasTarget, CteFacts, CteReader, Linked, StarColumns, StarFacts,
};
use s2_lineage::{BaseColumn, Block, BlockId, InputSource, QueryShape, SymbolKind};
use s2_sourcemap::TextSpan;
use s2_sql::locate_span;

use crate::analysis::{LocatedTarget, RenderIndex};
use crate::hover::column::{ItemView, link_definition_in_file};
use crate::hover::link::{link_declaration, link_node};
use crate::hover::table::describe_table;
use crate::names::gather_cte_names;
use crate::stars::{StarInput, find_columns_of_body, find_star_inputs};

pub fn describe_star(view: &ItemView, star: TextSpan) -> Option<StarFacts> {
    let analysis = view.analysis;
    let lineage = analysis.query_lineage(&view.file.node, view.render.variant)?;
    let inputs = find_star_inputs(analysis, lineage, &view.render.compiled, star);
    if inputs.is_empty() {
        return None;
    }
    let linked: Vec<Linked> = inputs
        .iter()
        .map(|input| describe_input(view, input.name.as_str(), &input.source, input.at))
        .collect();
    let columns = match inputs.iter().all(|input| input.columns.is_some()) {
        true => StarColumns::Known(
            inputs
                .iter()
                .flat_map(|input| input.columns.clone().unwrap_or_default())
                .collect(),
        ),
        false => find_unknown_columns(view, &inputs),
    };
    Some(StarFacts {
        inputs: linked,
        columns,
    })
}

/// A source that declares no columns says where to declare them.
fn find_unknown_columns(view: &ItemView, inputs: &[StarInput]) -> StarColumns {
    let analysis = view.analysis;
    let undeclared = inputs
        .iter()
        .filter(|input| input.columns.is_none())
        .find_map(|input| match &input.source {
            InputSource::Relation(key) => {
                let node = analysis
                    .project
                    .lineage
                    .resolve_column(&BaseColumn {
                        relation: key.clone(),
                        column: String::new(),
                    })
                    .node;
                let found = analysis.find_project_node(&node)?;
                matches!(
                    found.kind,
                    s2_project::NodeKind::Source | s2_project::NodeKind::Seed
                )
                .then(|| link_declaration(analysis, &node))
                .flatten()
            }
            _ => None,
        });
    match undeclared {
        Some(declare_in) => StarColumns::NotDeclared { declare_in },
        None => StarColumns::NotKnown,
    }
}

/// An input of a select as the card names it: the model or source, or the CTE.
fn describe_input(
    view: &ItemView,
    written: &str,
    source: &InputSource,
    at: TextSpan,
) -> Linked {
    let analysis = view.analysis;
    match source {
        InputSource::Relation(key) => {
            let node = analysis
                .project
                .lineage
                .resolve_column(&BaseColumn {
                    relation: key.clone(),
                    column: String::new(),
                })
                .node;
            match analysis.find_project_node(&node) {
                Some(_) => link_node(analysis, &node),
                None => Linked::plain(format!("{}.{}", key.database, key.table)),
            }
        }
        InputSource::Block(_) => match find_cte_read_in(view.render, at) {
            Some(definition) => {
                let name = view.render.compiled.slice(definition).to_string();
                link_definition_in_file(view, definition, &name)
            }
            None => Linked::plain(written),
        },
        InputSource::Opaque => Linked::plain(written),
    }
}

/// The CTE a FROM item reads: where it is defined.
fn find_cte_read_in(render: &RenderIndex, from_item: TextSpan) -> Option<TextSpan> {
    render.symbols_within(from_item).find_map(|symbol| {
        match symbol.targets.as_slice() {
            [LocatedTarget::Definition(definition)]
                if symbol.kind == SymbolKind::Cte =>
            {
                Some(*definition)
            }
            _ => None,
        }
    })
}

pub fn describe_cte(view: &ItemView, definition: TextSpan) -> Option<CteFacts> {
    let analysis = view.analysis;
    let render = view.render;
    let lineage = analysis.query_lineage(&view.file.node, render.variant)?;
    let body = render.find_cte_body(definition)?;
    let found = find_columns_of_body(analysis, lineage, &render.compiled, body);
    let (block, columns) = match found {
        Some((block, columns)) => (Some(block), columns),
        None => (None, None),
    };
    let reads = block
        .map(|block| describe_reads(view, &lineage.shape, block))
        .unwrap_or_default();
    Some(CteFacts {
        name: render.compiled.slice(definition).to_string(),
        columns,
        reads,
        read_by: find_readers(view, definition),
    })
}

fn describe_reads(view: &ItemView, shape: &QueryShape, block: BlockId) -> Vec<Linked> {
    let mut reads: Vec<Linked> = Vec::new();
    for select in collect_selects(shape, block) {
        for input in &select.inputs {
            let at = locate_span(&view.render.compiled, input.at);
            let linked = describe_input(
                view,
                &input.name,
                &input.source,
                at.unwrap_or(TextSpan::new(0, 0)),
            );
            if !reads.iter().any(|known| known.text == linked.text) {
                reads.push(linked);
            }
        }
    }
    reads
}

/// The select of a block, or the selects of a set operation's branches.
fn collect_selects(
    shape: &QueryShape,
    block: BlockId,
) -> Vec<&s2_lineage::SelectBlock> {
    match shape.block(block) {
        Some(Block::Select(select)) => vec![select.as_ref()],
        Some(Block::SetOperation(operation)) => operation
            .branches
            .iter()
            .flat_map(|branch| collect_selects(shape, *branch))
            .collect(),
        _ => Vec::new(),
    }
}

/// The CTEs and the final select that read the CTE defined at `definition`, in the
/// order they appear.
fn find_readers(view: &ItemView, definition: TextSpan) -> Vec<CteReader> {
    let render = view.render;
    let bodies: Vec<(TextSpan, TextSpan)> = gather_cte_names(render)
        .into_iter()
        .filter_map(|name| Some((name, render.find_cte_body(name)?)))
        .collect();
    let mut readers: Vec<CteReader> = Vec::new();
    for symbol in &render.symbols {
        let reads = symbol.kind == SymbolKind::Cte
            && symbol.targets == [LocatedTarget::Definition(definition)];
        if !reads {
            continue;
        }
        let around = bodies
            .iter()
            .filter(|(_, body)| body.contains(symbol.at))
            .min_by_key(|(_, body)| body.len());
        let reader = match around {
            Some((name, _)) if *name == definition => continue,
            Some((name, _)) => {
                let text = render.compiled.slice(*name).to_string();
                CteReader::Cte(link_definition_in_file(view, *name, &text))
            }
            None => CteReader::FinalSelect,
        };
        if !readers.contains(&reader) {
            readers.push(reader);
        }
    }
    readers
}

/// What the name given with `as` stands for.
pub fn describe_alias(
    view: &ItemView,
    alias: TextSpan,
    written: &str,
) -> Option<AliasFacts> {
    let render = view.render;
    let analysis = view.analysis;
    let before = render.symbols.iter().rfind(|symbol| {
        matches!(symbol.kind, SymbolKind::Relation | SymbolKind::Cte)
            && symbol.at.end <= alias.start
    });
    let between = |symbol: &crate::analysis::LocatedSymbol| {
        render
            .compiled
            .slice(TextSpan::new(symbol.at.end, alias.start))
            .trim()
            .to_ascii_lowercase()
    };
    let stands_for = match before {
        Some(symbol) if matches!(between(symbol).as_str(), "" | "as") => {
            match symbol.targets.as_slice() {
                [LocatedTarget::Node(node)] => {
                    AliasTarget::Table(Box::new(describe_table(analysis, node)?))
                }
                [LocatedTarget::Definition(definition)] => {
                    let cte = describe_cte(view, *definition)?;
                    AliasTarget::Cte {
                        cte: link_definition_in_file(view, *definition, &cte.name),
                        columns: cte.columns,
                    }
                }
                _ => return None,
            }
        }
        _ => AliasTarget::Subquery {
            columns: find_subquery_columns(view, alias),
        },
    };
    Some(AliasFacts {
        name: written.to_string(),
        stands_for,
    })
}

fn find_subquery_columns(view: &ItemView, alias: TextSpan) -> Option<Vec<String>> {
    let lineage = view
        .analysis
        .query_lineage(&view.file.node, view.render.variant)?;
    let shape = &lineage.shape;
    for block in &shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for input in &select.inputs {
            let at = locate_span(&view.render.compiled, input.at)?;
            if let InputSource::Block(id) = &input.source
                && at.contains(alias)
            {
                return crate::stars::columns_of_block(view.analysis, shape, *id, 0);
            }
        }
    }
    None
}
