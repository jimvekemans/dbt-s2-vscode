//! A file written whole or not at all: the text goes to a temporary file in the folder
//! of the target, and the temporary file takes the target's place with one rename. A
//! write that fails, or a run that is stopped, leaves the old file as it was.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static WRITES: AtomicU64 = AtomicU64::new(0);

/// `text` as the whole content of `path`, which is made when missing. A file there keeps
/// its permissions; a link there is written through, not replaced. The temporary file is
/// removed when anything fails.
pub fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let target = follow_link(path);
    let name = target.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "it names no file")
    })?;
    let folder = target
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = folder.join(format!(
        ".{}.dbt-s2-{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        WRITES.fetch_add(1, Ordering::Relaxed)
    ));
    let written = write_then_replace(&temporary, &target, text);
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

fn write_then_replace(
    temporary: &Path,
    target: &Path,
    text: &str,
) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temporary)?;
    file.write_all(text.as_bytes())?;
    if let Ok(existing) = std::fs::metadata(target)
        && existing.is_file()
    {
        file.set_permissions(existing.permissions())?;
    }
    file.sync_all()?;
    drop(file);
    std::fs::rename(temporary, target)
}

/// What a link at `path` leads to, when it leads anywhere.
fn follow_link(path: &Path) -> PathBuf {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_symlink() => {
            std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        }
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir()
            .join(format!("dbt-s2-atomic-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        found.sort();
        found
    }

    #[test]
    fn a_file_is_made_or_replaced_whole_and_no_temporary_file_stays() {
        let folder = scratch("whole");
        let file = folder.join("a.sql");
        write_atomically(&file, "select 1\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "select 1\n");
        write_atomically(&file, "select 2\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "select 2\n");
        assert_eq!(names(&folder), ["a.sql"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_keeps_its_permissions_and_a_link_is_written_through() {
        use std::os::unix::fs::PermissionsExt;
        let folder = scratch("kept");
        let file = folder.join("run.sql");
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640))
            .unwrap();
        write_atomically(&file, "new").unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        let link = folder.join("link.sql");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        write_atomically(&link, "through").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "through");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file_and_no_temporary_file() {
        let folder = scratch("fails");
        // Nothing can be put in place of a folder.
        std::fs::create_dir_all(folder.join("models/a.sql")).unwrap();
        assert!(write_atomically(&folder.join("models/a.sql"), "x").is_err());
        assert_eq!(names(&folder.join("models")), ["a.sql"]);
        // A folder that is not there.
        assert!(write_atomically(&folder.join("missing/a.sql"), "x").is_err());
        assert_eq!(names(&folder), ["models"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_in_a_folder_that_takes_no_new_file_is_not_touched() {
        use std::os::unix::fs::PermissionsExt;
        let folder = scratch("closed");
        let file = folder.join("a.sql");
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555))
            .unwrap();
        let writable_anyway = std::fs::write(folder.join("probe"), "").is_ok();
        let written = write_atomically(&file, "new");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755))
            .unwrap();
        if !writable_anyway {
            assert!(written.is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
