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
use crate::paths::{path_from_uri, read_text_within, uri_from_path};
use crate::refactor::editor_range_of;
use crate::refactor::to_lsp_range;
use crate::routines::{LARGEST_FILE, RoutineIndex, list_sql_files};

/// Whether references hold the place that declares or creates the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Declaration {
    Included,
    Left,
}

impl From<bool> for Declaration {
    fn from(included: bool) -> Declaration {
        match included {
            true => Declaration::Included,
            false => Declaration::Left,
        }
    }
}

/// What the editor asks, and what the server knows.
pub(crate) struct PlacesAsk<'a> {
    /// The text of the file as the editor shows it.
    pub text: &'a str,
    pub uri: &'a str,
    /// A byte offset of `text`.
    pub offset: usize,
    pub root: &'a Path,
    pub documents: &'a DocumentStore,
    /// The routines of the workspace, asked for when the cursor is on a routine's name:
    /// that reads every `.sql` file of the folder the first time after a change.
    pub routines: &'a dyn Fn() -> RoutineIndex,
    /// `None` for a definition.
    pub with_declaration: Option<Declaration>,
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
            let Some(declaration) = ask.with_declaration else {
                return Some(vec![place(declared.at)]);
            };
            let uses = find_declared_uses(&blank, routine, declared);
            Some(
                uses.uses
                    .iter()
                    .filter(|used| {
                        declaration == Declaration::Included || used.at != declared.at
                    })
                    .map(|used| place(used.at))
                    .collect(),
            )
        }
        NameAt::Routine { name, .. } => {
            let routines = (ask.routines)();
            let homes = routines.find(&name);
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
                Some(declaration) => Some(find_references(ask, &name, declaration)),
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
        if let Some(text) = read_text_within(&path, LARGEST_FILE) {
            files.push((path, text));
        }
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

fn find_references(
    ask: &PlacesAsk,
    name: &str,
    declaration: Declaration,
) -> Vec<Location> {
    let mut found = Vec::new();
    for (path, text) in read_workspace_files(ask) {
        let blank = blank_jinja(&text);
        let references = find_routine_references(&blank, name);
        let sql = SqlText::new(&blank);
        let Ok(uri) = uri_from_path(&path).parse::<Uri>() else {
            continue;
        };
        for reference in references.places {
            if declaration == Declaration::Left
                && reference.kind == RoutineReferenceKind::Definition
            {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routines::RoutineCache;

    const CREATES: &str =
        "CREATE PROCEDURE load_orders() AS\nBEGIN\n  SELECT 1;\nEND;\n";
    const CALLS: &str = "CALL load_orders();\n";

    fn places_of_the_call(with_declaration: Option<Declaration>) -> Vec<String> {
        let mut documents = DocumentStore::default();
        documents.open("file:///nowhere/a_calls.sql", 1, CALLS.to_string());
        documents.open("file:///nowhere/b_creates.sql", 1, CREATES.to_string());
        let root = Path::new("/nowhere");
        let routines = RoutineCache::default().gather(root, &documents);
        let ask = PlacesAsk {
            text: CALLS,
            uri: "file:///nowhere/a_calls.sql",
            offset: CALLS.find("load_orders").unwrap(),
            root,
            documents: &documents,
            routines: &|| routines.clone(),
            with_declaration,
        };
        let found = find_places(&ask).expect("the call names a routine");
        found
            .iter()
            .map(|place| {
                let start = place.range.start;
                let file = place.uri.as_str().rsplit('/').next().unwrap();
                format!("{file} {}:{}", start.line, start.character)
            })
            .collect()
    }

    #[test]
    fn references_hold_the_definition_only_when_the_declaration_is_asked_for() {
        assert_eq!(
            places_of_the_call(Some(Declaration::Included)),
            ["a_calls.sql 0:5", "b_creates.sql 0:17"]
        );
        assert_eq!(
            places_of_the_call(Some(Declaration::Left)),
            ["a_calls.sql 0:5"]
        );
        assert_eq!(places_of_the_call(None), ["b_creates.sql 0:17"]);
    }

    #[test]
    fn the_folder_is_read_for_the_name_of_a_routine_and_not_for_any_other_name() {
        let documents = DocumentStore::default();
        let asked = std::cell::Cell::new(0);
        let routines = || {
            asked.set(asked.get() + 1);
            RoutineIndex::default()
        };
        let text = "CREATE PROCEDURE p(amount INT) AS\nBEGIN\n  SELECT amount;\nEND;\n";
        let ask_at = |offset: usize| {
            let ask = PlacesAsk {
                text,
                uri: "file:///nowhere/p.sql",
                offset,
                root: Path::new("/nowhere"),
                documents: &documents,
                routines: &routines,
                with_declaration: None,
            };
            find_places(&ask)
        };
        // The parameter: its own place, and no file is read for it.
        let places = ask_at(text.rfind("amount").unwrap());
        assert_eq!(places.map(|found| found.len()), Some(1));
        assert_eq!(asked.get(), 0);
        // A call of a routine the folder does not hold: the folder is asked once.
        let call = "CALL elsewhere();";
        let ask = PlacesAsk {
            text: call,
            uri: "file:///nowhere/c.sql",
            offset: 6,
            root: Path::new("/nowhere"),
            documents: &documents,
            routines: &routines,
            with_declaration: None,
        };
        assert_eq!(find_places(&ask), None);
        assert_eq!(asked.get(), 1);
    }
}
