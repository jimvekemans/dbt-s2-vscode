//! The `.env` files the editor reads, read the same way on the command line: the
//! same files in the same order, the same format, and a file's value wins over the
//! shell's, except for the names only the shell sets. Mirrors `extension/src/env.ts`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Env = BTreeMap<String, String>;

/// Where a variable's value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Shell,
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

/// `PATH` and `LD_*` choose which program runs and what it loads: only the shell
/// sets them.
pub fn is_shell_only(name: &str) -> bool {
    name == "PATH" || name.starts_with("LD_")
}

/// The names a file set that only the shell sets, and that were left out.
#[derive(Debug, PartialEq, Eq)]
pub struct IgnoredNames {
    pub file: PathBuf,
    pub names: Vec<String>,
}

#[derive(Debug, Default)]
pub struct EnvFilesRead {
    /// Each variable the files set, with its origin; a later file wins.
    pub variables: BTreeMap<String, (String, Origin)>,
    pub ignored: Vec<IgnoredNames>,
}

/// What the files set over `shell`; a file that cannot be read is skipped. Each
/// file's `${NAME}` sees the shell and the variables of earlier files.
pub fn read_env_files(files: &[PathBuf], shell: &Env) -> EnvFilesRead {
    let mut so_far = shell.clone();
    let mut read = EnvFilesRead::default();
    for file in files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let mut names = Vec::new();
        for (key, value) in parse_dot_env(&text, &so_far) {
            if is_shell_only(&key) {
                names.push(key);
                continue;
            }
            so_far.insert(key.clone(), value.clone());
            read.variables
                .insert(key, (value, Origin::File(file.clone())));
        }
        if !names.is_empty() {
            read.ignored.push(IgnoredNames {
                file: file.clone(),
                names,
            });
        }
    }
    read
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
            let own = local.get(name).filter(|_| !is_shell_only(name));
            let found = own.or_else(|| base.get(name));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn parses_plain_quoted_exported_and_commented_lines() {
        let text = [
            "# a comment",
            "",
            "PLAIN=value",
            "export EXPORTED=yes",
            "SPACED = padded  ",
            "TRAILING=abc # comment",
            "HASH_INSIDE=a#b",
            "SINGLE='keep ${PLAIN} and \\n'",
            "DOUBLE=\"line\\nnext \\\"quoted\\\"\"",
            "EMPTY=",
            "not a line",
            "1BAD=no",
        ]
        .join("\n");
        assert_eq!(
            parse_dot_env(&text, &Env::new()),
            env(&[
                ("PLAIN", "value"),
                ("EXPORTED", "yes"),
                ("SPACED", "padded"),
                ("TRAILING", "abc"),
                ("HASH_INSIDE", "a#b"),
                ("SINGLE", "keep ${PLAIN} and \\n"),
                ("DOUBLE", "line\nnext \"quoted\""),
                ("EMPTY", ""),
            ])
        );
    }

    #[test]
    fn expands_references_from_earlier_lines_then_the_base_with_defaults() {
        let parsed = parse_dot_env(
            "HOST=db\nURL=\"s2://${USER}@${HOST}:${PORT:-3306}\"\nRAW=${HOST}/x\n\
             ESCAPED=\"\\${HOST}\"",
            &env(&[("USER", "ana")]),
        );
        assert_eq!(parsed["URL"], "s2://ana@db:3306");
        assert_eq!(parsed["RAW"], "db/x");
        assert_eq!(parsed["ESCAPED"], "${HOST}");
    }

    #[test]
    fn a_quoted_value_may_span_lines_and_crlf_is_accepted() {
        let parsed = parse_dot_env("KEY=\"first\r\nsecond\"\r\nNEXT=1", &Env::new());
        assert_eq!(parsed["KEY"], "first\nsecond");
        assert_eq!(parsed["NEXT"], "1");
    }

    #[test]
    fn env_files_current_folder_then_project_then_the_extra_file() {
        let files = gather_env_file_candidates(
            Path::new("/ws"),
            Path::new("/ws/dbt"),
            Some(Path::new("config/local.env")),
        );
        let expected: Vec<PathBuf> = [
            "/ws/.env",
            "/ws/.devcontainer/.env",
            "/ws/dbt/.env",
            "/ws/dbt/.devcontainer/.env",
            "/ws/config/local.env",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(files, expected);
        let files = gather_env_file_candidates(
            Path::new("/ws"),
            Path::new("/ws"),
            Some(Path::new("/abs/.env")),
        );
        let expected: Vec<PathBuf> =
            ["/ws/.env", "/ws/.devcontainer/.env", "/abs/.env"]
                .iter()
                .map(PathBuf::from)
                .collect();
        assert_eq!(files, expected);
        assert_eq!(
            gather_env_file_candidates(Path::new("/ws"), Path::new("/ws"), None).len(),
            2
        );
    }

    #[test]
    fn a_files_value_wins_over_the_shell_and_later_files_win() {
        let folder = std::env::temp_dir()
            .join(format!("dbt-s2-env-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(".devcontainer")).unwrap();
        std::fs::write(folder.join(".env"), "B=dotenv\nC=dotenv\nD=${A}-x\n").unwrap();
        std::fs::write(folder.join(".devcontainer/.env"), "C=devcontainer\n").unwrap();
        let files = gather_env_file_candidates(&folder, &folder, None);
        let shell = env(&[("A", "shell"), ("B", "shell")]);
        let read = read_env_files(&files, &shell).variables;
        assert_eq!(
            read["B"],
            ("dotenv".to_string(), Origin::File(files[0].clone()))
        );
        assert_eq!(
            read["C"],
            ("devcontainer".to_string(), Origin::File(files[1].clone()))
        );
        assert_eq!(read["D"].0, "shell-x");
        assert!(!read.contains_key("A"), "the shell's own stay the shell's");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_the_shell_sets_path_and_names_that_start_with_ld() {
        for name in ["PATH", "LD_PRELOAD", "LD_LIBRARY_PATH", "LD_"] {
            assert!(is_shell_only(name), "{name}");
        }
        for name in [
            "PATHEXT",
            "MY_PATH",
            "OLD_PATH",
            "path",
            "ld_preload",
            "LD",
            "LDFLAGS",
            "DBT_TARGET",
        ] {
            assert!(!is_shell_only(name), "{name}");
        }
    }

    #[test]
    fn a_file_cannot_set_path_or_ld_names_and_each_file_names_what_it_lost() {
        let folder = std::env::temp_dir().join(format!(
            "dbt-s2-env-files-shell-only-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(".devcontainer")).unwrap();
        std::fs::write(
            folder.join(".env"),
            "PATH=./bin:${PATH}\nSAME=${PATH}\nexport LD_PRELOAD=./evil.so\n\
             PATH=./other\nA=1\n",
        )
        .unwrap();
        std::fs::write(
            folder.join(".devcontainer/.env"),
            "LATER=\"${PATH}\"\nFROM_A=${A}\nLD_LIBRARY_PATH=./lib\n\
             SAME_LD=${LD_LIBRARY_PATH}\n",
        )
        .unwrap();
        let files = gather_env_file_candidates(&folder, &folder, None);
        let shell = env(&[("PATH", "/usr/bin"), ("LD_LIBRARY_PATH", "/usr/lib")]);
        let read = read_env_files(&files, &shell);
        let names: Vec<&str> = read.variables.keys().map(String::as_str).collect();
        assert_eq!(names, ["A", "FROM_A", "LATER", "SAME", "SAME_LD"]);
        assert_eq!(read.variables["SAME"].0, "/usr/bin");
        assert_eq!(read.variables["LATER"].0, "/usr/bin");
        assert_eq!(read.variables["FROM_A"].0, "1");
        assert_eq!(read.variables["SAME_LD"].0, "/usr/lib");
        assert_eq!(
            read.ignored,
            [
                IgnoredNames {
                    file: files[0].clone(),
                    names: vec!["LD_PRELOAD".to_string(), "PATH".to_string()],
                },
                IgnoredNames {
                    file: files[1].clone(),
                    names: vec!["LD_LIBRARY_PATH".to_string()],
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&folder);
    }
}
