//! `file://` URIs to paths and back, as VS Code writes them.

use std::path::{Path, PathBuf};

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

    #[test]
    fn non_file_uris_have_no_path() {
        assert_eq!(path_from_uri("untitled:Untitled-1"), None);
    }
}
