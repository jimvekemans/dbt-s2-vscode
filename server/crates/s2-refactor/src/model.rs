//! Rename a model or a macro: found by name in the files of the project, since a
//! model that does not exist yet cannot be rendered.

use std::collections::BTreeSet;
use std::path::Path;

use s2_draft::{CallArgument, scan_jinja};
use s2_project::{NodeId, NodeKind};
use s2_sql::{SqlText, TextSpan};

use crate::World;
use crate::changes::{ChangeSet, Edit, FileRename, HandPlace, LookPlace, Proof};
use crate::column::check_new_name_plain;
use crate::macros::find_macro_definitions;
use crate::names::find_words;
use crate::refusal::Refusal;
use crate::view::{find_node_file, find_package, has_template};
use crate::yaml::{TestTarget, YamlText};

/// The calls that are not a macro of the project that reads the model: they hold
/// names, and their arguments are read by the engine.
const BUILT_IN_CALLS: &[&str] = &["ref", "source", "config", "var", "env_var", "doc"];

pub(crate) fn plan_model_rename(
    world: &World,
    model: &NodeId,
    new: &str,
    new_file: Option<&Path>,
) -> Result<ChangeSet, Refusal> {
    let node = world
        .project
        .snapshot
        .nodes
        .get(model)
        .ok_or(Refusal::NoName)?;
    let old = node.name.clone();
    check_new_name_plain(new)?;
    if old == new {
        return Err(Refusal::SameName { name: old });
    }
    let taken = world.project.snapshot.nodes.values().find(|other| {
        other.name == new && (has_template(other) || other.kind == NodeKind::Seed)
    });
    match taken.map(|other| other.kind) {
        Some(NodeKind::Seed) => {
            return Err(Refusal::SeedExists {
                new: new.to_string(),
            });
        }
        Some(_) => {
            return Err(Refusal::ModelExists {
                new: new.to_string(),
            });
        }
        None => {}
    }
    let mut changes = ChangeSet::new(
        format!("Rename the model {old} to {new}"),
        Proof::FoundByName {
            what: format!("every model that reads {old} is changed or listed below."),
        },
    );
    let project_name = world.project.snapshot.project_name.clone();
    for file in world.files.list_files() {
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        match file.extension().and_then(|ext| ext.to_str()) {
            Some("sql") => {
                scan_refs(&file, &text, &old, new, &project_name, &mut changes);
            }
            Some("yml" | "yaml") => {
                scan_yaml_names(world, &file, &text, node, new, &mut changes)
            }
            _ => {}
        }
    }
    if let Some(file) = &node.file_path {
        let target = new_file.map(Path::to_path_buf).unwrap_or_else(|| {
            let extension = file
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("sql");
            file.with_file_name(format!("{new}.{extension}"))
        });
        changes.renamed_files.push(FileRename {
            from: file.clone(),
            to: target,
        });
    }
    if let Some(yaml) = &node.yaml_path
        && yaml
            .file_stem()
            .is_some_and(|stem| stem.to_string_lossy() == old)
    {
        let extension = yaml
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("yml");
        changes.renamed_files.push(FileRename {
            from: yaml.clone(),
            to: yaml.with_file_name(format!("{new}.{extension}")),
        });
    }
    if let Some(taken) = changes
        .renamed_files
        .iter()
        .find(|rename| world.files.has_file(&rename.to))
    {
        return Err(Refusal::FileExists {
            file: taken.to.clone(),
        });
    }
    list_readers_without_ref(world, node.id.clone(), &old, &mut changes);
    sort_places(&mut changes);
    Ok(changes)
}

/// `ref('old')` and `ref('package', 'old')`, and the calls that take the name as an
/// argument.
fn scan_refs(
    file: &Path,
    text: &str,
    old: &str,
    new: &str,
    project_name: &str,
    changes: &mut ChangeSet,
) {
    let sql = SqlText::new(text);
    for tag in scan_jinja(text).tags {
        for called in &tag.calls {
            let texts: Vec<(&String, TextSpan)> = called
                .arguments
                .iter()
                .filter_map(|argument| match argument {
                    CallArgument::Text { value, at } => Some((value, *at)),
                    _ => None,
                })
                .collect();
            let spells = texts.iter().any(|(value, _)| value.as_str() == old);
            if !spells {
                continue;
            }
            if called.name == "ref" {
                let ours = match texts.as_slice() {
                    [(_, _)] => true,
                    [(package, _), (_, _)] => package.as_str() == project_name,
                    _ => false,
                };
                let model = texts.last().filter(|(value, _)| value.as_str() == old);
                if let (true, Some((_, at))) = (ours, model) {
                    changes.edits.push(Edit::replace(
                        file.to_path_buf(),
                        &sql,
                        *at,
                        new,
                        Some("ref"),
                    ));
                }
            } else if !BUILT_IN_CALLS.contains(&called.name.as_str()) {
                changes.by_hand.push(HandPlace {
                    file: file.to_path_buf(),
                    span: tag.span,
                    at: sql.line_column(tag.span.start),
                    reason: format!(
                        "{} reads the model, and the name is an argument of a macro: what \
                         else the macro makes of it is not known.",
                        sql.slice(tag.span).trim()
                    ),
                });
            }
        }
    }
}

/// The model's own entry and the tests that point at it.
fn scan_yaml_names(
    world: &World,
    file: &Path,
    text: &str,
    node: &s2_project::ProjectNode,
    new: &str,
    changes: &mut ChangeSet,
) {
    let yaml = YamlText::new(text);
    let sql = SqlText::new(text);
    if node.yaml_path.as_deref() == Some(file) {
        let entry = [
            ("models", NodeKind::Model),
            ("snapshots", NodeKind::Snapshot),
        ]
        .into_iter()
        .filter(|(_, kind)| *kind == node.kind)
        .find_map(|(section, _)| yaml.find_entry(section, &node.name));
        if let Some(entry) = entry
            && let Some((_, at)) = yaml.find_entry_name(&entry)
        {
            changes.edits.push(Edit::replace(
                file.to_path_buf(),
                &sql,
                at,
                new,
                Some("name"),
            ));
        }
    }
    let _ = world;
    for test in yaml.find_relationships() {
        if test.to == TestTarget::Model(node.name.clone()) {
            changes.edits.push(Edit::replace(
                file.to_path_buf(),
                &sql,
                test.to_name,
                new,
                Some("relationships test, to"),
            ));
        }
    }
    for at in find_words(text, &node.name) {
        let span = TextSpan::new(at, at + node.name.len());
        let line = &text[text[..at].rfind('\n').map_or(0, |end| end + 1)..at];
        let edited = changes
            .edits
            .iter()
            .any(|edit| edit.file == file && edit.span.contains(span));
        let names_model = line.contains("ref(") || line.trim_start() == "model: ";
        if names_model && !edited {
            changes.look_at.push(look_place(file, &sql, span, None));
        }
    }
}

/// A model that depends on the renamed one and has no edit and no line of its own.
fn list_readers_without_ref(
    world: &World,
    model: NodeId,
    old: &str,
    changes: &mut ChangeSet,
) {
    let readers: BTreeSet<NodeId> = world
        .project
        .lineage
        .children_of(&model)
        .iter()
        .cloned()
        .collect();
    for reader in readers {
        let Some(node) = world.project.snapshot.nodes.get(&reader) else {
            continue;
        };
        let (true, Some(file)) = (has_template(node), find_node_file(world, node))
        else {
            continue;
        };
        if let Some(package) = find_package(world, node) {
            changes.by_hand.push(HandPlace {
                file,
                span: TextSpan::new(0, 0),
                at: s2_sql::LineColumn { line: 1, column: 1 },
                reason: format!(
                    "{} belongs to the package {package} and reads the model: a rename \
                     does not change a package.",
                    node.name
                ),
            });
            continue;
        }
        let covered = changes.edits.iter().any(|edit| edit.file == file)
            || changes.by_hand.iter().any(|place| place.file == file);
        if covered {
            continue;
        }
        changes.by_hand.push(HandPlace {
            file,
            span: TextSpan::new(0, 0),
            at: s2_sql::LineColumn { line: 1, column: 1 },
            reason: format!(
                "reads the model, and no ref('{old}') is written in the file."
            ),
        });
    }
}

pub(crate) fn plan_macro_rename(
    world: &World,
    old: &str,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let definitions = find_macro_definitions(world);
    if !definitions.iter().any(|definition| definition.name == old) {
        return Err(Refusal::NoName);
    }
    check_new_name_plain(new)?;
    if old == new {
        return Err(Refusal::SameName {
            name: old.to_string(),
        });
    }
    if definitions.iter().any(|definition| definition.name == new) {
        return Err(Refusal::MacroExists {
            new: new.to_string(),
        });
    }
    let mut changes = ChangeSet::new(
        format!("Rename the macro {old} to {new}"),
        Proof::FoundByName {
            what: format!("every call of {old} in the Jinja of this project."),
        },
    );
    for file in world.files.list_files() {
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        match file.extension().and_then(|ext| ext.to_str()) {
            Some("sql") => {
                scan_macro_uses(&file, &text, old, new, &definitions, &mut changes)
            }
            Some("yml") => look_at_words(&file, &text, old, &mut changes),
            _ => {}
        }
    }
    sort_places(&mut changes);
    Ok(changes)
}

fn scan_macro_uses(
    file: &Path,
    text: &str,
    old: &str,
    new: &str,
    definitions: &[crate::macros::MacroDefinition],
    changes: &mut ChangeSet,
) {
    let sql = SqlText::new(text);
    let mut named: Vec<TextSpan> = Vec::new();
    for definition in definitions
        .iter()
        .filter(|d| d.file == file && d.name == old)
    {
        changes.edits.push(Edit::replace(
            file.to_path_buf(),
            &sql,
            definition.at,
            new,
            None,
        ));
        named.push(definition.at);
    }
    for tag in scan_jinja(text).tags {
        for called in &tag.calls {
            if called.name == old {
                changes.edits.push(Edit::replace(
                    file.to_path_buf(),
                    &sql,
                    called.at,
                    new,
                    None,
                ));
                named.push(called.at);
                continue;
            }
            for argument in &called.arguments {
                let CallArgument::Text { value, at } = argument else {
                    continue;
                };
                if value == old && !named.contains(at) {
                    changes.look_at.push(look_place(file, &sql, *at, None));
                }
            }
        }
    }
}

fn look_at_words(file: &Path, text: &str, old: &str, changes: &mut ChangeSet) {
    let sql = SqlText::new(text);
    for at in find_words(text, old) {
        changes.look_at.push(look_place(
            file,
            &sql,
            TextSpan::new(at, at + old.len()),
            None,
        ));
    }
}

pub(crate) fn look_place(
    file: &Path,
    sql: &SqlText,
    span: TextSpan,
    reason: Option<String>,
) -> LookPlace {
    let at = sql.line_column(span.start);
    let line = sql
        .as_str()
        .lines()
        .nth(at.line as usize - 1)
        .unwrap_or("")
        .trim();
    LookPlace {
        file: file.to_path_buf(),
        span,
        at,
        text: line.to_string(),
        reason,
    }
}

/// Edits and places by path, the places of a file in text order.
fn sort_places(changes: &mut ChangeSet) {
    changes
        .edits
        .sort_by_key(|edit| (edit.file.clone(), edit.span.start));
    changes
        .edits
        .dedup_by(|left, right| left.file == right.file && left.span == right.span);
    changes
        .by_hand
        .sort_by_key(|place| (place.file.clone(), place.span.start));
    changes
        .look_at
        .sort_by_key(|place| (place.file.clone(), place.span.start));
}
