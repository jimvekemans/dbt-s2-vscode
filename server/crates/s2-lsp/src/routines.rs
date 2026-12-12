//! The procedures and functions that the files of the workspace create: the saved files
//! read from the folder, the files open in the editor from the text on screen.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use s2_outline::blank_jinja;
use s2_sql::{Routine, SqlText, read_routine_file};

use crate::documents::DocumentStore;
use crate::paths::{path_from_uri, read_text_within};
use crate::protocol::TextRange;
use crate::refactor::editor_range_of;

/// A routine and the file that creates it.
#[derive(Debug, Clone)]
pub struct RoutineHome {
    pub path: PathBuf,
    /// The line of its name, from 0.
    pub line: u32,
    /// Its name, without the database, as the editor counts.
    pub name_at: TextRange,
    pub routine: Routine,
}

/// The routines of a request, by name.
#[derive(Debug, Clone, Default)]
pub struct RoutineIndex {
    homes: Vec<RoutineHome>,
}

impl RoutineIndex {
    pub fn is_empty(&self) -> bool {
        self.homes.is_empty()
    }

    /// The homes of a routine with this name, as written with or without its database;
    /// without case.
    pub fn find(&self, name: &str) -> Vec<&RoutineHome> {
        self.homes
            .iter()
            .filter(|home| {
                let own = home.routine.name.as_str();
                own.eq_ignore_ascii_case(name)
                    || own
                        .rsplit('.')
                        .next()
                        .is_some_and(|last| last.eq_ignore_ascii_case(name))
            })
            .collect()
    }
}

/// The saved files' routines, read once and again after a change of the files.
#[derive(Default)]
pub struct RoutineCache {
    saved: Mutex<Option<Arc<Vec<RoutineHome>>>>,
}

/// Larger files are not procedure files. A link is not a file here: it is not followed.
pub const LARGEST_FILE: u64 = 1 << 20;
const DEEPEST_FOLDER: usize = 6;
const SKIPPED_FOLDERS: [&str; 5] = [
    "target",
    "logs",
    "node_modules",
    "dbt_packages",
    "dbt_modules",
];

impl RoutineCache {
    /// A file of the folder changed, or may have.
    pub fn forget(&self) {
        if let Ok(mut saved) = self.saved.lock() {
            *saved = None;
        }
    }

    /// What the open files create, and what the other files of the folder do.
    pub fn gather(&self, root: &Path, documents: &DocumentStore) -> RoutineIndex {
        let saved = match self.saved.lock() {
            Ok(mut saved) => saved
                .get_or_insert_with(|| Arc::new(scan_folder(root)))
                .clone(),
            Err(_) => Arc::new(Vec::new()),
        };
        let mut homes = Vec::new();
        let mut open = Vec::new();
        for (uri, document) in documents.gather_open() {
            let Some(path) = path_from_uri(uri) else {
                continue;
            };
            if is_sql(&path) {
                homes.extend(read_homes(&path, &document.text));
                open.push(path);
            }
        }
        homes.extend(
            saved
                .iter()
                .filter(|home| !open.contains(&home.path))
                .cloned(),
        );
        homes.sort_by(|left, right| {
            (&left.path, left.line).cmp(&(&right.path, right.line))
        });
        RoutineIndex { homes }
    }
}

fn is_sql(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "sql")
}

fn read_homes(path: &Path, text: &str) -> Vec<RoutineHome> {
    let lower = text.to_ascii_lowercase();
    let may_create = lower.contains("create")
        && (lower.contains("procedure") || lower.contains("function"));
    if !may_create {
        return Vec::new();
    }
    let blank = blank_jinja(text);
    let sql = SqlText::new(&blank);
    read_routine_file(&blank)
        .routines()
        .map(|routine| RoutineHome {
            path: path.to_path_buf(),
            line: sql.utf16_position(routine.name_at.start).line,
            name_at: editor_range_of(&sql, routine.find_own_name(&blank)),
            routine: routine.clone(),
        })
        .collect()
}

fn scan_folder(root: &Path) -> Vec<RoutineHome> {
    let mut homes = Vec::new();
    for path in list_sql_files(root) {
        if let Some(text) = read_text_within(&path, LARGEST_FILE) {
            homes.extend(read_homes(&path, &text));
        }
    }
    homes
}

/// Every `.sql` file under `root` that can hold routines, absolute and sorted.
pub fn list_sql_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![(root.to_path_buf(), 0usize)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let skipped =
                    name.starts_with('.') || SKIPPED_FOLDERS.contains(&name.as_str());
                if !skipped && depth < DEEPEST_FOLDER {
                    folders.push((path, depth + 1));
                }
            } else if kind.is_file()
                && is_sql(&path)
                && entry
                    .metadata()
                    .is_ok_and(|meta| meta.len() <= LARGEST_FILE)
            {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_link_named_like_a_sql_file_is_not_listed_nor_read() {
        let folder = std::env::temp_dir()
            .join(format!("s2-lsp-routines-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("own.sql"), "select 1").unwrap();
        std::os::unix::fs::symlink("/dev/zero", folder.join("zero.sql")).unwrap();
        std::os::unix::fs::symlink(folder.join("own.sql"), folder.join("copy.sql"))
            .unwrap();
        let listed: Vec<String> = list_sql_files(&folder)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(listed, ["own.sql"]);
    }
}
