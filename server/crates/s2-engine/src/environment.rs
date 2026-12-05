//! Environment variables the fork reads that an offline run may not have.

use std::path::Path;

use crate::{EngineError, EngineOptions};

/// The fork treats SingleStore as experimental and refuses it in release builds
/// unless this is `true`.
pub const EXPERIMENTAL_ADAPTERS_VARIABLE: &str = "DBT_ALLOW_EXPERIMENTAL_ADAPTERS";

/// Never reaches a warehouse: the engine answers introspection itself. Short, since
/// a profile may use it as a schema name, which then shows in relation names.
pub(crate) const PLACEHOLDER_VALUE: &str = "dbt_s2_offline";

/// A variable to set before the engine starts, and what wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvPlaceholder {
    pub name: String,
    pub value: String,
    pub needed_by: String,
}

/// Variables named by `env_var('NAME')` without a default, in the `profile_name`
/// block of `profiles_yml` (the whole text when there is no such block), that
/// `is_set` reports unset. In order of first use, without repeats.
pub fn gather_missing_env_vars(
    profiles_yml: &str,
    profile_name: Option<&str>,
    is_set: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    gather_env_vars_in_profile(profiles_yml, profile_name)
        .into_iter()
        .filter(|name| !is_set(name))
        .collect()
}

/// Variables named by `env_var('NAME')` without a default in the profile's block, in
/// order of first use, without repeats.
pub(crate) fn gather_env_vars_in_profile(
    profiles_yml: &str,
    profile_name: Option<&str>,
) -> Vec<String> {
    let block = profile_name
        .and_then(|name| find_profile_block(profiles_yml, name))
        .unwrap_or(profiles_yml);
    let mut names: Vec<String> = Vec::new();
    for name in gather_env_vars_without_default(block) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Everything to set before an offline run of this project, with placeholder values.
/// Reads the project's files and the current environment; changes nothing.
pub fn gather_offline_environment(
    options: &EngineOptions,
) -> Result<Vec<EnvPlaceholder>, EngineError> {
    let mut placeholders = Vec::new();
    if !dbt_adapter::experimental_adapters_allowed() {
        placeholders.push(EnvPlaceholder {
            name: EXPERIMENTAL_ADAPTERS_VARIABLE.to_string(),
            value: "true".to_string(),
            needed_by: "the dbt fork (SingleStore is an experimental adapter)"
                .to_string(),
        });
    }
    let project_yml_path = options.project_dir().join("dbt_project.yml");
    if !project_yml_path.is_file() {
        return Err(EngineError::NotAProject {
            path: options.project_dir().to_path_buf(),
        });
    }
    let project_yml = read_text(&project_yml_path)?;
    let profiles_path = options.profiles_dir().join("profiles.yml");
    let profiles_yml = read_text(&profiles_path)?;
    let is_set = |name: &str| std::env::var_os(name).is_some();
    let profile_name = find_profile_name(&project_yml);
    for name in gather_missing_env_vars(&profiles_yml, profile_name.as_deref(), &is_set)
    {
        placeholders.push(EnvPlaceholder {
            name,
            value: PLACEHOLDER_VALUE.to_string(),
            needed_by: profiles_path.display().to_string(),
        });
    }
    Ok(placeholders)
}

/// Variables `env_var('NAME')` reads without a default in the project's profile, in
/// order of first use.
pub fn gather_profile_variables(
    options: &EngineOptions,
) -> Result<Vec<String>, EngineError> {
    let project_yml = read_text(&options.project_dir().join("dbt_project.yml"))?;
    let profiles_yml = read_text(&options.profiles_dir().join("profiles.yml"))?;
    let profile_name = find_profile_name(&project_yml);
    Ok(gather_env_vars_in_profile(
        &profiles_yml,
        profile_name.as_deref(),
    ))
}

/// Fails on the first variable that is still missing.
pub(crate) fn check_environment(options: &EngineOptions) -> Result<(), EngineError> {
    match gather_offline_environment(options)?.into_iter().next() {
        Some(missing) => Err(EngineError::MissingEnvVar {
            name: missing.name,
            needed_by: missing.needed_by,
        }),
        None => Ok(()),
    }
}

/// The line the fork's loader appends to an existing `.gitignore`; on a read-only
/// project that write fails and the whole load with it.
const INTERNAL_PACKAGES_LINE: &str = "dbt_internal_packages/";

/// Fails, naming the file and the fix, when the fork would have to add its line to a
/// `.gitignore` it cannot write. Changes nothing.
pub(crate) fn check_gitignore(project_dir: &Path) -> Result<(), EngineError> {
    let path = project_dir.join(".gitignore");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    if text.contains(INTERNAL_PACKAGES_LINE) {
        return Ok(());
    }
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .map(|_| ())
        .map_err(|error| EngineError::GitignoreNotWritable {
            path,
            reason: error.to_string(),
        })
}

fn read_text(path: &Path) -> Result<String, EngineError> {
    std::fs::read_to_string(path).map_err(|error| EngineError::Read {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })
}

/// `profile: "name"  # comment` in dbt_project.yml.
fn find_profile_name(project_yml: &str) -> Option<String> {
    let line = project_yml
        .lines()
        .find(|line| line.starts_with("profile:"))?;
    let value = line["profile:".len()..].split('#').next()?.trim();
    let value = value.trim_matches(|quote| quote == '"' || quote == '\'');
    (!value.is_empty()).then(|| value.to_string())
}

/// From the top-level `name:` line to the next top-level key.
fn find_profile_block<'a>(
    profiles_yml: &'a str,
    profile_name: &str,
) -> Option<&'a str> {
    let mut start = None;
    let mut offset = 0;
    for line in profiles_yml.split_inclusive('\n') {
        let top_level = !line.starts_with([' ', '\t', '#', '\n', '\r']);
        if top_level && start.is_some() {
            return Some(&profiles_yml[start?..offset]);
        }
        if top_level && is_key_line(line, profile_name) {
            start = Some(offset);
        }
        offset += line.len();
    }
    start.map(|start| &profiles_yml[start..])
}

fn is_key_line(line: &str, key: &str) -> bool {
    let Some((name, _)) = line.split_once(':') else {
        return false;
    };
    name.trim()
        .trim_matches(|quote| quote == '"' || quote == '\'')
        == key
}

/// `env_var('NAME')` and `env_var("NAME")`, but not `env_var('NAME', 'default')`.
fn gather_env_vars_without_default(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for (position, _) in text.match_indices("env_var(") {
        let rest = text[position + "env_var(".len()..].trim_start();
        let Some(quote) = rest.chars().next().filter(|c| *c == '\'' || *c == '"')
        else {
            continue;
        };
        let Some(end) = rest[1..].find(quote) else {
            continue;
        };
        let name = &rest[1..1 + end];
        let after = rest[1 + end + 1..].trim_start();
        if after.starts_with(')') {
            names.push(name.to_string());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str, gitignore: Option<&str>) -> std::path::PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("s2-engine-gitignore-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(text) = gitignore {
            std::fs::write(dir.join(".gitignore"), text).unwrap();
        }
        dir
    }

    fn make_read_only(file: &Path) {
        let mut permissions = std::fs::metadata(file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(file, permissions).unwrap();
    }

    #[test]
    fn a_read_only_gitignore_without_the_line_is_named_with_the_fix() {
        let dir = scratch("missing-line", Some("target/\n"));
        make_read_only(&dir.join(".gitignore"));
        if std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join(".gitignore"))
            .is_ok()
        {
            return; // running as root: permissions do not apply
        }
        let message = check_gitignore(&dir).unwrap_err().to_string();
        assert!(
            message.contains(".gitignore cannot be changed"),
            "{message}"
        );
        assert!(message.contains("`dbt_internal_packages/`"), "{message}");
        assert_eq!(
            std::fs::read_to_string(dir.join(".gitignore")).unwrap(),
            "target/\n"
        );
    }

    #[test]
    fn a_gitignore_that_has_the_line_or_can_take_it_or_is_absent_passes_untouched() {
        let has_line = scratch("has-line", Some("dbt_internal_packages/\n"));
        make_read_only(&has_line.join(".gitignore"));
        assert!(check_gitignore(&has_line).is_ok());
        let writable = scratch("writable", Some("target/"));
        assert!(check_gitignore(&writable).is_ok());
        assert_eq!(
            std::fs::read_to_string(writable.join(".gitignore")).unwrap(),
            "target/"
        );
        assert!(check_gitignore(&scratch("absent", None)).is_ok());
    }

    const PROFILES: &str = r#"other:
  outputs:
    dev:
      host: "{{ env_var('OTHER_HOST') }}"
shop:
  target: dev
  outputs:
    dev:
      host: "{{ env_var('SHOP_HOST') }}"
      user: "{{ env_var( "SHOP_USER" ) }}"
      database: "{{ env_var('SHOP_DB', 'analytics') }}"
      schema: "{{ env_var('SHOP_USER') }}"
"#;

    #[test]
    fn lists_unset_variables_without_a_default_in_the_profile_only() {
        let nothing_set = |_: &str| false;
        let missing = gather_missing_env_vars(PROFILES, Some("shop"), &nothing_set);
        assert_eq!(missing, ["SHOP_HOST", "SHOP_USER"]);
    }

    #[test]
    fn set_variables_are_not_missing() {
        let host_set = |name: &str| name == "SHOP_HOST";
        let missing = gather_missing_env_vars(PROFILES, Some("shop"), &host_set);
        assert_eq!(missing, ["SHOP_USER"]);
    }

    #[test]
    fn unknown_profile_scans_the_whole_file() {
        let nothing_set = |_: &str| false;
        let missing = gather_missing_env_vars(PROFILES, Some("nope"), &nothing_set);
        assert_eq!(missing, ["OTHER_HOST", "SHOP_HOST", "SHOP_USER"]);
    }

    #[test]
    fn profile_name_loses_quotes_and_comments() {
        let project = "name: shop\nprofile: \"shop\" # must match profiles.yml\n";
        assert_eq!(find_profile_name(project), Some("shop".to_string()));
    }
}
