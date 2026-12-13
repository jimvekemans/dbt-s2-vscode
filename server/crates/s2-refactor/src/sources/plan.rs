//! Planning the edits that declare tables as sources: the checks of what was asked, the
//! items grouped by file, and the title of the change.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::find::{gather_declared_tables, is_in_models};
use super::words::{NameOf, SourceToAdd, SourcesRefusal};
use super::write::{write_in_file, write_new_file};
use crate::World;
use crate::changes::{ChangeSet, Proof};
use crate::refusal::Refusal;
use crate::yaml::{YamlText, is_yaml_file};

/// The edits of the sources files that declare the tables; nothing else of a file moves.
pub fn plan_add_sources(
    world: &World,
    items: &[SourceToAdd],
) -> Result<ChangeSet, Refusal> {
    let wanted = drop_repeats(items);
    refuse_odd_names(&wanted)?;
    let mut changes = ChangeSet::new(describe_title(&wanted), Proof::NothingRead);
    for (file, group) in group_by_file(&wanted) {
        refuse_misplaced_file(world, &file)?;
        let existing = read_existing_file(world, &file)?;
        refuse_declared(world, &file, existing.as_deref(), &group)?;
        match existing {
            Some(text) => changes
                .edits
                .extend(write_in_file(world, &file, &text, &group)?),
            None => changes.new_files.push(write_new_file(world, &file, &group)),
        }
    }
    Ok(changes)
}

/// The first of each source and table, in the order they came.
fn drop_repeats(items: &[SourceToAdd]) -> Vec<&SourceToAdd> {
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    items
        .iter()
        .filter(|item| seen.insert((item.source.as_str(), item.table.as_str())))
        .collect()
}

fn refuse_odd_names(items: &[&SourceToAdd]) -> Result<(), SourcesRefusal> {
    for item in items {
        let names = [
            (NameOf::Source, Some(&item.source)),
            (NameOf::Table, Some(&item.table)),
            (NameOf::Database, item.database.as_ref()),
        ];
        for (what, name) in names {
            let Some(name) = name else {
                continue;
            };
            if !is_one_plain_line(name) {
                return Err(SourcesRefusal::NotOnePlainLine {
                    what,
                    name: name.clone(),
                });
            }
        }
    }
    Ok(())
}

pub(crate) fn is_one_plain_line(name: &str) -> bool {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    !name.is_empty() && name == name.trim() && !name.contains(breaks)
}

fn describe_title(items: &[&SourceToAdd]) -> String {
    let files = group_by_file(items);
    match (items, files.as_slice()) {
        ([], _) => "Declare no table as a source".to_string(),
        ([only], _) => format!(
            "Declare {}.{} in {}",
            only.source,
            only.table,
            only.file.display()
        ),
        (_, [(file, _)]) => {
            format!("Declare {} tables in {}", items.len(), file.display())
        }
        _ => format!("Declare {} tables in {} files", items.len(), files.len()),
    }
}

/// The items of each file, files in the order they are first named.
fn group_by_file<'a>(
    items: &[&'a SourceToAdd],
) -> Vec<(PathBuf, Vec<&'a SourceToAdd>)> {
    let mut groups: Vec<(PathBuf, Vec<&SourceToAdd>)> = Vec::new();
    for item in items {
        match groups.iter_mut().find(|(file, _)| *file == item.file) {
            Some((_, group)) => group.push(item),
            None => groups.push((item.file.clone(), vec![item])),
        }
    }
    groups
}

fn refuse_misplaced_file(world: &World, file: &Path) -> Result<(), SourcesRefusal> {
    let file_is = |refusal: fn(PathBuf) -> SourcesRefusal| refusal(file.to_path_buf());
    if !is_in_models(world, file) {
        return Err(file_is(|file| SourcesRefusal::OutsideModels { file }));
    }
    if !is_yaml_file(file) {
        return Err(file_is(|file| SourcesRefusal::NotYaml { file }));
    }
    let folder_links_out = file
        .parent()
        .is_some_and(|folder| world.files.links_outside(folder));
    match world.files.links_outside(file) || folder_links_out {
        true => Err(file_is(|file| SourcesRefusal::LinkedOutside { file })),
        false => Ok(()),
    }
}

/// The text of the file, `None` for a file to create. Only a file the project lists is
/// read: the client names the path, and a pipe or a device is no file to read.
fn read_existing_file(
    world: &World,
    file: &Path,
) -> Result<Option<String>, SourcesRefusal> {
    let unreadable = || SourcesRefusal::Unreadable {
        file: file.to_path_buf(),
    };
    if world.files.list_files().iter().any(|listed| listed == file) {
        return world.files.read_file(file).map(Some).ok_or_else(unreadable);
    }
    match world.files.has_file(file) {
        true => Err(unreadable()),
        false => Ok(None),
    }
}

/// A table the project declares already, wherever it is declared, or the file has.
fn refuse_declared(
    world: &World,
    file: &Path,
    text: Option<&str>,
    items: &[&SourceToAdd],
) -> Result<(), SourcesRefusal> {
    let declared = gather_declared_tables(world);
    let yaml = text.map(YamlText::new);
    for item in items {
        let key = (item.source.clone(), item.table.clone());
        let here = yaml.as_ref().is_some_and(|yaml| {
            yaml.find_table_entry(&item.source, &item.table).is_some()
        });
        let found = match (declared.get(&key), here) {
            (Some(declaring), _) => declaring.clone().or(Some(file.to_path_buf())),
            (None, true) => Some(file.to_path_buf()),
            (None, false) => None,
        };
        if let Some(found) = found {
            return Err(SourcesRefusal::AlreadyDeclared {
                source_name: item.source.clone(),
                table: item.table.clone(),
                file: found,
            });
        }
    }
    Ok(())
}
