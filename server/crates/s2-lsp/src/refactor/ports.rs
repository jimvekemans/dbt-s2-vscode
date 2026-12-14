//! What `s2-refactor` reads and renders through: the engine, and the project's files
//! as the editor has them.

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use lsp_types::Position;
use s2_engine::{CannotRender, EngineProject, ProjectFolders};
use s2_graph::IndexedProject;
use s2_project::{CompiledRender, NodeId, ProjectNode};
use s2_refactor::{ProjectFiles, RenderFailure, RenderModel};
use s2_sourcemap::SourceMap;
use s2_sql::{SqlText, TextSpan, Utf16Position};

use crate::analysis::range_of;
use crate::buffer::gather_variants;
use crate::paths::uri_from_path;
use crate::protocol::TextRange;
use crate::routines::list_sql_files;

/// Renders text as a model's template with the engine, every variant the model has;
/// stops at the next render once `cancel` is set.
pub struct EngineRenderer<'a> {
    pub engine: &'a EngineProject,
    pub project: &'a IndexedProject,
    pub cancel: Option<&'a AtomicBool>,
}

pub(crate) const CANCELLED: &str = "cancelled";

impl EngineRenderer<'_> {
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }

    pub(crate) fn render_text(
        &self,
        saved: &ProjectNode,
        text: &str,
    ) -> Result<Vec<CompiledRender>, CannotRender> {
        let mut renders = Vec::new();
        for variant in gather_variants(saved) {
            let render = self.engine.render_buffer(&saved.id, variant, text)?;
            let compiled_path = saved
                .find_render(variant)
                .and_then(|stored| stored.compiled_path.clone());
            renders.push(CompiledRender {
                variant,
                source_map: Some(SourceMap::from_render_spans(
                    &render.spans,
                    text,
                    &render.sql,
                )),
                sql: render.sql,
                compiled_path,
            });
        }
        Ok(renders)
    }
}

impl RenderModel for EngineRenderer<'_> {
    fn render_model(
        &self,
        model: &NodeId,
        text: &str,
    ) -> Result<Vec<CompiledRender>, RenderFailure> {
        if self.is_cancelled() {
            return Err(RenderFailure {
                message: CANCELLED.to_string(),
            });
        }
        let saved =
            self.project
                .snapshot
                .nodes
                .get(model)
                .ok_or_else(|| RenderFailure {
                    message: format!("{} is not a model of the project", model.0),
                })?;
        self.render_text(saved, text)
            .map_err(|failure| RenderFailure {
                message: failure.to_string(),
            })
    }
}

/// An open file: its text on screen and the version the editor gave it.
#[derive(Debug, Clone)]
pub struct ScreenText {
    pub path: PathBuf,
    pub version: Option<i32>,
    pub text: String,
}

/// The project's files: the text on screen of an open file, the saved file otherwise.
/// What was read is kept, so that places are counted in the text the change read.
pub struct EditorFiles {
    root: PathBuf,
    on_screen: BTreeMap<PathBuf, ScreenText>,
    listed: Vec<PathBuf>,
    scripts: OnceCell<Vec<PathBuf>>,
    packages: PathBuf,
    models: Vec<PathBuf>,
    read: RefCell<BTreeMap<PathBuf, Option<String>>>,
}

impl EditorFiles {
    /// `on_screen` by project-relative path.
    pub fn new(
        root: &Path,
        on_screen: Vec<ScreenText>,
        folders: Option<&ProjectFolders>,
    ) -> EditorFiles {
        let differs = |screen: &ScreenText| {
            std::fs::read_to_string(root.join(&screen.path))
                .map_or(true, |saved| !is_saved_text(&saved, &screen.text))
        };
        EditorFiles {
            root: root.to_path_buf(),
            on_screen: on_screen
                .into_iter()
                .filter(differs)
                .map(|screen| (screen.path.clone(), screen))
                .collect(),
            listed: list_project_files(root, folders),
            scripts: OnceCell::new(),
            packages: folders
                .map(|folders| {
                    let packages = &folders.packages;
                    packages
                        .strip_prefix(root)
                        .unwrap_or(packages)
                        .to_path_buf()
                })
                .filter(|packages| !packages.as_os_str().is_empty())
                .unwrap_or_else(|| PathBuf::from("dbt_packages")),
            models: find_model_folders(root, folders),
            read: RefCell::new(BTreeMap::new()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn uri_of(&self, relative: &Path) -> String {
        uri_from_path(&self.root.join(relative))
    }

    pub fn version_of(&self, relative: &Path) -> Option<i32> {
        self.on_screen
            .get(relative)
            .and_then(|screen| screen.version)
    }

    pub fn screen_text(&self, relative: &Path) -> Option<&str> {
        self.on_screen
            .get(relative)
            .map(|screen| screen.text.as_str())
    }

    /// The open files whose text on screen is not what is saved.
    pub fn gather_unsaved(&self) -> Vec<PathBuf> {
        self.on_screen
            .values()
            .filter(|screen| {
                let saved = std::fs::read_to_string(self.root.join(&screen.path));
                saved.map_or(true, |saved| saved != screen.text)
            })
            .map(|screen| screen.path.clone())
            .collect()
    }
}

/// The editor shows a file without its byte-order mark, and counts its characters
/// without it.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// Whether the text on screen is the saved text as the editor shows it: without a
/// byte-order mark, every line with the same ending.
pub(crate) fn is_saved_text(saved: &str, screen: &str) -> bool {
    let saved = saved.strip_prefix(BYTE_ORDER_MARK).unwrap_or(saved);
    saved == screen || saved.replace("\r\n", "\n") == screen.replace("\r\n", "\n")
}

/// The editor's range of `span` in a file's text as it was read: on the first line of a
/// text that starts with a byte-order mark, one character less.
pub(crate) fn editor_range_of(text: &SqlText, span: TextSpan) -> TextRange {
    let mut range = range_of(text, span);
    if text.as_str().starts_with(BYTE_ORDER_MARK) {
        for position in [&mut range.start, &mut range.end] {
            if position.line == 0 {
                position.character = position.character.saturating_sub(1);
            }
        }
    }
    range
}

/// The byte offset of the editor's `position` in a file's text as it was read.
pub(crate) fn offset_of_editor_position(
    text: &str,
    position: Position,
) -> Option<usize> {
    let marked = position.line == 0 && text.starts_with(BYTE_ORDER_MARK);
    SqlText::new(text).byte_offset_of_utf16(Utf16Position {
        line: position.line,
        character: position.character.saturating_add(u32::from(marked)),
    })
}

impl ProjectFiles for EditorFiles {
    fn read_file(&self, path: &Path) -> Option<String> {
        if let Some(screen) = self.on_screen.get(path) {
            return Some(screen.text.clone());
        }
        self.read
            .borrow_mut()
            .entry(path.to_path_buf())
            .or_insert_with(|| std::fs::read_to_string(self.root.join(path)).ok())
            .clone()
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.listed.clone()
    }

    fn list_script_files(&self) -> Vec<PathBuf> {
        self.scripts
            .get_or_init(|| {
                let mut files: Vec<PathBuf> = list_sql_files(&self.root)
                    .iter()
                    .filter_map(|path| path.strip_prefix(&self.root).ok())
                    .map(Path::to_path_buf)
                    .collect();
                files.extend(
                    self.on_screen
                        .keys()
                        .filter(|path| path.extension().is_some_and(|ext| ext == "sql"))
                        .cloned(),
                );
                files.retain(|path| !self.listed.contains(path));
                files.sort();
                files.dedup();
                files
            })
            .clone()
    }

    fn has_file(&self, path: &Path) -> bool {
        self.on_screen.contains_key(path)
            || std::fs::symlink_metadata(self.root.join(path)).is_ok()
    }

    fn links_outside(&self, path: &Path) -> bool {
        let real = std::fs::canonicalize(self.root.join(path));
        let root = std::fs::canonicalize(&self.root);
        match (real, root) {
            (Ok(real), Ok(root)) => !real.starts_with(root),
            _ => false,
        }
    }

    fn package_folder(&self) -> PathBuf {
        self.packages.clone()
    }

    fn model_folders(&self) -> Vec<PathBuf> {
        self.models.clone()
    }
}

/// The folders of models, project-relative: the engine's, else `models`.
fn find_model_folders(root: &Path, folders: Option<&ProjectFolders>) -> Vec<PathBuf> {
    let found: Vec<PathBuf> = folders
        .map(|folders| {
            folders
                .models
                .iter()
                .map(|folder| folder.strip_prefix(root).unwrap_or(folder).to_path_buf())
                .filter(|folder| !folder.as_os_str().is_empty())
                .collect()
        })
        .unwrap_or_default();
    match found.is_empty() {
        true => vec![PathBuf::from("models")],
        false => found,
    }
}

/// `dbt_project.yml` and every `.sql` and `.yml` file under the folders of models,
/// macros, tests, snapshots and analyses, project-relative and sorted; without the
/// folders, every such file of the project but packages, build output and logs.
pub fn list_project_files(
    root: &Path,
    folders: Option<&ProjectFolders>,
) -> Vec<PathBuf> {
    let starts: Vec<PathBuf> = match folders {
        Some(folders) => folders
            .models
            .iter()
            .chain(&folders.macros)
            .chain(&folders.tests)
            .chain(&folders.snapshots)
            .chain(&folders.analyses)
            .cloned()
            .collect(),
        None => vec![PathBuf::new()],
    };
    let skipped = |name: &str| {
        name.starts_with('.')
            || ["target", "dbt_packages", "dbt_modules", "logs"].contains(&name)
    };
    let mut files = vec![PathBuf::from("dbt_project.yml")];
    let mut folders: Vec<PathBuf> = starts;
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let relative = folder.join(&name);
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && !skipped(&name) => folders.push(relative),
                Ok(kind) if kind.is_file() && is_project_text(&relative) => {
                    files.push(relative)
                }
                _ => {}
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

fn is_project_text(path: &Path) -> bool {
    let extension = path.extension().and_then(|ext| ext.to_str());
    matches!(extension, Some("sql" | "yml" | "yaml"))
        && path != Path::new("dbt_project.yml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_saved_with_a_byte_order_mark_or_mixed_line_endings_is_not_unsaved() {
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-saved-text-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        let saved = "\u{feff}version: 2\r\nmodels:\n  - name: a\r\n";
        std::fs::write(root.join("models/a.yml"), saved).unwrap();
        std::fs::write(root.join("models/b.yml"), "version: 2\n").unwrap();
        let screens = vec![
            ScreenText {
                path: "models/a.yml".into(),
                version: Some(3),
                text: "version: 2\nmodels:\n  - name: a\n".to_string(),
            },
            ScreenText {
                path: "models/b.yml".into(),
                version: Some(4),
                text: "version: 2\nmodels:\n".to_string(),
            },
        ];
        let files = EditorFiles::new(&root, screens, None);
        assert_eq!(files.gather_unsaved(), [PathBuf::from("models/b.yml")]);
        // What the change reads is what the project was read from.
        assert_eq!(files.read_file(Path::new("models/a.yml")).unwrap(), saved);
        let _ = std::fs::remove_dir_all(&root);
    }
}
