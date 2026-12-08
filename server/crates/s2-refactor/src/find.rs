//! What is under the cursor: the thing to rename, or the sentence that says why not.

use std::path::Path;

use s2_draft::{CallArgument, TagKind, scan_jinja};
use s2_graph::ColumnId;
use s2_project::{NodeKind, ProjectNode};
use s2_sql::TextSpan;

use crate::World;
use crate::column::{Ambiguity, display_node, find_error_line, find_star_outputs};
use crate::macros::find_macro_definitions;
use crate::origin::{Origin, find_symbol_origin};
use crate::refusal::Refusal;
use crate::syntax::{Definition, DefinitionKind, Item, ItemShape, Reader};
use crate::thing::{Found, Thing, find_passed_from, refuse_seed};
use crate::view::{ModelView, Place, RenderView, Symbol, has_template};
use crate::yaml::YamlText;

/// The thing whose name stands at `offset` of `file`, or why there is none.
pub fn find_thing(world: &World, file: &Path, offset: usize) -> Result<Found, Refusal> {
    let text = world.files.read_file(file).ok_or(Refusal::NoName)?;
    let extension = file.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    match extension {
        "yml" | "yaml" => find_in_yaml(world, file, &text, offset),
        "sql" => find_in_sql(world, file, &text, offset),
        _ => Err(Refusal::NoName),
    }
}

fn find_in_sql(
    world: &World,
    file: &Path,
    text: &str,
    offset: usize,
) -> Result<Found, Refusal> {
    let scan = scan_jinja(text);
    let tag = scan
        .tags
        .iter()
        .filter(|tag| tag.kind != TagKind::Comment)
        .filter(|tag| tag.span.start <= offset && offset <= tag.span.end)
        .min_by_key(|tag| tag.span.len());
    if let Some(tag) = tag {
        return find_in_tag(world, file, offset, tag);
    }
    if let Some(found) = crate::routines::find_routine_name(world, file, text, offset) {
        return found;
    }
    if let Some(found) = find_macro_definition_at(world, file, offset) {
        return found;
    }
    match world.find_view_of_file(file) {
        Some(view) => find_sql_name(world, &view, offset),
        None => Err(Refusal::NoName),
    }
}

fn find_macro_definition_at(
    world: &World,
    file: &Path,
    offset: usize,
) -> Option<Result<Found, Refusal>> {
    let definition = find_macro_definitions(world).into_iter().find(|found| {
        found.file == file && found.at.start <= offset && offset <= found.at.end
    })?;
    Some(Ok(Found {
        thing: Thing::Macro(definition.name.clone()),
        name: definition.name,
        file: file.to_path_buf(),
        at: definition.at,
    }))
}

fn find_in_tag(
    world: &World,
    file: &Path,
    offset: usize,
    tag: &s2_draft::JinjaTag,
) -> Result<Found, Refusal> {
    if let Some(found) = find_macro_definition_at(world, file, offset) {
        return found;
    }
    for called in &tag.calls {
        let on_name = called.at.start <= offset && offset <= called.at.end;
        if on_name {
            return find_macro_call(world, file, &called.name, called.at);
        }
        let reads_model = called.name == "ref";
        for (index, argument) in called.arguments.iter().enumerate() {
            let CallArgument::Text { value, at } = argument else {
                continue;
            };
            let on_argument = at.start <= offset && offset <= at.end;
            let last = index + 1 == called.arguments.len();
            if on_argument && reads_model && last {
                return find_model_argument(world, file, value, *at);
            }
        }
    }
    Err(Refusal::NoName)
}

/// A macro called by its name: defined by the project, or not.
fn find_macro_call(
    world: &World,
    file: &Path,
    name: &str,
    at: TextSpan,
) -> Result<Found, Refusal> {
    if let Some((package, rest)) = name.split_once('.') {
        return match package {
            "dbt" | "adapter" | "builtins" | "modules" | "exceptions" | "context" => {
                Err(Refusal::ComesWithDbt {
                    name: name.to_string(),
                })
            }
            _ => Err(Refusal::Package {
                name: rest.to_string(),
                package: package.to_string(),
            }),
        };
    }
    let defined = find_macro_definitions(world)
        .iter()
        .any(|definition| definition.name == name);
    match defined {
        true => Ok(Found {
            thing: Thing::Macro(name.to_string()),
            name: name.to_string(),
            file: file.to_path_buf(),
            at,
        }),
        false => Err(Refusal::ComesWithDbt {
            name: name.to_string(),
        }),
    }
}

fn find_model_argument(
    world: &World,
    file: &Path,
    name: &str,
    at: TextSpan,
) -> Result<Found, Refusal> {
    let node = find_model_named(world, name).ok_or(Refusal::NoName)?;
    check_in_project(world, node)?;
    Ok(Found {
        thing: Thing::Model(node.id.clone()),
        name: name.to_string(),
        file: file.to_path_buf(),
        at,
    })
}

pub(crate) fn find_model_named<'w>(
    world: &World<'w>,
    name: &str,
) -> Option<&'w ProjectNode> {
    world
        .project
        .snapshot
        .enabled_nodes()
        .find(|node| has_template(node) && node.name == name)
}

/// What a package defines is not renamed.
fn check_in_project(world: &World, node: &ProjectNode) -> Result<(), Refusal> {
    let package = node.id.0.split('.').nth(1).unwrap_or("");
    match package == world.project.snapshot.project_name || package.is_empty() {
        true => Ok(()),
        false => Err(Refusal::Package {
            name: node.name.clone(),
            package: package.to_string(),
        }),
    }
}

/// The names of a model's SQL: where its text is the SQL of a render.
fn find_sql_name(
    world: &World,
    view: &ModelView,
    offset: usize,
) -> Result<Found, Refusal> {
    if let Some(line) = find_error_line(view, Ambiguity::Error) {
        return Err(Refusal::FileError {
            file: view.path.clone(),
            line,
        });
    }
    for render in &view.renders {
        for copy in render.gather_compiled_copies(TextSpan::new(offset, offset)) {
            if !copy.is_empty() {
                continue;
            }
            if let Some(found) = find_name_at(world, view, render, copy.start)? {
                return Ok(found);
            }
        }
    }
    Err(Refusal::NoName)
}

fn find_name_at(
    world: &World,
    view: &ModelView,
    render: &RenderView,
    at: usize,
) -> Result<Option<Found>, Refusal> {
    if let Some(symbol) = render.find_symbol_at(at) {
        return find_symbol_thing(world, view, render, symbol).map(Some);
    }
    if let Some(definition) = render
        .syntax
        .definitions
        .iter()
        .find(|definition| definition.at.start <= at && at <= definition.at.end)
    {
        return find_definition_thing(view, render, definition).map(Some);
    }
    let alias_item = render.syntax.items.iter().find(|item| match &item.shape {
        ItemShape::Aliased { alias, .. } => alias.start <= at && at <= alias.end,
        _ => false,
    });
    if let Some(item) = alias_item {
        return find_alias_thing(world, view, render, item).map(Some);
    }
    let function = render
        .syntax
        .functions
        .iter()
        .find(|(span, _)| span.start <= at && at <= span.end);
    if let Some((_, name)) = function
        && s2_functions::find_function(name).is_some()
    {
        return Err(Refusal::Function { name: name.clone() });
    }
    Ok(None)
}

/// The place in the template of a name of the compiled SQL, when it is written there.
fn locate_name(
    view: &ModelView,
    render: &RenderView,
    compiled: TextSpan,
) -> Option<TextSpan> {
    match view.find_place(render, compiled) {
        Place::Written(span) => Some(span),
        _ => None,
    }
}

fn find_symbol_thing(
    world: &World,
    view: &ModelView,
    render: &RenderView,
    symbol: &Symbol,
) -> Result<Found, Refusal> {
    use crate::view::Target;
    use s2_lineage::SymbolKind;
    let at = locate_name(view, render, symbol.at).ok_or(Refusal::NoName)?;
    let written = |thing: Thing| Found {
        thing,
        name: render.compiled.slice(symbol.at).to_string(),
        file: view.path.clone(),
        at,
    };
    match symbol.kind {
        SymbolKind::Cte | SymbolKind::TableAlias => {
            let Some(Target::Definition(defined)) = symbol.targets.first() else {
                return Err(Refusal::NoName);
            };
            let definition = render
                .syntax
                .find_definition_at(*defined)
                .ok_or(Refusal::NoName)?;
            let thing = find_definition_thing(view, render, definition)?;
            Ok(Found {
                name: thing.name,
                thing: thing.thing,
                file: view.path.clone(),
                at,
            })
        }
        SymbolKind::Column | SymbolKind::ColumnAlias => {
            find_column_thing(world, view, render, symbol).map(written)
        }
        SymbolKind::Relation => Err(Refusal::NoName),
    }
}

fn find_definition_thing(
    view: &ModelView,
    render: &RenderView,
    definition: &Definition,
) -> Result<Found, Refusal> {
    let defined = match view.find_place(render, definition.at) {
        Place::Written(span) => span,
        Place::Jinja(call) => {
            return match definition.kind {
                DefinitionKind::Cte => Err(Refusal::CteWrittenByMacro {
                    cte: definition.name.clone(),
                    call: view.template.slice(call).trim().to_string(),
                    line: view.template.line_column(call.start).line,
                }),
                DefinitionKind::TableAlias => Err(Refusal::NoName),
            };
        }
        Place::Nowhere => return Err(Refusal::NoName),
    };
    let thing = match definition.kind {
        DefinitionKind::Cte => Thing::Cte {
            file: view.path.clone(),
            name: definition.name.clone(),
            defined,
        },
        DefinitionKind::TableAlias => Thing::Alias {
            file: view.path.clone(),
            name: definition.name.clone(),
            defined,
        },
    };
    Ok(Found {
        thing,
        name: definition.name.clone(),
        file: view.path.clone(),
        at: defined,
    })
}

/// The `as` name of an item: the model's column, or a column of the file.
fn find_alias_thing(
    world: &World,
    view: &ModelView,
    render: &RenderView,
    item: &Item,
) -> Result<Found, Refusal> {
    let ItemShape::Aliased { alias, .. } = &item.shape else {
        return Err(Refusal::NoName);
    };
    let at = locate_name(view, render, *alias).ok_or(Refusal::NoName)?;
    let name = render.compiled.slice(*alias).to_string();
    let thing = find_item_thing(world, view, render, item, &name, at)?;
    Ok(Found {
        thing,
        name,
        file: view.path.clone(),
        at,
    })
}

/// The column an item names: the model's, when the item is in the last select.
fn find_item_thing(
    world: &World,
    view: &ModelView,
    render: &RenderView,
    item: &Item,
    name: &str,
    at: TextSpan,
) -> Result<Thing, Refusal> {
    match item.reader {
        Reader::Model => Ok(Thing::Column(ColumnId::new(&view.node.id, name))),
        Reader::Named(_) | Reader::Compared | Reader::Nobody => {
            let through = find_star_outputs(world, render)
                .into_iter()
                .find(|(_, origin)| *origin == Origin::Item(item.span));
            match through {
                Some((model_column, _)) => {
                    Ok(Thing::Column(ColumnId::new(&view.node.id, &model_column)))
                }
                None => Ok(Thing::FileColumn {
                    file: view.path.clone(),
                    name: name.to_string(),
                    defined: at,
                }),
            }
        }
        Reader::Position => Err(Refusal::NoName),
    }
}

fn find_column_thing(
    world: &World,
    view: &ModelView,
    render: &RenderView,
    symbol: &Symbol,
) -> Result<Thing, Refusal> {
    let mut current = symbol.clone();
    for _ in 0..32 {
        let item = render.syntax.find_item_at(current.at);
        let names_bare = item.is_some_and(|item| {
            item.reader == Reader::Model
                && matches!(&item.shape, ItemShape::Bare { name } if *name == current.at)
        });
        if names_bare && current.at == symbol.at {
            return Ok(Thing::Column(ColumnId::new(&view.node.id, &symbol.name)));
        }
        match find_symbol_origin(world, render, &current) {
            Origin::Project(column) => return find_project_column(world, column),
            Origin::Item(span) => {
                let item = render
                    .syntax
                    .items
                    .iter()
                    .find(|item| item.span == span)
                    .ok_or(Refusal::NoName)?;
                match &item.shape {
                    ItemShape::Bare { name } => {
                        let next = render.symbols.iter().find(|next| next.at == *name);
                        match next {
                            Some(next) => current = next.clone(),
                            None => return Err(Refusal::NoName),
                        }
                    }
                    ItemShape::Aliased { alias, .. } => {
                        let at =
                            locate_name(view, render, *alias).ok_or(Refusal::NoName)?;
                        let name = render.compiled.slice(*alias).to_string();
                        return find_item_thing(world, view, render, item, &name, at);
                    }
                    _ => return Err(Refusal::NoName),
                }
            }
            Origin::Unknown => return Err(Refusal::NoName),
        }
    }
    Err(Refusal::NoName)
}

/// The column, followed through the `*` of the models that pass it on.
fn find_project_column(world: &World, column: ColumnId) -> Result<Thing, Refusal> {
    let mut column = column;
    for _ in 0..64 {
        match find_passed_from(world, &column) {
            Some(origin) => column = origin,
            None => break,
        }
    }
    let node = world
        .project
        .snapshot
        .nodes
        .get(&column.node)
        .ok_or(Refusal::NoName)?;
    check_in_project(world, node)?;
    match node.kind {
        NodeKind::Seed => Err(refuse_seed(world, &column)),
        _ => Ok(Thing::Column(column)),
    }
}

fn find_in_yaml(
    world: &World,
    file: &Path,
    text: &str,
    offset: usize,
) -> Result<Found, Refusal> {
    let yaml = YamlText::new(text);
    let line = yaml.find_line_of(offset).ok_or(Refusal::NoName)?;
    for test in yaml.find_relationships() {
        let on = test.to_name.start <= offset && offset <= test.to_name.end;
        if let (true, crate::yaml::TestTarget::Model(name)) = (on, &test.to) {
            return find_model_argument(world, file, name, test.to_name);
        }
    }
    if let Some((section, name, entry)) = yaml.find_entry_at(line) {
        return find_in_model_entry(world, file, &yaml, &section, &name, entry, offset);
    }
    if let Some((source, table, entry)) = yaml.find_table_entry_at(line) {
        let columns = yaml.find_columns(entry);
        let hit = columns.iter().find(|column| {
            column.name_span.start <= offset && offset <= column.name_span.end
        });
        let Some(hit) = hit else {
            return Err(Refusal::NoName);
        };
        let node = find_source_node(world, &source, &table).ok_or(Refusal::NoName)?;
        let column = ColumnId::new(&node.id, &hit.name);
        return Ok(Found {
            thing: Thing::Column(column),
            name: hit.name.clone(),
            file: file.to_path_buf(),
            at: hit.name_span,
        });
    }
    Err(Refusal::NoName)
}

fn find_source_node<'w>(
    world: &World<'w>,
    source: &str,
    table: &str,
) -> Option<&'w ProjectNode> {
    world.project.snapshot.enabled_nodes().find(|node| {
        node.kind == NodeKind::Source
            && node.name == table
            && display_node(node) == format!("{source}.{table}")
    })
}

fn find_in_model_entry(
    world: &World,
    file: &Path,
    yaml: &YamlText,
    section: &str,
    name: &str,
    entry: std::ops::Range<usize>,
    offset: usize,
) -> Result<Found, Refusal> {
    let node = world
        .project
        .snapshot
        .enabled_nodes()
        .find(|node| node.name == name && node_in_section(node, section))
        .ok_or(Refusal::NoName)?;
    if let Some((written, at)) = yaml.find_entry_name(&entry)
        && at.start <= offset
        && offset <= at.end
    {
        check_in_project(world, node)?;
        return Ok(Found {
            thing: Thing::Model(node.id.clone()),
            name: written,
            file: file.to_path_buf(),
            at,
        });
    }
    let columns = yaml.find_columns(entry);
    let hit = columns
        .iter()
        .find(|column| {
            column.name_span.start <= offset && offset <= column.name_span.end
        })
        .ok_or(Refusal::NoName)?;
    let column = ColumnId::new(&node.id, &hit.name);
    let thing = match node.kind {
        NodeKind::Seed => return Err(refuse_seed(world, &column)),
        _ => find_project_column(world, column)?,
    };
    Ok(Found {
        thing,
        name: hit.name.clone(),
        file: file.to_path_buf(),
        at: hit.name_span,
    })
}

fn node_in_section(node: &ProjectNode, section: &str) -> bool {
    match section {
        "models" => node.kind == NodeKind::Model,
        "snapshots" => node.kind == NodeKind::Snapshot,
        "seeds" => node.kind == NodeKind::Seed,
        _ => false,
    }
}
