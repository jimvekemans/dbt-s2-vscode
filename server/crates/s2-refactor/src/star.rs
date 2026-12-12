//! Write a `*` out as the columns it stands for, and put the table name before column
//! names: edits of the text that keep what the model returns.

use std::path::Path;

use s2_catalog::{ColumnOrder, Completeness, SchemaLookup};
use s2_lineage::{Block, BlockId, BlockOutput, InputSource};
use s2_sql::TextSpan;

use crate::World;
use crate::changes::{ChangeSet, Edit, Proof};
use crate::column::{Ambiguity, display_node, find_error_line};
use crate::names::{COLUMN_USES, is_plain_name, is_reserved_as, same_column};
use crate::refusal::{FileLine, Refusal};
use crate::syntax::{Item, ItemShape};
use crate::verify::{prepare_check, verify_model};
use crate::view::{ModelView, Place, RenderView};

/// Why a `*` is not written out where a macro writes it.
pub(crate) const STAR_BY_MACRO: &str =
    "This `*` is written by a macro: its columns are not written out here.";

/// A column a `*` stands for, and the table that has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StarColumn {
    table: String,
    pub name: String,
}

/// The column of a `*` that is written out under a new name.
pub(crate) struct StarRename<'a> {
    pub column: &'a str,
    pub new: &'a str,
}

/// The `*` at `offset`, written out; or why it cannot be.
pub fn plan_expand_star(
    world: &World,
    file: &Path,
    offset: usize,
) -> Result<ChangeSet, Refusal> {
    let view = world.find_view_of_file(file).ok_or(Refusal::NoName)?;
    if let Some(line) = find_error_line(&view, Ambiguity::Error) {
        return Err(Refusal::ChangeFileError {
            file: view.path.clone(),
            line,
        });
    }
    let (render, item) = find_star_item(&view, offset)
        .ok_or_else(|| nothing("There is no `*` here to expand."))?;
    let Place::Written(star) = view.find_place(render, item.span) else {
        return Err(nothing(STAR_BY_MACRO));
    };
    let columns = find_star_columns(world, render, item.span)?;
    let at = StarAt {
        view: &view,
        render,
        item,
        star,
    };
    let (span, written) = at.write_columns(&columns, None);
    let title = format!("Expand `*` to {} columns", columns.len());
    let mut changes = ChangeSet::new(title, Proof::SameResult);
    changes.edits = vec![Edit::replace(
        view.path.clone(),
        &view.template,
        span,
        &written,
        None,
    )];
    prove(world, &view, &changes)?;
    Ok(changes)
}

/// How many columns the `*` at `offset` stands for, or why they are not all known.
pub fn count_star_columns(
    world: &World,
    file: &Path,
    offset: usize,
) -> Result<usize, Refusal> {
    let view = world.find_view_of_file(file).ok_or(Refusal::NoName)?;
    let (render, item) = find_star_item(&view, offset)
        .ok_or_else(|| nothing("There is no `*` here to expand."))?;
    Ok(find_star_columns(world, render, item.span)?.len())
}

pub(crate) fn nothing(text: &str) -> Refusal {
    Refusal::NothingToDo {
        what: text.to_string(),
    }
}

pub(crate) fn prove(
    world: &World,
    view: &ModelView,
    changes: &ChangeSet,
) -> Result<(), Refusal> {
    let check = prepare_check(world, changes);
    match verify_model(&check, view.node, None).first() {
        Some(first) => Err(Refusal::NotTheSameAfterChange {
            model: view.node.name.clone(),
            at: FileLine {
                file: first.file.clone(),
                line: first.at.line,
                column: first.at.column,
            },
        }),
        None => Ok(()),
    }
}

/// The wildcard item that the offset is on, in the first render that has one.
fn find_star_item<'v, 'w>(
    view: &'v ModelView<'w>,
    offset: usize,
) -> Option<(&'v RenderView<'w>, &'v Item)> {
    for render in &view.renders {
        for copy in render.gather_compiled_copies(TextSpan::new(offset, offset)) {
            let item = render.syntax.items.iter().find(|item| {
                item.shape == ItemShape::Wildcard
                    && item.span.start <= copy.start
                    && copy.start <= item.span.end
            });
            if let Some(item) = item {
                return Some((render, item));
            }
        }
    }
    None
}

/// The columns, in order, of every input the star at `star` reads.
pub(crate) fn find_star_columns(
    world: &World,
    render: &RenderView,
    star: TextSpan,
) -> Result<Vec<StarColumn>, Refusal> {
    let shape = &render.lineage.shape;
    let mut columns = Vec::new();
    for block in &shape.blocks {
        let Block::Select(select) = block else {
            continue;
        };
        for output in &select.outputs {
            let BlockOutput::Star { input, at } = output else {
                continue;
            };
            if s2_sql::locate_span(&render.compiled, *at) != Some(star) {
                continue;
            }
            let Some(read) = select.inputs.get(*input) else {
                continue;
            };
            for name in read_input_columns(world, render, &read.source, 0)? {
                columns.push(StarColumn {
                    table: read.name.clone(),
                    name,
                });
            }
        }
    }
    Ok(columns)
}

/// A CTE that reads a CTE that reads … is followed this deep; a longer chain is not.
const MOST_BLOCK_DEPTH: usize = 200;

fn read_input_columns(
    world: &World,
    render: &RenderView,
    source: &InputSource,
    depth: usize,
) -> Result<Vec<String>, Refusal> {
    match source {
        InputSource::Relation(key) => {
            let found = world.project.catalog.find_relation(key);
            let node = world.project.snapshot.enabled_nodes().find(|node| {
                node.relation.database.eq_ignore_ascii_case(&key.database)
                    && node.relation.table.eq_ignore_ascii_case(&key.table)
            });
            let shown = node
                .map(display_node)
                .unwrap_or(format!("{}.{}", key.database, key.table));
            match found {
                Some((_, schema))
                    if schema.completeness == Completeness::Closed
                        && !schema.columns.is_empty()
                        && schema.order == ColumnOrder::Untrusted =>
                {
                    Err(Refusal::StarOrderUnknown { relation: shown })
                }
                Some((_, schema))
                    if schema.completeness == Completeness::Closed
                        && !schema.columns.is_empty() =>
                {
                    Ok(schema
                        .columns
                        .iter()
                        .map(|column| column.name.clone())
                        .collect())
                }
                _ => Err(Refusal::StarGuess { relation: shown }),
            }
        }
        InputSource::Block(_) if depth >= MOST_BLOCK_DEPTH => Err(Refusal::StarGuess {
            relation: "this input".to_string(),
        }),
        InputSource::Block(id) => read_block_columns(world, render, *id, depth + 1),
        InputSource::Opaque => Err(Refusal::StarGuess {
            relation: "this input".to_string(),
        }),
    }
}

fn read_block_columns(
    world: &World,
    render: &RenderView,
    block: BlockId,
    depth: usize,
) -> Result<Vec<String>, Refusal> {
    match render.lineage.shape.block(block) {
        Some(Block::Select(select)) => {
            let mut names = Vec::new();
            for output in &select.outputs {
                match output {
                    BlockOutput::Column { name, .. } => names.push(name.clone()),
                    BlockOutput::Star { input, .. } => {
                        let read = select.inputs.get(*input).ok_or(Refusal::NoName)?;
                        names.extend(read_input_columns(
                            world,
                            render,
                            &read.source,
                            depth,
                        )?);
                    }
                }
            }
            Ok(names)
        }
        Some(Block::SetOperation(operation)) => match operation.branches.first() {
            Some(first) => read_block_columns(world, render, *first, depth + 1),
            None => Err(Refusal::NoName),
        },
        _ => Err(Refusal::StarGuess {
            relation: "this input".to_string(),
        }),
    }
}

/// A name written the way it can stand in a select: quoted when it is no plain name or
/// a reserved word.
fn write_name(name: &str) -> String {
    match is_plain_name(name) && !is_reserved_as(name, &COLUMN_USES) {
        true => name.to_string(),
        false => format!("`{}`", name.replace('`', "``")),
    }
}

/// A `*` of a query and the template it stands in.
pub(crate) struct StarAt<'a, 'w> {
    pub view: &'a ModelView<'w>,
    pub render: &'a RenderView<'w>,
    pub item: &'a Item,
    /// Where the `*` is written in the template.
    pub star: TextSpan,
}

impl StarAt<'_, '_> {
    /// Where the `*` stands in the template and what is written in its place: the
    /// columns, one of them under a new name when `renaming` says so.
    pub fn write_columns(
        &self,
        columns: &[StarColumn],
        renaming: Option<StarRename>,
    ) -> (TextSpan, String) {
        let StarAt {
            view,
            render,
            item,
            star,
        } = *self;
        let item_text = render.compiled.slice(item.span).to_string();
        let qualified = item_text
            .trim_end()
            .strip_suffix('*')
            .filter(|rest| !rest.is_empty())
            .map(str::to_string);
        let several_tables = columns
            .windows(2)
            .any(|pair| pair[0].table != pair[1].table);
        let written: Vec<String> = columns
            .iter()
            .map(|column| {
                let text = match (&qualified, several_tables) {
                    (Some(prefix), _) => {
                        format!("{prefix}{}", write_name(&column.name))
                    }
                    (None, true) => format!(
                        "{}.{}",
                        write_name(&column.table),
                        write_name(&column.name)
                    ),
                    (None, false) => write_name(&column.name),
                };
                match &renaming {
                    Some(rename) if same_column(&column.name, rename.column) => {
                        format!("{text} as {}", write_name(rename.new))
                    }
                    _ => text,
                }
            })
            .collect();
        let select_span = find_select_keyword(view, render, item.span);
        let alone = render
            .syntax
            .items
            .iter()
            .filter(|other| {
                select_of_item(render, other.span) == select_of_item(render, item.span)
            })
            .count()
            == 1;
        let text = view.template.as_str();
        match (alone, select_span) {
            (true, Some(keyword)) => {
                let indent = line_indent(text, keyword.start);
                let inner = format!("{indent}    ");
                let after = star.end + text[star.end..].len()
                    - text[star.end..].trim_start().len();
                let more = after < text.len() && !text[after..].starts_with([')', ';']);
                let list = written.join(&format!(",\n{inner}"));
                let tail = match more {
                    true => format!("\n{indent}"),
                    false => String::new(),
                };
                let end = match more {
                    true => after,
                    false => star.end,
                };
                let kept = text
                    .get(keyword.end..star.start)
                    .map_or(0, |between| between.trim_end().len());
                (
                    TextSpan::new(keyword.end + kept, end),
                    format!("\n{inner}{list}{tail}"),
                )
            }
            _ => (star, written.join(", ")),
        }
    }
}

fn select_of_item(render: &RenderView, span: TextSpan) -> Option<TextSpan> {
    render
        .syntax
        .selects
        .iter()
        .filter(|select| select.span.contains(span))
        .min_by_key(|select| select.span.len())
        .map(|select| select.span)
}

/// The `select` keyword of the select that holds the item, in the template.
fn find_select_keyword(
    view: &ModelView,
    render: &RenderView,
    item: TextSpan,
) -> Option<TextSpan> {
    let select = select_of_item(render, item)?;
    let word = TextSpan::new(select.start, select.start + "select".len());
    match view.find_place(render, word) {
        Place::Written(at) => Some(at),
        _ => None,
    }
}

fn line_indent(text: &str, offset: usize) -> String {
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    text[start..]
        .chars()
        .take_while(|character| *character == ' ' || *character == '\t')
        .collect()
}
