//! `extends:` of the project file: the presets and the relative YAML files whose rules a
//! file inherits. Bounded: relative paths only, inside the repository, at most
//! [`MOST_DEPTH`] files deep and [`MOST_FILES`] files in all, no cycle, and each file no
//! bigger or deeper than the project file may be. The file named by an entry is not
//! opened before its path, with every symbolic link followed part by part, is known to
//! lie inside the repository.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use dbt_yaml::Value;
use dbt_yaml::mapping::DuplicateKey;

use super::model::ProjectFileName;
use super::presets::PresetName;
use crate::style::{MAX_FILE_BYTES, is_too_big_or_deep, plain_line};

/// How many files may extend each other in a chain.
pub const MOST_DEPTH: usize = 8;
/// How many files one `extends:` may read in all.
pub const MOST_FILES: usize = 16;
/// How many entries one `extends:` may list.
pub const MOST_ENTRIES: usize = 32;
/// How many symbolic links one path may go through.
const MOST_LINKS: usize = 32;
/// How many parts one path may be walked through, those that links bring included.
const MOST_PARTS: usize = 4096;

/// Whose `extends:` it is: the project file may name presets and relative paths; the
/// user's settings may also name an absolute path on the developer's own machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtendsOrigin {
    ProjectFile,
    UserSettings,
}

/// Why an entry of `extends:` is not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExtendsError {
    #[error("`{entry}` is no preset, and a file must end in `.yml` or `.yaml`")]
    UnknownEntry { entry: String },
    #[error(
        "`{entry}` is an absolute path, a `~` path or a URL: `extends` reads a preset, or a relative path inside the repository"
    )]
    AbsolutePath { entry: String },
    #[error("`{entry}` leaves the repository")]
    LeavesRepository { entry: String },
    #[error("`{entry}` extends itself, through `{through}`")]
    Cycle { entry: String, through: String },
    #[error("`extends:` goes more than {MOST_DEPTH} files deep at `{entry}`", MOST_DEPTH = MOST_DEPTH)]
    TooDeep { entry: String },
    #[error("`extends:` reads more than {MOST_FILES} files, so `{entry}` is not read", MOST_FILES = MOST_FILES)]
    TooManyFiles { entry: String },
    #[error("`extends:` lists more than {MOST_ENTRIES} entries, so {entry} are not read", MOST_ENTRIES = MOST_ENTRIES)]
    TooManyEntries { entry: String },
    #[error("`{entry}` cannot be read: {reason}")]
    Unreadable { entry: String, reason: String },
}

/// An entry that was not read, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendsProblem {
    /// The entry of the list the project wrote, then each entry it led to: `./a.yml > ../b.yml`.
    pub entry: String,
    /// The position in the list the project wrote of the entry that led here.
    pub at: usize,
    pub error: ExtendsError,
}

/// What one entry gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerSource {
    Preset(PresetName),
    File { path: PathBuf, text: String },
}

/// One layer of the chain: what it is, and the entry that led to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendsLayer {
    pub source: LayerSource,
    /// The position in the list the project wrote of the entry that led here.
    pub at: usize,
    /// The preset's name or the path as written.
    pub label: String,
}

/// The layers `extends:` gives, the least specific first (the first entry's own
/// `extends:` before it), and what went wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedExtends {
    pub layers: Vec<ExtendsLayer>,
    pub problems: Vec<ExtendsProblem>,
    /// Every file that was read or looked for: a change to one reloads the rules.
    pub watched_files: Vec<PathBuf>,
}

/// The repository a project lies in: the nearest folder above it (or it) that holds
/// `.git`, else the project's own folder.
pub fn find_repository_boundary(project_dir: &Path) -> PathBuf {
    let start = canonical(project_dir);
    start
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .map_or(start.clone(), Path::to_path_buf)
}

/// The layers of `entries`, written in a file in `base_dir`, none of them outside
/// `boundary`.
pub fn resolve_extends(
    entries: &[String],
    base_dir: &Path,
    boundary: &Path,
    origin: ExtendsOrigin,
) -> ResolvedExtends {
    let boundary = canonical(boundary);
    let mut walk = Walk {
        out: ResolvedExtends::default(),
        files_read: 0,
        stack: Vec::new(),
    };
    let start = Step {
        base_dir: canonical(base_dir),
        boundary,
        origin,
        depth: 1,
    };
    for (at, entry) in entries.iter().take(MOST_ENTRIES).enumerate() {
        walk.follow(entry, &start, at, "");
    }
    if entries.len() > MOST_ENTRIES {
        let entry = format!("the entries after the first {MOST_ENTRIES}");
        walk.out.problems.push(ExtendsProblem {
            entry: entry.clone(),
            at: MOST_ENTRIES,
            error: ExtendsError::TooManyEntries { entry },
        });
    }
    walk.out
}

/// Where an entry is read from, and what it may name there.
struct Step {
    base_dir: PathBuf,
    boundary: PathBuf,
    origin: ExtendsOrigin,
    depth: usize,
}

struct Walk {
    out: ResolvedExtends,
    files_read: usize,
    /// The files whose `extends:` is being read, the outermost first.
    stack: Vec<PathBuf>,
}

impl Walk {
    /// `entry` is as the file wrote it: it names the file that is read. What is shown of
    /// it is one plain line.
    fn follow(&mut self, entry: &str, step: &Step, at: usize, via: &str) {
        let shown = plain_line(entry);
        let chain = match via.is_empty() {
            true => shown,
            false => format!("{via} > {shown}"),
        };
        if let Err(error) = self.read_entry(entry, step, at, &chain) {
            self.out.problems.push(ExtendsProblem {
                entry: chain,
                at,
                error,
            });
        }
    }

    fn read_entry(
        &mut self,
        entry: &str,
        step: &Step,
        at: usize,
        chain: &str,
    ) -> Result<(), ExtendsError> {
        let named = entry.trim();
        // The text is read from a file of the repository: what is shown is one plain line.
        let shown = || plain_line(named);
        if let Some(preset) = PresetName::parse(named) {
            self.out.layers.push(ExtendsLayer {
                source: LayerSource::Preset(preset),
                at,
                label: preset.id().to_string(),
            });
            return Ok(());
        }
        let lower = named.to_ascii_lowercase();
        if !(lower.ends_with(".yml") || lower.ends_with(".yaml")) {
            return Err(ExtendsError::UnknownEntry { entry: shown() });
        }
        let is_absolute = Path::new(named).is_absolute()
            || named.starts_with(['/', '\\', '~'])
            || named.contains("://")
            || matches!(
                Path::new(named).components().next(),
                Some(Component::Prefix(_))
            );
        let may_be_absolute = step.origin == ExtendsOrigin::UserSettings
            && Path::new(named).is_absolute();
        if is_absolute && !may_be_absolute {
            return Err(ExtendsError::AbsolutePath { entry: shown() });
        }
        if step.depth > MOST_DEPTH {
            return Err(ExtendsError::TooDeep { entry: shown() });
        }
        if self.files_read >= MOST_FILES {
            return Err(ExtendsError::TooManyFiles { entry: shown() });
        }
        let path = match may_be_absolute {
            true => canonical(Path::new(named)),
            false => resolve_within(&step.boundary, &step.base_dir, Path::new(named))
                .map_err(|walk| match walk {
                Resolved::Leaves => ExtendsError::LeavesRepository { entry: shown() },
                Resolved::TooManyLinks => ExtendsError::Unreadable {
                    entry: shown(),
                    reason: "it goes through too many symbolic links".to_string(),
                },
                Resolved::TooLong => ExtendsError::Unreadable {
                    entry: shown(),
                    reason: "its path is too long".to_string(),
                },
            })?,
        };
        // The place as it is written is watched too: a link that is moved to another
        // file changes what the entry reads though the file it pointed to is as it was.
        let written: PathBuf = step.base_dir.join(named).components().collect();
        let has_no_parent = !written
            .components()
            .any(|part| part == Component::ParentDir);
        if !may_be_absolute && has_no_parent && written != path {
            self.out.watched_files.push(written);
        }
        self.out.watched_files.push(path.clone());
        if let Some(first) = self.stack.iter().position(|open| *open == path) {
            let through = self.stack.get(first).map_or(shown(), |file| {
                file.file_name()
                    .map_or(shown(), |name| plain_line(&name.to_string_lossy()))
            });
            return Err(ExtendsError::Cycle {
                entry: shown(),
                through,
            });
        }
        let inside = path.starts_with(&step.boundary);
        let text = read_bounded(&path, MAX_FILE_BYTES).map_err(|why| {
            ExtendsError::Unreadable {
                entry: shown(),
                reason: why.describe(MAX_FILE_BYTES),
            }
        })?;
        // The place is asked again after the read: a folder swapped for a link since
        // the walk shows now, and the text is not used.
        if inside && !canonical(&path).starts_with(&step.boundary) {
            return Err(ExtendsError::LeavesRepository { entry: shown() });
        }
        self.files_read += 1;
        let nested = Step {
            base_dir: path
                .parent()
                .map_or(step.base_dir.clone(), Path::to_path_buf),
            // A file outside the repository (a user's own) extends inside its own folder.
            boundary: match inside {
                true => step.boundary.clone(),
                false => path
                    .parent()
                    .map_or(step.boundary.clone(), Path::to_path_buf),
            },
            origin: ExtendsOrigin::ProjectFile,
            depth: step.depth + 1,
        };
        self.stack.push(path.clone());
        for next in extends_of(&text) {
            self.follow(&next, &nested, at, chain);
        }
        self.stack.pop();
        self.out.layers.push(ExtendsLayer {
            source: LayerSource::File { path, text },
            at,
            label: shown(),
        });
        Ok(())
    }
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Why a walk through a path stopped.
pub(super) enum Resolved {
    Leaves,
    TooManyLinks,
    TooLong,
}

/// The place `relative` names from `start`, with each symbolic link on the way followed
/// where it is met: the walk looks at one part at a time and only asks what a part is,
/// and the place must lie inside `boundary`. A part that is not there is taken as it is.
pub(super) fn resolve_within(
    boundary: &Path,
    start: &Path,
    relative: &Path,
) -> Result<PathBuf, Resolved> {
    let mut current = start.to_path_buf();
    let mut pending: VecDeque<OsString> = VecDeque::new();
    let mut links = 0;
    let mut parts = 0;
    let push_front_parts = |pending: &mut VecDeque<OsString>, path: &Path| {
        for part in path.components().rev() {
            pending.push_front(part.as_os_str().to_os_string());
        }
    };
    push_front_parts(&mut pending, relative);
    while let Some(part) = pending.pop_front() {
        parts += 1;
        if parts > MOST_PARTS {
            return Err(Resolved::TooLong);
        }
        match Path::new(&part).components().next() {
            Some(Component::CurDir) | None => {}
            Some(Component::ParentDir) => {
                if !current.pop() {
                    return Err(Resolved::Leaves);
                }
            }
            Some(Component::RootDir) | Some(Component::Prefix(_)) => {
                current = PathBuf::from(&part);
            }
            Some(Component::Normal(name)) => {
                let next = current.join(name);
                let is_link = std::fs::symlink_metadata(&next)
                    .is_ok_and(|found| found.file_type().is_symlink());
                if !is_link {
                    current = next;
                    continue;
                }
                links += 1;
                if links > MOST_LINKS {
                    return Err(Resolved::TooManyLinks);
                }
                let Ok(target) = std::fs::read_link(&next) else {
                    return Err(Resolved::Leaves);
                };
                push_front_parts(&mut pending, &target);
            }
        }
    }
    match current.starts_with(boundary) {
        true => Ok(current),
        false => Err(Resolved::Leaves),
    }
}

/// The text of the file, when it is a regular file of text of no more than `limit`
/// bytes. The size is bounded by what is read from the file that is open, not by what the
/// folder says of it: a file that grows, or one that says nothing of its size, cannot
/// make the read longer.
pub(super) fn read_bounded(path: &Path, limit: usize) -> Result<String, Unread> {
    let describe = |error: std::io::Error| {
        Unread::Because(match error.kind() {
            std::io::ErrorKind::NotFound => "there is no such file".to_string(),
            std::io::ErrorKind::PermissionDenied => {
                "it is not allowed to be read".to_string()
            }
            _ => "it cannot be read".to_string(),
        })
    };
    let not_a_file = || Unread::Because("it is not a file".to_string());
    // Only a file of the disk is opened (opening a pipe waits for whoever writes to it),
    // and the file that was opened is looked at again.
    let found = std::fs::metadata(path).map_err(describe)?;
    if !found.is_file() {
        return Err(not_a_file());
    }
    let file = std::fs::File::open(path).map_err(describe)?;
    if !file.metadata().map_err(describe)?.is_file() {
        return Err(not_a_file());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(describe)?;
    if bytes.len() > limit {
        return Err(Unread::TooBig);
    }
    String::from_utf8(bytes)
        .map_err(|_| Unread::Because("it is not UTF-8 text".to_string()))
}

/// Why the text of a file is not read.
pub(super) enum Unread {
    TooBig,
    Because(String),
}

impl Unread {
    fn describe(&self, limit: usize) -> String {
        match self {
            Unread::TooBig => format!("it is bigger than {} KB", limit / 1024),
            Unread::Because(reason) => reason.clone(),
        }
    }
}

/// Why a file of the project is not read.
pub(super) enum NotReadBecause {
    /// With its links followed, it is not inside the repository.
    Leaves,
    /// The file, as its links lead to it, is bigger than may be read.
    TooBig(PathBuf),
    Unreadable(String),
}

/// The text of the file `relative` in `dir`, which is read only when the file it is, with
/// each link on the way followed, lies inside `boundary`, and bounded to `limit` bytes.
/// After the read the place is asked again: a folder swapped for a link in between
/// is found out, though the text of the file read is not unread.
pub(super) fn read_file_inside(
    boundary: &Path,
    dir: &Path,
    relative: &Path,
    limit: usize,
) -> Result<String, NotReadBecause> {
    let boundary = canonical(boundary);
    let path = match resolve_within(&boundary, &canonical(dir), relative) {
        Ok(path) => path,
        Err(Resolved::Leaves) => return Err(NotReadBecause::Leaves),
        Err(Resolved::TooManyLinks) => {
            return Err(NotReadBecause::Unreadable(
                "it goes through too many symbolic links".to_string(),
            ));
        }
        Err(Resolved::TooLong) => {
            return Err(NotReadBecause::Unreadable(
                "its path is too long".to_string(),
            ));
        }
    };
    let text = read_bounded(&path, limit).map_err(|why| match why {
        Unread::TooBig => NotReadBecause::TooBig(path.clone()),
        Unread::Because(reason) => NotReadBecause::Unreadable(reason),
    })?;
    match canonical(&path).starts_with(&boundary) {
        true => Ok(text),
        false => Err(NotReadBecause::Leaves),
    }
}

/// The entries of the `extends:` of a file's text; none when the text cannot be read as
/// a project file (the file's own reading says why).
fn extends_of(text: &str) -> Vec<String> {
    if is_too_big_or_deep(ProjectFileName::DbtS2Yml, text) {
        return Vec::new();
    }
    let yaml = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(Value::Mapping(top, _)) =
        Value::from_str(yaml, |_, _: &Value, _: &Value| DuplicateKey::Ignore)
    else {
        return Vec::new();
    };
    let listed = top
        .iter()
        .find(|(key, _)| matches!(key, Value::String(name, _) if name == "extends"));
    match listed.map(|(_, value)| value) {
        Some(Value::String(entry, _)) => vec![entry.clone()],
        Some(Value::Sequence(items, _)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(entry, _) => Some(entry.clone()),
                _ => None,
            })
            .take(MOST_ENTRIES)
            .collect(),
        _ => Vec::new(),
    }
}
