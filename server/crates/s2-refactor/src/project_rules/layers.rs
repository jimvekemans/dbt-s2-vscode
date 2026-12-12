//! What `extends:` brings in, as places: each preset and each file it names is read as
//! the project file is, and the layers are laid over each other, the first entry's
//! first, so that a later entry (and then the file that extends) wins.

use std::path::{Path, PathBuf};

use super::extends::{
    ExtendsError, ExtendsLayer, ExtendsOrigin, LayerSource, ResolvedExtends,
    find_repository_boundary, resolve_extends,
};
use super::model::{Place, PlaceKind, PlaceRules};
use crate::style::{plain_line, read_extended_text};

/// The folder that relative entries of `extends:` are read from, and the repository
/// that none of them may leave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendsRoot {
    pub dir: PathBuf,
    pub boundary: PathBuf,
}

impl ExtendsRoot {
    /// The project's folder, inside the repository that holds it: the nearest folder
    /// above it that has a `.git`, else the project's own folder.
    pub fn of_project(dir: &Path) -> ExtendsRoot {
        ExtendsRoot {
            dir: dir.to_path_buf(),
            boundary: find_repository_boundary(dir),
        }
    }
}

/// The layers of one `extends:` as one place, and what went wrong with each entry.
pub(crate) struct LayersRead {
    /// What the layers name together: the kind is not the scope's yet.
    pub rules: PlaceRules,
    /// The position of the entry in the list that was written, and the problem.
    pub problems: Vec<(usize, String)>,
}

/// Reads the entries of an `extends:`. Without a `root`, only the presets are read: a
/// file has no folder to be read from.
pub(crate) fn read_layers(
    entries: &[String],
    root: Option<&ExtendsRoot>,
    origin: ExtendsOrigin,
) -> LayersRead {
    let resolved = match root {
        Some(root) => resolve_extends(entries, &root.dir, &root.boundary, origin),
        None => resolve_presets_only(entries),
    };
    let mut rules = PlaceRules::of(PlaceKind::BuiltIn);
    let mut problems: Vec<(usize, String)> = resolved
        .problems
        .iter()
        .map(|problem| {
            let error = problem.error.to_string();
            let via = problem
                .entry
                .rsplit_once(" > ")
                .map(|(through, _)| through.to_string());
            (
                problem.at,
                crate::style::extends_problem_text(&error, via.as_deref()),
            )
        })
        .collect();
    let mut number = 0u8;
    for layer in resolved.layers {
        let read = match layer.source {
            LayerSource::Preset(preset) => preset.rules(),
            LayerSource::File { text, .. } => {
                number = number.saturating_add(1);
                read_extended_text(&text, number, &layer.label)
            }
        };
        let (mut read, listed) = take_problems(read);
        problems.extend(listed.into_iter().map(|text| (layer.at, text)));
        read.extended.push(layer.label.clone());
        rules = read.over(rules);
    }
    rules.watched_files = unique(resolved.watched_files);
    LayersRead { rules, problems }
}

/// The presets of the entries; a path has no folder to be read from.
fn resolve_presets_only(entries: &[String]) -> ResolvedExtends {
    let mut resolved = ResolvedExtends::default();
    for (at, entry) in entries.iter().enumerate() {
        match super::presets::PresetName::parse(entry) {
            Some(preset) => resolved.layers.push(ExtendsLayer {
                source: LayerSource::Preset(preset),
                at,
                label: preset.id().to_string(),
            }),
            None => resolved.problems.push(super::extends::ExtendsProblem {
                entry: plain_line(entry),
                at,
                error: ExtendsError::Unreadable {
                    entry: plain_line(entry),
                    reason: "there is no folder to read it from".to_string(),
                },
            }),
        }
    }
    resolved
}

/// The problems of what a layer names, as texts that say the line of the file they
/// are in; the layer keeps no problem of its own.
fn take_problems(mut layer: PlaceRules) -> (PlaceRules, Vec<String>) {
    let texts = layer
        .problems
        .drain(..)
        .map(|problem| match problem.place {
            Place::Extended { line, .. } => {
                format!("{} (line {line} of that file)", problem.message)
            }
            _ => problem.message,
        })
        .collect();
    (layer, texts)
}

fn unique(files: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen: Vec<PathBuf> = Vec::new();
    for file in files {
        if !seen.contains(&file) {
            seen.push(file);
        }
    }
    seen
}
