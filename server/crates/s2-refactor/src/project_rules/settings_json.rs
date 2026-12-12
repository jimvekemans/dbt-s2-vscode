//! `.vscode/settings.json` for the command line: found in the project or above it, read
//! as VS Code reads it (comments, trailing commas), and only the six settings kept.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json};

use super::extends::{NotReadBecause, find_repository_boundary, read_file_inside};
use super::settings::select_rule_settings;

/// A settings file of a project is a few lines; one of this size or more is not read.
const MAX_SETTINGS_BYTES: usize = 2 << 20;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SettingsFileError {
    #[error("cannot read {path}: {reason}")]
    Unreadable { path: PathBuf, reason: String },
    #[error("cannot read {path}, line {line}, column {column}: {reason}")]
    NotJson {
        path: PathBuf,
        line: usize,
        column: usize,
        reason: String,
    },
    #[error("cannot read {path}: it holds no object of settings")]
    NotAnObject { path: PathBuf },
}

/// `<project>/.vscode/settings.json`, else the first `.vscode/settings.json` in a folder
/// above, up to and including the folder that holds `.git`. Without a repository above,
/// only the project's own.
pub fn find_settings_json(project_dir: &Path) -> Option<PathBuf> {
    gather_folders_up_to_the_repository(project_dir)
        .into_iter()
        .map(|folder| folder.join(".vscode").join("settings.json"))
        .find(|candidate| candidate.is_file())
}

fn gather_folders_up_to_the_repository(project_dir: &Path) -> Vec<PathBuf> {
    let start = project_dir
        .canonicalize()
        .unwrap_or_else(|_| project_dir.to_path_buf());
    let mut folders = Vec::new();
    for folder in start.ancestors() {
        folders.push(folder.to_path_buf());
        if folder.join(".git").exists() {
            return folders;
        }
    }
    vec![start]
}

/// The six settings the file holds, and nothing else of it.
pub fn read_settings_json(path: &Path) -> Result<Map<String, Json>, SettingsFileError> {
    let unreadable = |reason: String| SettingsFileError::Unreadable {
        path: path.to_path_buf(),
        reason,
    };
    // The file is read as `extends:` reads a file: with its links followed, it must be
    // inside the repository of the folder that holds `.vscode`.
    let folder = path
        .parent()
        .and_then(Path::parent)
        .or(path.parent())
        .unwrap_or(path);
    let name = path.strip_prefix(folder).unwrap_or(path);
    let text = read_file_inside(
        &find_repository_boundary(folder),
        folder,
        name,
        MAX_SETTINGS_BYTES,
    )
    .map_err(|why| {
        match why {
        NotReadBecause::Leaves => unreadable(
            "it leaves the repository (it is, or lies in, a link to a place outside it)"
                .to_string(),
        ),
        NotReadBecause::TooBig(_) => {
            unreadable(format!("it is bigger than {} MB", MAX_SETTINGS_BYTES >> 20))
        }
        NotReadBecause::Unreadable(reason) => unreadable(reason),
    }
    })?;
    // VS Code reads a file that begins with a byte order mark, as other tools write it.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    match serde_json::from_str::<Json>(&strip_comments_and_trailing_commas(text)) {
        Ok(Json::Object(all)) => Ok(select_rule_settings(&all)),
        Ok(_) => Err(SettingsFileError::NotAnObject {
            path: path.to_path_buf(),
        }),
        Err(error) => Err(SettingsFileError::NotJson {
            path: path.to_path_buf(),
            line: error.line(),
            column: error.column(),
            reason: describe_json_error(&error),
        }),
    }
}

/// serde_json's reason without its own "at line … column …".
fn describe_json_error(error: &serde_json::Error) -> String {
    let text = error.to_string();
    match text.rfind(" at line ") {
        Some(at) => text[..at].to_string(),
        None => text,
    }
}

/// The text with each comment blanked (line breaks kept, so that lines still count)
/// and each comma before a closing `}` or `]` blanked: JSON as VS Code reads it.
pub(crate) fn strip_comments_and_trailing_commas(text: &str) -> String {
    let blanked = blank_comments(text);
    blank_trailing_commas(&blanked)
}

fn blank_comments(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    let mut in_text = false;
    while at < characters.len() {
        let character = characters[at];
        let next = characters.get(at + 1).copied();
        match (in_text, character, next) {
            (true, '\\', Some(escaped)) => {
                out.push(character);
                out.push(escaped);
                at += 2;
                continue;
            }
            (_, '"', _) => in_text = !in_text,
            (false, '/', Some('/')) => {
                while at < characters.len() && characters[at] != '\n' {
                    out.push(' ');
                    at += 1;
                }
                continue;
            }
            (false, '/', Some('*')) => {
                let end = find_block_end(&characters, at + 2);
                for skipped in &characters[at..end] {
                    out.push(if *skipped == '\n' { '\n' } else { ' ' });
                }
                at = end;
                continue;
            }
            _ => {}
        }
        out.push(character);
        at += 1;
    }
    out
}

/// Just past the `*/` that closes a block comment, or the end of the text.
fn find_block_end(characters: &[char], from: usize) -> usize {
    (from..characters.len().saturating_sub(1))
        .find(|at| characters[*at] == '*' && characters[*at + 1] == '/')
        .map_or(characters.len(), |at| at + 2)
}

fn blank_trailing_commas(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_text = false;
    let mut at = 0;
    while at < characters.len() {
        let character = characters[at];
        match (in_text, character) {
            (true, '\\') => {
                out.push(character);
                if let Some(escaped) = characters.get(at + 1) {
                    out.push(*escaped);
                }
                at += 2;
                continue;
            }
            (_, '"') => in_text = !in_text,
            (false, ',') => {
                let closes = characters[at + 1..]
                    .iter()
                    .find(|after| !after.is_whitespace())
                    .is_some_and(|after| matches!(after, '}' | ']'));
                if closes {
                    out.push(' ');
                    at += 1;
                    continue;
                }
            }
            _ => {}
        }
        out.push(character);
        at += 1;
    }
    out
}
