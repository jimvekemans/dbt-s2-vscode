//! Completion and signature help: what the editor offers at the cursor, from the text
//! on screen and what the project knows. Answered at once from what the last analysis
//! left: never after an analysis, never after an index.

mod cards;
mod cursor;
mod functions;
mod index;
mod items;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use lsp_types::Position;
use s2_catalog::{Catalog, DatabaseName, RelationKey};
use s2_complete::{
    Candidate, CompletionList, Cursor, FileKind, JinjaPlace, ModelInfo, ModelKind,
    SignatureHelp, Subject, World, gather_candidates, gather_yaml_candidates,
    prepare_signature_help,
};
use s2_sourcemap::TextSpan;

use crate::analysis::Analysis;
use crate::reading::OnScreen;
use crate::scratch::{FileRole, find_file_role, is_yaml_file};
use cursor::locate_cursor;
use functions::Functions;

pub use cards::{CardContext, describe_card};
pub use index::CompletionIndex;
pub use items::{CardOf, prepare_item, read_subject};

/// `label | grey text | what is inserted`, the last left out when the label is
/// inserted: a line of the lists a person reads.
pub fn describe_item(item: &Candidate) -> String {
    let mut parts = vec![item.label.as_str()];
    if !item.grey.is_empty() {
        parts.push(&item.grey);
    }
    if item.insert != item.label {
        parts.push(&item.insert);
    }
    parts.join(" | ")
}

/// How the editor asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Typing a letter, or Ctrl+Space.
    Invoked,
    /// A character the server advertised: it opens the list only where it should.
    Character(char),
}

pub struct CompletionRequest<'a> {
    pub on_screen: &'a OnScreen<'a>,
    pub position: Position,
    pub file: &'a Path,
    pub root: &'a Path,
    pub trigger: Trigger,
    pub models_as_ref: bool,
    /// Files saved that the project has not read yet.
    pub unread: &'a [PathBuf],
}

pub struct Completion {
    /// Each with the span of the text on screen it replaces.
    pub items: Vec<(Candidate, TextSpan)>,
    pub empty_because: Option<String>,
}

impl Completion {
    fn nothing(reason: impl Into<String>) -> Completion {
        Completion {
            items: Vec::new(),
            empty_because: Some(reason.into()),
        }
    }
}

fn nothing_known() -> &'static (CompletionIndex, Catalog) {
    static NOTHING: OnceLock<(CompletionIndex, Catalog)> = OnceLock::new();
    NOTHING.get_or_init(|| (CompletionIndex::default(), Catalog::new()))
}

/// The parts of the project a request reads, borrowed, with what the request adds.
struct Known<'a> {
    index: &'a CompletionIndex,
    catalog: &'a Catalog,
    database: DatabaseName,
    models: Cow<'a, [ModelInfo]>,
}

impl<'a> Known<'a> {
    fn find(project: Option<&'a Analysis>, unread: &[PathBuf]) -> Known<'a> {
        let (index, catalog, database) = match project {
            Some(project) => (
                project.completion(),
                &project.project.catalog,
                project.project.snapshot.default_database.clone(),
            ),
            None => {
                let (index, catalog) = nothing_known();
                (index, catalog, DatabaseName(String::new()))
            }
        };
        let models = match find_new_models(index, &database, unread) {
            new if new.is_empty() => Cow::Borrowed(index.models.as_slice()),
            new => {
                let mut all = index.models.clone();
                all.extend(new);
                Cow::Owned(all)
            }
        };
        Known {
            index,
            catalog,
            database,
            models,
        }
    }

    fn world(&self, file: FileKind) -> World<'_> {
        World {
            schemas: self.catalog,
            default_database: self.database.clone(),
            file,
            models: &self.models,
            sources: &self.index.sources,
            macros: &self.index.macros,
            variables: &self.index.variables,
            usage: &self.index.usage,
            functions: &Functions,
            injected_models: &self.index.injected,
        }
    }
}

/// A model file saved a moment ago is offered before the project is read again.
fn find_new_models(
    index: &CompletionIndex,
    database: &DatabaseName,
    unread: &[PathBuf],
) -> Vec<ModelInfo> {
    unread
        .iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
        .filter(|path| path.components().any(|part| part.as_os_str() == "models"))
        .filter_map(|path| {
            let name = path.file_stem()?.to_string_lossy().to_string();
            let known = index
                .models
                .iter()
                .any(|model| model.name.eq_ignore_ascii_case(&name));
            (!known).then(|| ModelInfo {
                relation: RelationKey::new(&database.0, &name),
                kind: ModelKind::Model,
                materialized: "view".to_string(),
                key_columns: Vec::new(),
                file: path.display().to_string(),
                columns: Vec::new(),
                name,
            })
        })
        .collect()
}

fn find_file_kind(request: &CompletionRequest, known: &Known) -> FileKind {
    let project = request.on_screen.project;
    if let Some(view) = &request.on_screen.model
        && let Some(node) = view.analysis.find_project_node(&view.file.node)
    {
        return FileKind::Model {
            name: node.name.clone(),
            relation: node.relation.clone(),
        };
    }
    let role =
        find_file_role(request.file, request.on_screen.text, request.root, project);
    let stem = request
        .file
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    match role {
        FileRole::Definitions => FileKind::Macros,
        FileRole::Model | FileRole::UnknownProjectFile | FileRole::TurnedOff => {
            FileKind::Model {
                relation: RelationKey::new(&known.database.0, &stem),
                name: stem,
            }
        }
        FileRole::Scratch | FileRole::Yaml => FileKind::Scratch,
    }
}

/// The list at the cursor of the text on screen.
pub fn gather_completion(request: &CompletionRequest) -> Completion {
    let on_screen = request.on_screen;
    let Some(offset) = on_screen.offset_of(request.position) else {
        return Completion::nothing("");
    };
    let known = Known::find(on_screen.project, request.unread);
    if is_yaml_file(request.file) {
        let world = known.world(FileKind::Scratch);
        let list = gather_yaml_candidates(on_screen.text, offset, &world);
        return finish(list, request, &known, |span| span);
    }
    let kind = find_file_kind(request, &known);
    let world = known.world(kind);
    let located = locate_cursor(
        on_screen.text,
        offset,
        on_screen.model.as_ref(),
        &known.index.names,
        &world,
    );
    if !is_wanted(request.trigger, on_screen.text, offset, &located.cursor) {
        return Completion::nothing("");
    }
    let list = gather_candidates(&located.cursor, &world);
    finish(list, request, &known, |span| located.place_on_screen(span))
}

fn finish(
    list: CompletionList,
    request: &CompletionRequest,
    known: &Known,
    place: impl Fn(TextSpan) -> TextSpan,
) -> Completion {
    let mut items: Vec<(Candidate, TextSpan)> = list
        .items
        .into_iter()
        .map(|item| {
            let span = place(item.replaces);
            (item, span)
        })
        .collect();
    if !request.models_as_ref {
        for (item, _) in &mut items {
            write_as_table_name(item, known);
        }
    }
    Completion {
        items,
        empty_because: list.empty_because,
    }
}

/// With `completion.modelsAsRef` off a model is inserted as its table name.
fn write_as_table_name(item: &mut Candidate, known: &Known) {
    let relation = match &item.subject {
        Subject::Model { name } => known
            .models
            .iter()
            .find(|model| model.name == *name)
            .map(|model| model.relation.clone()),
        _ => None,
    };
    if let Some(relation) = relation
        && item.insert.starts_with("{{")
    {
        item.insert = format!("{}.{}", relation.database, relation.table);
    }
}

/// A trigger character opens the list only where the golden's fifth rule says: after
/// `from`, `join`, `on`, `by`, a dot, an opening quote inside `ref(`, `source(`,
/// `var(`, and after `{{ `. A letter or Ctrl+Space always answers.
fn is_wanted(trigger: Trigger, text: &str, offset: usize, cursor: &Cursor) -> bool {
    let Trigger::Character(character) = trigger else {
        return true;
    };
    let place = match cursor {
        Cursor::Jinja(cursor) => Some(&cursor.place),
        Cursor::Sql(_) => None,
    };
    let starts_expression = matches!(
        place,
        Some(JinjaPlace::ExpressionStart | JinjaPlace::TagStart { .. })
    );
    match character {
        '.' => true,
        ' ' => starts_expression || follows_opening_word(&text[..offset]),
        '\'' | '"' => matches!(
            place,
            Some(
                JinjaPlace::RefName
                    | JinjaPlace::SourceName
                    | JinjaPlace::SourceTable { .. }
                    | JinjaPlace::VariableName
                    | JinjaPlace::ConfigValue { .. }
            )
        ),
        '{' => starts_expression,
        '(' => {
            matches!(place, Some(JinjaPlace::ConfigKey { .. }))
                || text[..offset]
                    .strip_suffix('(')
                    .is_some_and(follows_opening_word)
        }
        ',' => matches!(place, Some(JinjaPlace::ConfigKey { .. })),
        _ => true,
    }
}

/// The last word before the cursor is one after which a name is written.
fn follows_opening_word(before: &str) -> bool {
    let word = before
        .trim_end()
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()
        .unwrap_or_default();
    ["from", "join", "on", "by"]
        .iter()
        .any(|opening| opening.eq_ignore_ascii_case(word))
}

/// Signature help for the call around the cursor.
pub fn prepare_help(request: &CompletionRequest) -> Option<SignatureHelp> {
    let on_screen = request.on_screen;
    let offset = on_screen.offset_of(request.position)?;
    let known = Known::find(on_screen.project, request.unread);
    let kind = find_file_kind(request, &known);
    let world = known.world(kind);
    let located = locate_cursor(
        on_screen.text,
        offset,
        on_screen.model.as_ref(),
        &known.index.names,
        &world,
    );
    prepare_signature_help(&located.cursor, &world)
}

#[cfg(test)]
mod tests {
    use s2_complete::JinjaCursor;

    use super::*;

    fn is_wanted_after(character: char, text: &str) -> bool {
        let cursor = Cursor::Jinja(JinjaCursor {
            typed: TextSpan::new(text.len(), text.len()),
            place: JinjaPlace::Elsewhere,
        });
        is_wanted(Trigger::Character(character), text, text.len(), &cursor)
    }

    #[test]
    fn an_opening_parenthesis_opens_the_list_only_after_an_opening_word() {
        assert!(is_wanted_after('(', "select * from ("));
        assert!(is_wanted_after('(', "select * from é join ("));
        assert!(!is_wanted_after('(', "select count("));
        assert!(!is_wanted_after('(', "select é"));
        assert!(!is_wanted_after('(', "select 日本"));
        assert!(!is_wanted_after('(', ""));
        assert!(!is_wanted_after('(', "("));
    }

    #[test]
    fn a_space_opens_the_list_only_after_an_opening_word() {
        assert!(is_wanted_after(' ', "select é from "));
        assert!(!is_wanted_after(' ', "select é "));
        assert!(!is_wanted_after(' ', ""));
    }
}
