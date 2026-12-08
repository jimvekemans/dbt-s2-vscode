//! Which column a name in a query stands for: followed through `select *` back to
//! where the name was written.

use s2_catalog::SchemaLookup;
use s2_graph::ColumnId;
use s2_lineage::{BaseColumn, Block, BlockId, BlockOutput, InputSource, SymbolKind};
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

/// Where the column `name` that the `*` at `star` returns is written. A `*` in `stops`
/// is where a name begins that the query passes on: the chase ends there.
pub(crate) fn find_star_origin(
    world: &World,
    view: &RenderView,
    star: TextSpan,
    name: &str,
    stops: &[TextSpan],
) -> Origin {
    if stops.contains(&star) {
        return Origin::Item(star);
    }
    for block in &view.lineage.shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for output in &select.outputs {
            let BlockOutput::Star { input, at } = output else {
                continue;
            };
            if s2_sql::locate_span(&view.compiled, *at) != Some(star) {
                continue;
            }
            let Some(input) = select.inputs.get(*input) else {
                continue;
            };
            if input_supplies(world, view, &input.source, name, stops) {
                return find_input_origin(world, view, &input.source, name, stops);
            }
        }
    }
    Origin::Unknown
}

/// Where the column `name` of this input is written.
pub(crate) fn find_input_origin(
    world: &World,
    view: &RenderView,
    source: &InputSource,
    name: &str,
    stops: &[TextSpan],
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
        InputSource::Block(id) => find_block_origin(world, view, *id, name, stops),
        InputSource::Opaque => Origin::Unknown,
    }
}

/// Where the column `name` that a block returns is written.
pub(crate) fn find_block_origin(
    world: &World,
    view: &RenderView,
    block: BlockId,
    name: &str,
    stops: &[TextSpan],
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
                    BlockOutput::Star { input, at } => {
                        let Some(input) = select.inputs.get(*input) else {
                            continue;
                        };
                        if !input_supplies(world, view, &input.source, name, stops) {
                            continue;
                        }
                        let star = s2_sql::locate_span(&view.compiled, *at);
                        return match star {
                            Some(star) if stops.contains(&star) => Origin::Item(star),
                            _ => find_input_origin(
                                world,
                                view,
                                &input.source,
                                name,
                                stops,
                            ),
                        };
                    }
                    BlockOutput::Column { .. } => {}
                }
            }
            Origin::Unknown
        }
        Some(Block::SetOperation(operation)) => match operation.branches.first() {
            Some(first) => find_block_origin(world, view, *first, name, stops),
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
    stops: &[TextSpan],
) -> bool {
    match source {
        InputSource::Relation(key) => world
            .project
            .catalog
            .find_relation(key)
            .is_some_and(|(_, schema)| schema.find_column(name).is_some()),
        InputSource::Block(id) => {
            find_block_origin(world, view, *id, name, stops) != Origin::Unknown
        }
        InputSource::Opaque => false,
    }
}

/// Where the name a symbol spells is written. A `*` in `stops` is where a name begins
/// that the query passes on: the chase ends there.
pub(crate) fn find_symbol_origin(
    world: &World,
    view: &RenderView,
    symbol: &Symbol,
    stops: &[TextSpan],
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
            true => find_star_origin(world, view, *at, &symbol.name, stops),
            false => Origin::Item(*at),
        },
        _ => Origin::Unknown,
    }
}
