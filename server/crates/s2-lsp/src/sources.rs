//! The requests of sources and of Convert to dbt Model: what the project reads and no
//! YAML declares, the edit that declares it, and the tables of a file written as calls.

use std::path::{Path, PathBuf};

use lsp_types::{
    CodeAction, CodeActionKind, CodeActionParams, Command, Diagnostic,
    DiagnosticSeverity, NumberOrString,
};
use s2_refactor::{
    ChangeSet, Conversion, MissingKind, MissingSource, ProjectFiles, ReadPlace,
    Refusal, ScratchConversion, World, describe_conversion, describe_refusal,
    find_missing_sources, find_new_sources_file, find_source_files, plan_add_sources,
    plan_convert, plan_convert_scratch,
};
use s2_sql::SqlText;

use crate::analysis::{Analysis, ProjectIndex};
use crate::diagnostics::read_fix_data;
use crate::documents::DocumentStore;
use crate::paths::path_from_uri;
use crate::protocol::{
    ConvertToModelResult, FileLocation, MissingSourceKind, MissingSources,
    PlanSourcesParams, PlannedChange, PlannedOutcome, SourceFile, command,
};
use crate::refactor::{
    Confirmation, EditorFiles, editor_range_of, prepare_workspace_edit,
};
use crate::scratch::{FileRole, find_file_role};

/// A request names at most this many of the places that read a table.
const MOST_READ_BY: usize = 20;

/// What *Convert to dbt Model* is asked about.
pub(crate) enum ConvertTarget {
    /// A file of the project, or any other the server reads.
    File { uri: String },
    /// Scratch SQL, with the text on screen.
    Scratch { text: String },
}

/// Scratch SQL is read from the editor; any other file is read by the server from the
/// project, so it is named by its URI.
pub(crate) fn find_convert_target(
    documents: &DocumentStore,
    root: &Path,
    served: Option<&Analysis>,
    uri: String,
) -> ConvertTarget {
    let path = path_from_uri(&uri);
    let on_screen = documents.find(&uri).map(|document| document.text.clone());
    let text = on_screen.or_else(|| {
        path.as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
    });
    let named = path.unwrap_or_else(|| PathBuf::from(&uri));
    match text {
        Some(text)
            if find_file_role(&named, &text, root, served) == FileRole::Scratch =>
        {
            ConvertTarget::Scratch { text }
        }
        _ => ConvertTarget::File { uri },
    }
}

/// The tables the project reads that no YAML declares, and the YAML files that could
/// declare them.
pub(crate) fn answer_missing_sources(
    world: &World,
    files: &EditorFiles,
) -> MissingSources {
    MissingSources {
        items: find_missing_sources(world)
            .iter()
            .map(|missing| describe_missing(missing, files))
            .collect(),
        source_files: find_source_files(world)
            .into_iter()
            .map(|found| SourceFile {
                file: describe_path(&found.file),
                sources: found.sources,
            })
            .collect(),
        new_file: describe_path(&find_new_sources_file(world)),
    }
}

fn describe_missing(
    missing: &MissingSource,
    files: &EditorFiles,
) -> crate::protocol::MissingSource {
    let kind = match missing.kind {
        MissingKind::UndeclaredCall => MissingSourceKind::UndeclaredCall,
        MissingKind::HandWrittenTable => MissingSourceKind::HandWrittenTable,
    };
    crate::protocol::MissingSource {
        kind,
        source: missing.source.clone(),
        table: missing.table.clone(),
        database: missing.database.clone(),
        read_by: missing
            .read_by
            .iter()
            .take(MOST_READ_BY)
            .filter_map(|place| describe_place(place, files))
            .collect(),
        readers: missing.read_by.len() as u32,
        suggested_file: missing.suggested_file.as_deref().map(describe_path),
        known_columns: missing.known_columns as u32,
    }
}

fn describe_place(place: &ReadPlace, files: &EditorFiles) -> Option<FileLocation> {
    let text = files.read_file(&place.file)?;
    Some(FileLocation {
        uri: files.uri_of(&place.file),
        range: editor_range_of(&SqlText::new(&text), place.span),
    })
}

/// A project-relative path as the client reads it, with `/` between its parts.
pub(crate) fn describe_path(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy().to_string())
        .collect();
    parts.join("/")
}

/// The edit that declares the tables, for the preview: nothing is written.
pub(crate) fn answer_plan_sources(
    world: &World,
    files: &EditorFiles,
    params: &PlanSourcesParams,
) -> PlannedChange {
    let items: Vec<s2_refactor::SourceToAdd> = params
        .items
        .iter()
        .map(|item| s2_refactor::SourceToAdd {
            source: item.source.clone(),
            table: item.table.clone(),
            database: item.database.clone(),
            file: PathBuf::from(&item.file),
        })
        .collect();
    if items.is_empty() {
        let message = NO_SOURCE_TO_DECLARE.to_string();
        return PlannedChange {
            outcome: PlannedOutcome::Nothing,
            message,
            edit: None,
            files: Vec::new(),
        };
    }
    match plan_add_sources(world, &items) {
        Ok(changes) => PlannedChange {
            message: describe_declared(&changes.title),
            ..prepare_planned_change(&changes, files, Confirmation::Preview)
        },
        Err(refusal) => refuse_plan(describe_refusal(&refusal)),
    }
}

/// What is said when there is no table to declare.
pub(crate) const NO_SOURCE_TO_DECLARE: &str =
    "There is no table to declare as a source.";

/// The change as the editor takes it: its edit, and the files it changes, those that exist
/// before those it creates. Its title is the sentence, until the caller says another.
pub(crate) fn prepare_planned_change(
    changes: &ChangeSet,
    files: &EditorFiles,
    confirmation: Confirmation,
) -> PlannedChange {
    let edit = prepare_workspace_edit(changes, files, confirmation);
    let mut uris: Vec<String> = changes
        .gather_edited_files()
        .into_iter()
        .map(|file| files.uri_of(file))
        .collect();
    uris.extend(
        changes
            .new_files
            .iter()
            .map(|file| files.uri_of(&file.path)),
    );
    PlannedChange {
        outcome: PlannedOutcome::Changes,
        message: changes.title.clone(),
        edit: serde_json::to_value(edit).ok(),
        files: uris,
    }
}

/// The change's title said as done: the editor shows the sentence once the edit is made,
/// and the title stays what the preview is named.
fn describe_declared(title: &str) -> String {
    match title.strip_prefix("Declare ") {
        Some(what) => format!("Declared {what}."),
        None => title.to_string(),
    }
}

pub(crate) fn refuse_plan(message: String) -> PlannedChange {
    PlannedChange {
        outcome: PlannedOutcome::Refused,
        message,
        edit: None,
        files: Vec::new(),
    }
}

pub(crate) fn refuse_convert(message: String) -> ConvertToModelResult {
    ConvertToModelResult {
        outcome: PlannedOutcome::Refused,
        message,
        edit: None,
        text: None,
        replaced: 0,
        unknown_tables: Vec::new(),
    }
}

/// What a request to convert is answered from.
pub(crate) struct ConvertRequest<'a> {
    pub world: &'a World<'a>,
    pub files: &'a EditorFiles,
    pub index: &'a ProjectIndex,
    pub target: &'a ConvertTarget,
}

/// The tables of the file written as calls: an edit for a model of the project, the
/// text of the model for scratch SQL.
pub(crate) fn answer_convert(request: &ConvertRequest) -> ConvertToModelResult {
    match request.target {
        ConvertTarget::File { uri } => {
            let relative = path_from_uri(uri)
                .and_then(|path| request.index.relative_path(&path))
                .unwrap_or_else(|| PathBuf::from(uri));
            match plan_convert(request.world, &relative) {
                Ok(conversion) => describe_converted_model(&conversion, request.files),
                Err(refusal) => refuse_convert(describe_refusal(&refusal)),
            }
        }
        ConvertTarget::Scratch { text } => {
            match plan_convert_scratch(&request.index.project, text) {
                Ok(conversion) => describe_converted_scratch(conversion),
                Err(refusal) => refuse_convert(describe_refusal(&refusal)),
            }
        }
    }
}

fn describe_converted_model(
    conversion: &Conversion,
    files: &EditorFiles,
) -> ConvertToModelResult {
    let written = !conversion.changes.edits.is_empty();
    let edit = written.then(|| {
        let edit =
            prepare_workspace_edit(&conversion.changes, files, Confirmation::Preview);
        serde_json::to_value(edit).ok()
    });
    ConvertToModelResult {
        outcome: match written {
            true => PlannedOutcome::Changes,
            false => PlannedOutcome::Nothing,
        },
        message: describe_conversion(&conversion.replaced, &conversion.left),
        edit: edit.flatten(),
        text: None,
        replaced: conversion.replaced.total() as u32,
        unknown_tables: conversion.unknown_tables.clone(),
    }
}

fn describe_converted_scratch(conversion: ScratchConversion) -> ConvertToModelResult {
    ConvertToModelResult {
        outcome: PlannedOutcome::Changes,
        message: describe_conversion(&conversion.replaced, &conversion.left),
        edit: None,
        replaced: conversion.replaced.total() as u32,
        unknown_tables: conversion.unknown_tables,
        text: Some(conversion.text),
    }
}

/// The sentence for a request that reads a model whose text on screen does not render.
pub(crate) fn refuse_unreadable(refusal: &Refusal) -> ConvertToModelResult {
    refuse_convert(describe_refusal(refusal))
}

/// *Add raw.orders as a source…* for each hint of an unknown table that has nothing near
/// it: a command the extension answers by asking where the table goes.
pub(crate) fn prepare_add_source_actions(
    world: &World,
    text: &str,
    params: &CodeActionParams,
) -> Vec<CodeAction> {
    let default_database = &world.project.snapshot.default_database.0;
    params
        .context
        .diagnostics
        .iter()
        .filter(|diagnostic| is_unknown_table_without_fix(diagnostic))
        .filter_map(|diagnostic| {
            let (database, table) =
                read_written_table(text, diagnostic, default_database)?;
            Some(prepare_add_source_action(diagnostic, &database, &table))
        })
        .collect()
}

fn is_unknown_table_without_fix(diagnostic: &Diagnostic) -> bool {
    let is_code = matches!(
        &diagnostic.code,
        Some(NumberOrString::String(code)) if code == "unknown-table"
    );
    is_code
        && diagnostic.severity == Some(DiagnosticSeverity::HINT)
        && read_fix_data(diagnostic).is_empty()
}

fn prepare_add_source_action(
    diagnostic: &Diagnostic,
    database: &str,
    table: &str,
) -> CodeAction {
    let title = format!("Add {database}.{table} as a source…");
    CodeAction {
        title: title.clone(),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title,
            command: command::ADD_SOURCE.to_string(),
            arguments: Some(vec![serde_json::Value::String(format!(
                "{database}.{table}"
            ))]),
        }),
        ..CodeAction::default()
    }
}

/// The database and the table the diagnostic's place writes: a name of one part is in
/// the default database.
fn read_written_table(
    text: &str,
    diagnostic: &Diagnostic,
    default_database: &str,
) -> Option<(String, String)> {
    let start =
        crate::refactor::offset_of_editor_position(text, diagnostic.range.start)?;
    let end = crate::refactor::offset_of_editor_position(text, diagnostic.range.end)?;
    let written = text.get(start..end)?;
    let mut parts = split_written_name(written)?;
    let table = parts.pop()?;
    let database = parts.pop().unwrap_or_else(|| default_database.to_string());
    parts.is_empty().then_some((database, table))
}

/// The parts of `a.b` or `` `a`.`b` ``, without their quotes.
fn split_written_name(written: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut quoted = false;
    let mut characters = written.trim().chars().peekable();
    while let Some(character) = characters.next() {
        match (quoted, character) {
            (false, '`') => quoted = true,
            (true, '`') if characters.peek() == Some(&'`') => {
                part.push('`');
                characters.next();
            }
            (true, '`') => quoted = false,
            (false, '.') => parts.push(std::mem::take(&mut part)),
            (_, character) if !quoted && character.is_whitespace() => return None,
            (_, character) => part.push(character),
        }
    }
    parts.push(part);
    (!quoted && parts.iter().all(|part| !part.is_empty())).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_name_is_split_into_its_parts_without_their_quotes() {
        let split = |written: &str| split_written_name(written);
        assert_eq!(
            split("raw.orders"),
            Some(vec!["raw".into(), "orders".into()])
        );
        assert_eq!(split("orders"), Some(vec!["orders".into()]));
        assert_eq!(
            split("`raw`.`or``ders`"),
            Some(vec!["raw".into(), "or`ders".into()])
        );
        assert_eq!(split("`a.b`"), Some(vec!["a.b".into()]));
        assert_eq!(split("a b"), None);
        assert_eq!(split("`a"), None);
        assert_eq!(split("a..b"), None);
    }
}
