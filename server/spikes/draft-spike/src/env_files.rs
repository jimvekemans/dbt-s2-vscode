//! Copied from `bins/dbt-s2/src/env_files.rs` (tests left out): the `.env` files the
//! editor reads, read the way `dbt-s2 --project` reads them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Env = BTreeMap<String, String>;

/// Where a variable's value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// As the file was named: relative to the current folder, or absolute.
    File(PathBuf),
}

/// Files to read for a project, in reading order, without duplicates: `.env` and
/// `.devcontainer/.env` of the current folder, then of the project, then `extra`
/// (relative to the current folder).
pub fn gather_env_file_candidates(
    current_dir: &Path,
    project_dir: &Path,
    extra: Option<&Path>,
) -> Vec<PathBuf> {
    let same = current_dir == project_dir
        || matches!(
            (current_dir.canonicalize(), project_dir.canonicalize()),
            (Ok(current), Ok(project)) if current == project
        );
    let dirs: Vec<&Path> = match same {
        true => vec![current_dir],
        false => vec![current_dir, project_dir],
    };
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        files.push(dir.join(".env"));
        files.push(dir.join(".devcontainer/.env"));
    }
    if let Some(extra) = extra.filter(|extra| !extra.as_os_str().is_empty()) {
        files.push(current_dir.join(extra));
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for file in files {
        let file = PathBuf::from(file.to_string_lossy().trim_start_matches("./"));
        if !unique.contains(&file) {
            unique.push(file);
        }
    }
    unique
}

/// The variables the files set over `shell`, each with its origin; a file that
/// cannot be read is skipped. Each file's `${NAME}` sees the shell and earlier files.
pub fn read_env_files(
    files: &[PathBuf],
    shell: &Env,
) -> BTreeMap<String, (String, Origin)> {
    let mut so_far = shell.clone();
    let mut from_files: BTreeMap<String, (String, Origin)> = BTreeMap::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let parsed = parse_dot_env(&text, &so_far);
        for (key, value) in parsed {
            so_far.insert(key.clone(), value.clone());
            from_files.insert(key, (value, Origin::File(file.clone())));
        }
    }
    from_files
}

/// A `.env` file. Later lines win; `${NAME}` expands from earlier lines, then `base`.
pub fn parse_dot_env(text: &str, base: &Env) -> Env {
    let mut out = Env::new();
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut index = 0;
    while index < lines.len() {
        let mut line = lines[index].trim();
        index += 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(exported) = line.strip_prefix("export ") {
            line = exported.trim_start();
        }
        let Some(equals) = line.find('=').filter(|equals| *equals > 0) else {
            continue;
        };
        let key = line[..equals].trim();
        if !is_key(key) {
            continue;
        }
        let rest = line[equals + 1..].trim_start();
        let value = match rest.chars().next() {
            Some(quote @ ('"' | '\'' | '`')) => {
                let mut body = rest[1..].to_string();
                let mut close = find_close(&body, quote);
                while close.is_none() && index < lines.len() {
                    body.push('\n');
                    body.push_str(lines[index]);
                    index += 1;
                    close = find_close(&body, quote);
                }
                let value = match close {
                    Some(close) => body[..close].to_string(),
                    None => body,
                };
                match quote {
                    '"' => unescape_double_quoted(&value, &out, base),
                    _ => value,
                }
            }
            _ => {
                let before_comment = match find_comment(rest) {
                    Some(hash) => &rest[..hash],
                    None => rest,
                };
                expand(before_comment.trim(), &out, base)
            }
        };
        out.insert(key.to_string(), value);
    }
    out
}

/// `[A-Za-z_][A-Za-z0-9_.]*`.
fn is_key(key: &str) -> bool {
    let mut characters = key.chars();
    let first_ok = characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    first_ok
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || "_.".contains(character)
        })
}

/// The closing quote; inside double quotes a backslash escapes the next character.
fn find_close(body: &str, quote: char) -> Option<usize> {
    let mut characters = body.char_indices();
    while let Some((index, character)) = characters.next() {
        if character == '\\' && quote == '"' {
            characters.next();
            continue;
        }
        if character == quote {
            return Some(index);
        }
    }
    None
}

/// Where whitespace followed by `#` starts.
fn find_comment(text: &str) -> Option<usize> {
    let mut previous: Option<(usize, char)> = None;
    for (index, character) in text.char_indices() {
        if character == '#'
            && let Some((start, before)) = previous
            && before.is_whitespace()
        {
            return Some(start);
        }
        previous = Some((index, character));
    }
    None
}

/// `\n \r \t \" \\ \$` and `${…}`, left to right.
fn unescape_double_quoted(value: &str, local: &Env, base: &Env) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index < value.len() {
        let rest = &value[index..];
        let mut characters = rest.chars();
        let first = characters.next().expect("not at the end");
        if first == '\\'
            && let Some(escaped @ ('n' | 'r' | 't' | '"' | '\\' | '$')) =
                characters.next()
        {
            out.push(match escaped {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                other => other,
            });
            index += 2;
            continue;
        }
        if rest.starts_with("${")
            && let Some(close) = rest.find('}')
        {
            out.push_str(&expand(&rest[..=close], local, base));
            index += close + 1;
            continue;
        }
        out.push(first);
        index += first.len_utf8();
    }
    out
}

/// `${NAME}` and `${NAME:-default}`: a variable that is unset or empty takes the
/// default, or nothing.
fn expand(value: &str, local: &Env, base: &Env) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index < value.len() {
        let rest = &value[index..];
        if let Some((name, fallback, length)) = read_reference(rest) {
            let found = local.get(name).or_else(|| base.get(name));
            match found.filter(|found| !found.is_empty()) {
                Some(found) => out.push_str(found),
                None => out.push_str(fallback.unwrap_or("")),
            }
            index += length;
            continue;
        }
        let character = rest.chars().next().expect("not at the end");
        out.push(character);
        index += character.len_utf8();
    }
    out
}

/// `${NAME}` or `${NAME:-fallback}` at the start of `text`: name, fallback, length.
fn read_reference(text: &str) -> Option<(&str, Option<&str>, usize)> {
    let inner = text.strip_prefix("${")?;
    let name_length = inner
        .char_indices()
        .take_while(|(index, character)| {
            character.is_ascii_alphabetic()
                || *character == '_'
                || (*index > 0 && character.is_ascii_digit())
        })
        .count();
    if name_length == 0 {
        return None;
    }
    let name = &inner[..name_length];
    let after = &inner[name_length..];
    if let Some(rest) = after.strip_prefix('}') {
        return Some((name, None, text.len() - rest.len()));
    }
    let fallback_text = after.strip_prefix(":-")?;
    let close = fallback_text.find('}')?;
    let rest = &fallback_text[close + 1..];
    Some((name, Some(&fallback_text[..close]), text.len() - rest.len()))
}
