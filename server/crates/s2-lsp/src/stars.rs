//! The columns a star stands for, from the shape of the traced query: a relation's
//! columns from the catalog when they are all known, a CTE's or subquery's from its
//! select list.

use s2_catalog::{Completeness, SchemaLookup};
use s2_lineage::{Block, BlockId, BlockOutput, InputSource, QueryLineage, QueryShape};
use s2_sourcemap::TextSpan;
use s2_sql::{SqlText, locate_span};

use crate::analysis::Analysis;

/// A star and its columns, in order; stars whose columns are not all known are left
/// out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownStar {
    pub at: TextSpan,
    pub columns: Vec<String>,
}

pub fn gather_known_stars(
    analysis: &Analysis,
    lineage: &QueryLineage,
    compiled: &SqlText,
) -> Vec<KnownStar> {
    let shape = &lineage.shape;
    let mut stars: Vec<KnownStar> = Vec::new();
    let mut unknown: Vec<TextSpan> = Vec::new();
    for block in &shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for output in &select.outputs {
            let BlockOutput::Star { input, at } = output else {
                continue;
            };
            let Some(at) = locate_span(compiled, *at) else {
                continue;
            };
            let columns = select
                .inputs
                .get(*input)
                .and_then(|input| columns_of_source(analysis, shape, &input.source, 0));
            match (columns, stars.iter_mut().find(|star| star.at == at)) {
                (None, _) => unknown.push(at),
                (Some(columns), Some(star)) => star.columns.extend(columns),
                (Some(columns), None) => stars.push(KnownStar { at, columns }),
            }
        }
    }
    stars.retain(|star| !unknown.contains(&star.at) && !star.columns.is_empty());
    stars.sort_by_key(|star| star.at.start);
    stars
}

/// One input a star reads, and the columns it gives when they are known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarInput {
    pub name: String,
    pub source: InputSource,
    /// The input in the FROM, in the compiled SQL.
    pub at: TextSpan,
    pub columns: Option<Vec<String>>,
}

/// Every input of the star at `star`; the star of `t.*` has one, a bare one has each.
pub fn find_star_inputs(
    analysis: &Analysis,
    lineage: &QueryLineage,
    compiled: &SqlText,
    star: TextSpan,
) -> Vec<StarInput> {
    let shape = &lineage.shape;
    let mut inputs = Vec::new();
    for block in &shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for output in &select.outputs {
            let BlockOutput::Star { input, at } = output else {
                continue;
            };
            if locate_span(compiled, *at) != Some(star) {
                continue;
            }
            let Some(found) = select.inputs.get(*input) else {
                continue;
            };
            inputs.push(StarInput {
                name: found.name.clone(),
                source: found.source.clone(),
                at: locate_span(compiled, found.at).unwrap_or(star),
                columns: columns_of_source(analysis, shape, &found.source, 0),
            });
        }
    }
    inputs
}

/// The columns of the select a CTE body holds, when all are known.
pub fn find_columns_of_body(
    analysis: &Analysis,
    lineage: &QueryLineage,
    compiled: &SqlText,
    body: TextSpan,
) -> Option<(BlockId, Option<Vec<String>>)> {
    let shape = &lineage.shape;
    let (id, _) = shape
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            let at = locate_span(compiled, block.first_token(shape))?;
            body.contains(at).then_some((BlockId(index), at))
        })
        .min_by_key(|(id, at)| {
            let is_select = matches!(shape.block(*id), Some(Block::Select(_)));
            (at.start, is_select)
        })?;
    Some((id, columns_of_block(analysis, shape, id, 0)))
}

/// Deep enough for any CTE chain a person writes; deeper is unknown.
const MAX_DEPTH: usize = 64;

fn columns_of_source(
    analysis: &Analysis,
    shape: &QueryShape,
    source: &InputSource,
    depth: usize,
) -> Option<Vec<String>> {
    match source {
        InputSource::Relation(key) => {
            let (_, schema) = analysis.project.catalog.find_relation(key)?;
            (schema.completeness == Completeness::Closed).then(|| {
                schema
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect()
            })
        }
        InputSource::Block(id) => columns_of_block(analysis, shape, *id, depth + 1),
        InputSource::Opaque => None,
    }
}

pub(crate) fn columns_of_block(
    analysis: &Analysis,
    shape: &QueryShape,
    id: BlockId,
    depth: usize,
) -> Option<Vec<String>> {
    if depth > MAX_DEPTH {
        return None;
    }
    match shape.block(id)? {
        Block::Select(select) => {
            let mut columns = Vec::new();
            for output in &select.outputs {
                match output {
                    BlockOutput::Column { name, .. } => columns.push(name.clone()),
                    BlockOutput::Star { input, .. } => {
                        let input = select.inputs.get(*input)?;
                        columns.extend(columns_of_source(
                            analysis,
                            shape,
                            &input.source,
                            depth,
                        )?);
                    }
                }
            }
            Some(columns)
        }
        Block::SetOperation(operation) => {
            columns_of_block(analysis, shape, *operation.branches.first()?, depth + 1)
        }
        Block::Opaque { .. } => None,
    }
}
