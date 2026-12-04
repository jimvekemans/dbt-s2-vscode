//! Declared packages must already be installed: the fork would otherwise install them
//! itself, over the network and into the project.

use std::path::{Path, PathBuf};

use crate::{EngineError, PackageInstall};

const DEFAULT_INSTALL_PATH: &str = "dbt_packages";

pub(crate) fn check_packages(
    project_dir: &Path,
    package_install: PackageInstall,
) -> Result<(), EngineError> {
    if package_install == PackageInstall::WhenMissing {
        return Ok(());
    }
    let declared = gather_declared_packages(project_dir);
    if declared.is_empty() {
        return Ok(());
    }
    let install_path = find_install_path(project_dir);
    let missing = match std::fs::read_to_string(project_dir.join("package-lock.yml")) {
        Ok(lock) => gather_locked_names(&lock)
            .into_iter()
            .filter(|name| !install_path.join(name).join("dbt_project.yml").is_file())
            .collect(),
        Err(_) => declared,
    };
    if missing.is_empty() {
        return Ok(());
    }
    Err(EngineError::PackagesMissing {
        project: project_dir.to_path_buf(),
        install_path,
        missing,
    })
}

/// The first key of every `packages:` entry: `dbt-labs/dbt_utils`, a git URL, ...
fn gather_declared_packages(project_dir: &Path) -> Vec<String> {
    ["packages.yml", "dependencies.yml"]
        .iter()
        .filter_map(|file| std::fs::read_to_string(project_dir.join(file)).ok())
        .flat_map(|text| gather_list_entries(&text, "packages:"))
        .collect()
}

fn gather_list_entries(text: &str, list_key: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let top_level = !line.starts_with([' ', '\t', '#', '-']) && !line.is_empty();
        if top_level {
            inside = line.starts_with(list_key);
            continue;
        }
        let Some(entry) = line.trim_start().strip_prefix('-') else {
            continue;
        };
        if inside {
            let value = entry.split_once(':').map_or(entry, |(_, value)| value);
            entries.push(unquote(value).to_string());
        }
    }
    entries
}

fn gather_locked_names(lock: &str) -> Vec<String> {
    lock.lines()
        .map(|line| line.trim_start().trim_start_matches('-').trim_start())
        .filter_map(|line| line.strip_prefix("name:"))
        .map(|name| unquote(name).to_string())
        .collect()
}

pub(crate) fn find_install_path(project_dir: &Path) -> PathBuf {
    let project_yml = std::fs::read_to_string(project_dir.join("dbt_project.yml"))
        .unwrap_or_default();
    let configured = project_yml
        .lines()
        .find_map(|line| line.strip_prefix("packages-install-path:"))
        .map(unquote)
        .filter(|path| !path.is_empty());
    project_dir.join(configured.unwrap_or(DEFAULT_INSTALL_PATH))
}

fn unquote(value: &str) -> &str {
    let value = value.split(" #").next().unwrap_or(value).trim();
    value.trim_matches(|quote| quote == '"' || quote == '\'')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_first_key_of_each_declared_package() {
        let packages = "packages:\n  - package: dbt-labs/dbt_utils\n    version: 1.0.0\n  \
                        - git: \"https://example.invalid/x.git\"\n";
        assert_eq!(
            gather_list_entries(packages, "packages:"),
            ["dbt-labs/dbt_utils", "https://example.invalid/x.git"]
        );
    }

    #[test]
    fn reads_package_names_from_the_lock() {
        let lock = "packages:\n- package: dbt-labs/dbt_utils\n  name: dbt_utils\n  \
                    version: 1.4.2\nsha1_hash: abc\n";
        assert_eq!(gather_locked_names(lock), ["dbt_utils"]);
    }
}
