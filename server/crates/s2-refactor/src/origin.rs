//! Which column a name in a query stands for: followed through `select *` back to
//! where the name was written.

use std::collections::HashMap;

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
    let mut walk = Walk::new(world, view, name, stops);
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
            if let Some(origin) = walk.find_supplied(&input.source) {
                return origin;
            }
        }
    }
    Origin::Unknown
}

/// One chase of a name through the blocks of a query. A block gives the same answer
/// each time it is asked, so it is asked once: a chain of `select *` that reads the one
/// before is as long as the chain, not as long as the walks that can be made through it.
struct Walk<'a> {
    world: &'a World<'a>,
    view: &'a RenderView<'a>,
    name: &'a str,
    stops: &'a [TextSpan],
    /// What each block that was walked returns for the name.
    walked: HashMap<BlockId, Origin>,
    /// How many blocks are being walked, one inside the other.
    depth: usize,
}

/// A block that reads a block that reads … is followed this deep; a longer chain is
/// not, and its name is not known.
const MOST_BLOCK_DEPTH: usize = 200;

impl<'a> Walk<'a> {
    fn new(
        world: &'a World<'a>,
        view: &'a RenderView<'a>,
        name: &'a str,
        stops: &'a [TextSpan],
    ) -> Walk<'a> {
        Walk {
            world,
            view,
            name,
            stops,
            walked: HashMap::new(),
            depth: 0,
        }
    }

    fn find_input(&mut self, source: &InputSource) -> Origin {
        match source {
            InputSource::Relation(key) => {
                let base = BaseColumn {
                    relation: key.clone(),
                    column: self.name.to_string(),
                };
                match self.world.resolve_column(&base) {
                    Some(column) => {
                        Origin::Project(ColumnId::new(&column.node, self.name))
                    }
                    None => Origin::Unknown,
                }
            }
            InputSource::Block(id) => self.find_block(*id),
            InputSource::Opaque => Origin::Unknown,
        }
    }

    /// Where the name is written when the input supplies it: `None` when it does not.
    fn find_supplied(&mut self, source: &InputSource) -> Option<Origin> {
        match source {
            InputSource::Relation(key) => self
                .world
                .project
                .catalog
                .find_relation(key)
                .is_some_and(|(_, schema)| schema.find_column(self.name).is_some())
                .then(|| self.find_input(source)),
            InputSource::Block(id) => {
                Some(self.find_block(*id)).filter(|origin| *origin != Origin::Unknown)
            }
            InputSource::Opaque => None,
        }
    }

    fn find_block(&mut self, block: BlockId) -> Origin {
        if let Some(walked) = self.walked.get(&block) {
            return walked.clone();
        }
        if self.depth >= MOST_BLOCK_DEPTH {
            return Origin::Unknown;
        }
        self.depth += 1;
        let origin = self.walk_block(block);
        self.depth -= 1;
        self.walked.insert(block, origin.clone());
        origin
    }

    fn walk_block(&mut self, block: BlockId) -> Origin {
        let view = self.view;
        match view.lineage.shape.block(block) {
            Some(Block::Select(select)) => {
                for output in &select.outputs {
                    match output {
                        BlockOutput::Column {
                            name: written, at, ..
                        } if same_column(written, self.name) => {
                            return match s2_sql::locate_span(&view.compiled, *at) {
                                Some(item) => Origin::Item(item),
                                None => Origin::Unknown,
                            };
                        }
                        BlockOutput::Star { input, at } => {
                            let Some(input) = select.inputs.get(*input) else {
                                continue;
                            };
                            let Some(origin) = self.find_supplied(&input.source) else {
                                continue;
                            };
                            let star = s2_sql::locate_span(&view.compiled, *at);
                            return match star {
                                Some(star) if self.stops.contains(&star) => {
                                    Origin::Item(star)
                                }
                                _ => origin,
                            };
                        }
                        BlockOutput::Column { .. } => {}
                    }
                }
                Origin::Unknown
            }
            Some(Block::SetOperation(operation)) => match operation.branches.first() {
                Some(first) => self.find_block(*first),
                None => Origin::Unknown,
            },
            _ => Origin::Unknown,
        }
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
