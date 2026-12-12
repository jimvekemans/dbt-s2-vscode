//! `file://` URIs to paths and back, as VS Code writes them.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The most text read from a repository file on a request's say or while walking a
/// folder: more is not a source file.
pub const LARGEST_TEXT: u64 = 4 << 20;

/// The text of a regular file of at most `limit` bytes. A link is followed to what it
/// leads to; a device, a pipe, a folder, a larger file or text that is not UTF-8 is none,
/// and no more than `limit + 1` bytes are ever read.
pub fn read_text_within(path: &Path, limit: u64) -> Option<String> {
    let bytes = read_start_of(path, limit.saturating_add(1))?;
    match bytes.len() as u64 > limit {
        true => None,
        false => String::from_utf8(bytes).ok(),
    }
}

/// The first `limit` bytes of a regular file, as text (what is cut or not UTF-8 is lost).
pub fn read_text_prefix(path: &Path, limit: u64) -> Option<String> {
    let bytes = read_start_of(path, limit)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Up to `limit` bytes of a regular file: it is asked what it is before it is opened (a
/// pipe would block the open) and again on the open handle.
fn read_start_of(path: &Path, limit: u64) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Whether a path from a request names a place under the project folder by itself: no
/// root, no drive and no `..`.
pub fn is_below_project(path: &Path) -> bool {
    path.components().next().is_some()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// The text of a project-relative file, when the file is inside the project (a link
/// that leads out of it is not followed) and is no larger than [`LARGEST_TEXT`].
pub fn read_project_text(root: &Path, relative: &Path) -> Option<String> {
    if !is_below_project(relative) {
        return None;
    }
    let inside = root.canonicalize().ok()?;
    let file = root.join(relative).canonicalize().ok()?;
    match file.starts_with(&inside) {
        true => read_text_within(&file, LARGEST_TEXT),
        false => None,
    }
}

/// Percent-decodes; `None` for anything but a `file://` URI.
pub fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.split(['?', '#']).next()?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut input = path.bytes();
    while let Some(byte) = input.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let high = input.next()?;
        let low = input.next()?;
        let hex = [high, low];
        let digits = std::str::from_utf8(&hex).ok()?;
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

/// Percent-encodes everything outside the characters VS Code leaves as they are.
pub fn uri_from_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut uri = String::from("file://");
    for byte in text.bytes() {
        let keep = byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte);
        match keep {
            true => uri.push(byte as char),
            false => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

/// Paths in text shown to the user: project-relative under `root`, `~/...` under
/// `home`; `root` itself by its folder name.
pub fn shorten_paths(text: &str, root: &Path, home: Option<&Path>) -> String {
    let under = |folder: &Path| format!("{}/", folder.display());
    let name = root
        .file_name()
        .map_or(String::new(), |name| name.to_string_lossy().to_string());
    let text = text
        .replace(&under(root), "")
        .replace(&root.display().to_string(), &name);
    match home {
        Some(home) => text.replace(&under(home), "~/"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_shortened_to_the_project_then_home() {
        let root = Path::new("/home/me/shop");
        let home = Some(Path::new("/home/me"));
        let text = "/home/me/shop/models/a.sql and /home/me/.dbt/profiles.yml";
        assert_eq!(
            shorten_paths(text, root, home),
            "models/a.sql and ~/.dbt/profiles.yml"
        );
        let text = "dbt could not compile /home/me/shop: oops";
        assert_eq!(
            shorten_paths(text, root, home),
            "dbt could not compile shop: oops"
        );
    }

    #[test]
    fn uri_round_trips_spaces_and_unicode() {
        let path = Path::new("/home/me/my project/modèles/a.sql");
        let uri = uri_from_path(path);
        assert_eq!(uri, "file:///home/me/my%20project/mod%C3%A8les/a.sql");
        assert_eq!(path_from_uri(&uri).as_deref(), Some(path));
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir()
            .join(format!("s2-lsp-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_file_larger_than_the_limit_is_not_read_to_its_end() {
        let folder = scratch("large");
        let file = folder.join("big.yml");
        let handle = std::fs::File::create(&file).unwrap();
        handle.set_len(8 << 20).unwrap();
        assert_eq!(read_text_within(&file, 1024), None);
        std::fs::write(folder.join("small.yml"), "a: 1\n").unwrap();
        assert_eq!(
            read_text_within(&folder.join("small.yml"), 1024).as_deref(),
            Some("a: 1\n")
        );
        let prefix = read_text_prefix(&file, 16).unwrap();
        assert_eq!(prefix.len(), 16);
        assert_eq!(
            read_text_prefix(&folder.join("small.yml"), 3).as_deref(),
            Some("a: ")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_device_or_a_pipe_is_not_read() {
        let folder = scratch("device");
        std::os::unix::fs::symlink("/dev/zero", folder.join("zero.yml")).unwrap();
        assert_eq!(read_text_within(&folder.join("zero.yml"), 1 << 20), None);
        assert_eq!(read_text_prefix(&folder.join("zero.yml"), 1 << 20), None);
        assert_eq!(read_project_text(&folder, Path::new("zero.yml")), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_project_file_that_is_a_link_to_a_file_outside_the_project_is_not_read() {
        let outside = scratch("outside");
        std::fs::write(outside.join("secret.yml"), "token: x\n").unwrap();
        let project = scratch("inside");
        std::fs::create_dir_all(project.join("models")).unwrap();
        std::fs::write(project.join("models/own.yml"), "a: 1\n").unwrap();
        std::os::unix::fs::symlink(
            outside.join("secret.yml"),
            project.join("models/link.yml"),
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside, project.join("elsewhere")).unwrap();
        let read = |name: &str| read_project_text(&project, Path::new(name));
        assert_eq!(read("models/own.yml").as_deref(), Some("a: 1\n"));
        assert_eq!(read("models/link.yml"), None);
        assert_eq!(read("elsewhere/secret.yml"), None);
        assert_eq!(read("models/missing.yml"), None);
    }

    #[test]
    fn a_request_path_is_below_the_project_only_without_a_root_or_parent_part() {
        for path in ["models/a.sql", "a.sql", "./models/a.sql", "my model/a.sql"] {
            assert!(is_below_project(Path::new(path)), "{path}");
        }
        for path in ["/etc/passwd", "../a.sql", "macros/../../x.sql", "a/..", ""] {
            assert!(!is_below_project(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn non_file_uris_have_no_path() {
        assert_eq!(path_from_uri("untitled:Untitled-1"), None);
    }
}
