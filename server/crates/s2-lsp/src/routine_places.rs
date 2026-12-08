//! Definition and references on the names of a routine: a parameter, a variable, the
//! variable of a loop, and a procedure or function that a file of the workspace creates.

use std::path::{Path, PathBuf};

use lsp_types::{Location, Uri};
use s2_outline::blank_jinja;
use s2_sql::{
    NameAt, RoutineReferenceKind, SqlText, TextSpan, find_declared_uses, find_name_at,
    find_routine_references, read_routine_file,
};

use crate::documents::DocumentStore;
use crate::paths::{path_from_uri, uri_from_path};
use crate::refactor::editor_range_of;
use crate::refactor::to_lsp_range;
use crate::routines::{RoutineIndex, list_sql_files};

/// What the editor asks, and what the server knows.
pub(crate) struct PlacesAsk<'a> {
    /// The text of the file as the editor shows it.
    pub text: &'a str,
    pub uri: &'a str,
    /// A byte offset of `text`.
    pub offset: usize,
    pub root: &'a Path,
    pub documents: &'a DocumentStore,
    pub routines: &'a RoutineIndex,
    /// Whether the places that declare or create the name are listed; `None` for a
    /// definition.
    pub with_declaration: Option<bool>,
}

/// The places the request asks for; `None` when the name at the cursor is no name of a
/// routine, and the answer is left to the other readings.
pub(crate) fn find_places(ask: &PlacesAsk) -> Option<Vec<Location>> {
    let blank = blank_jinja(ask.text);
    let file = read_routine_file(&blank);
    let found = find_name_at(&blank, &file, ask.offset)?;
    let uri: Uri = ask.uri.parse().ok()?;
    match found {
        NameAt::Declared {
            routine, declared, ..
        } => {
            let sql = SqlText::new(ask.text);
            let place = |span: TextSpan| Location {
                uri: uri.clone(),
                range: to_lsp_range(editor_range_of(&sql, span)),
            };
            let Some(include) = ask.with_declaration else {
                return Some(vec![place(declared.at)]);
            };
            let uses = find_declared_uses(&blank, routine, declared);
            Some(
                uses.uses
                    .iter()
                    .filter(|used| include || used.at != declared.at)
                    .map(|used| place(used.at))
                    .collect(),
            )
        }
        NameAt::Routine { name, .. } => {
            let homes = ask.routines.find(&name);
            if homes.is_empty() {
                return None;
            }
            match ask.with_declaration {
                None => Some(
                    homes
                        .iter()
                        .filter_map(|home| {
                            Some(Location {
                                uri: uri_from_path(&home.path).parse().ok()?,
                                range: to_lsp_range(home.name_at),
                            })
                        })
                        .collect(),
                ),
                Some(include) => Some(find_references(ask, &name, include)),
            }
        }
    }
}

/// Every `.sql` file of the workspace, the open ones as typed.
fn read_workspace_files(ask: &PlacesAsk) -> Vec<(PathBuf, String)> {
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    for (uri, document) in ask.documents.gather_open() {
        if let Some(path) = path_from_uri(uri)
            && path.extension().is_some_and(|extension| extension == "sql")
        {
            files.push((path, document.text.clone()));
        }
    }
    for path in list_sql_files(ask.root) {
        if files.iter().any(|(open, _)| *open == path) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            files.push((path, text));
        }
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

fn find_references(ask: &PlacesAsk, name: &str, include: bool) -> Vec<Location> {
    let mut found = Vec::new();
    for (path, text) in read_workspace_files(ask) {
        let blank = blank_jinja(&text);
        let references = find_routine_references(&blank, name);
        let sql = SqlText::new(&blank);
        let Ok(uri) = uri_from_path(&path).parse::<Uri>() else {
            continue;
        };
        for reference in references.places {
            if !include && reference.kind == RoutineReferenceKind::Definition {
                continue;
            }
            found.push(Location {
                uri: uri.clone(),
                range: to_lsp_range(editor_range_of(&sql, reference.at)),
            });
        }
    }
    found
}
