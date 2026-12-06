//! Which column a name in a query stands for: followed through `select *` back to
//! where the name was written.

use s2_catalog::SchemaLookup;
use s2_graph::ColumnId;
use s2_lineage::{
    BaseColumn, Block, BlockId, BlockOutput, InputSource, QueryShape, SymbolKind,
};
use s2_sql::TextSpan;

use crate::World;
use crate::names::same_column;
use crate::view::{RenderView, Symbol, Target};

/// Where the name of a column comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A column of a model or source of the project, passed on by `*` only.
    Project(ColumnId),
    /// A select item of this query writes the name.
    Item(TextSpan),
    Unknown,
}

/// What a `*` of the query stands for: the select it is in and the input it reads.
fn find_star(
    shape: &QueryShape,
    star: TextSpan,
    view: &RenderView,
) -> Option<InputSource> {
    for block in &shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for output in &select.outputs {
            let BlockOutput::Star { input, at } = output else {
                continue;
            };
            let located = s2_sql::locate_span(&view.compiled, *at)?;
            if located == star {
                return select.inputs.get(*input).map(|input| input.source.clone());
            }
        }
    }
    None
}

/// Where the column `name` of this input is written.
pub(crate) fn find_input_origin(
    world: &World,
    view: &RenderView,
    source: &InputSource,
    name: &str,
) -> Origin {
    match source {
        InputSource::Relation(key) => {
            let base = BaseColumn {
                relation: key.clone(),
                column: name.to_string(),
            };
            match world.resolve_column(&base) {
                Some(column) => Origin::Project(ColumnId::new(&column.node, name)),
                None => Origin::Unknown,
            }
        }
        InputSource::Block(id) => find_block_origin(world, view, *id, name),
        InputSource::Opaque => Origin::Unknown,
    }
}

/// Where the column `name` that a block returns is written.
pub(crate) fn find_block_origin(
    world: &World,
    view: &RenderView,
    block: BlockId,
    name: &str,
) -> Origin {
    let shape = &view.lineage.shape;
    match shape.block(block) {
        Some(Block::Select(select)) => {
            for output in &select.outputs {
                match output {
                    BlockOutput::Column {
                        name: written, at, ..
                    } if same_column(written, name) => {
                        return match s2_sql::locate_span(&view.compiled, *at) {
                            Some(item) => Origin::Item(item),
                            None => Origin::Unknown,
                        };
                    }
                    BlockOutput::Star { input, .. } => {
                        let Some(input) = select.inputs.get(*input) else {
                            continue;
                        };
                        if input_supplies(world, view, &input.source, name) {
                            return find_input_origin(world, view, &input.source, name);
                        }
                    }
                    BlockOutput::Column { .. } => {}
                }
            }
            Origin::Unknown
        }
        Some(Block::SetOperation(operation)) => match operation.branches.first() {
            Some(first) => find_block_origin(world, view, *first, name),
            None => Origin::Unknown,
        },
        _ => Origin::Unknown,
    }
}

fn input_supplies(
    world: &World,
    view: &RenderView,
    source: &InputSource,
    name: &str,
) -> bool {
    match source {
        InputSource::Relation(key) => world
            .project
            .catalog
            .find_relation(key)
            .is_some_and(|(_, schema)| schema.find_column(name).is_some()),
        InputSource::Block(id) => {
            find_block_origin(world, view, *id, name) != Origin::Unknown
        }
        InputSource::Opaque => false,
    }
}

/// Where the name a symbol spells is written.
pub(crate) fn find_symbol_origin(
    world: &World,
    view: &RenderView,
    symbol: &Symbol,
) -> Origin {
    if !matches!(symbol.kind, SymbolKind::Column | SymbolKind::ColumnAlias) {
        return Origin::Unknown;
    }
    match symbol.targets.as_slice() {
        [Target::Column(base)] => match world.resolve_column(base) {
            Some(column) => Origin::Project(ColumnId::new(&column.node, &base.column)),
            None => Origin::Unknown,
        },
        [Target::Definition(at)] => match view.is_star(*at) {
            true => match find_star(&view.lineage.shape, *at, view) {
                Some(source) => find_input_origin(world, view, &source, &symbol.name),
                None => Origin::Unknown,
            },
            false => Origin::Item(*at),
        },
        _ => Origin::Unknown,
    }
}

/// The project column whose name the symbol spells: what a rename of that column
/// changes in this place.
pub(crate) fn find_spelled_column(
    world: &World,
    view: &RenderView,
    symbol: &Symbol,
) -> Option<ColumnId> {
    match find_symbol_origin(world, view, symbol) {
        Origin::Project(column) => Some(column),
        _ => None,
    }
}
