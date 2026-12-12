//! Environment variables the fork reads that an offline run may not have.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dbt_yaml::Value;
use s2_project::ProjectSnapshot;
use s2_sourcemap::TextSpan;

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

/// The values of the environment variables the project can name, to see whether a text
/// holds one. Used for that comparison only: it has no `Debug`, `Clone` or `Serialize`, and
/// nothing stores, logs or words a value.
pub(crate) struct NamedValues {
    values: Vec<String>,
}

/// Fewer characters than this are no part of a text: they count when the text is the value.
const LEAST_PART: usize = 4;

/// The variables a project names: those `env_var('NAME')` gives with a literal name in its
/// `.sql`, `.yml` and `.yaml` files (templates, macros, properties files, dbt_project.yml,
/// installed packages), and whether some call names one otherwise.
#[derive(Debug, Default, Clone)]
pub(crate) struct NamedVariables {
    names: BTreeSet<String>,
    computed: bool,
}

impl NamedVariables {
    pub fn scan(project_dir: &Path) -> NamedVariables {
        let mut named = NamedVariables::default();
        find_environment_names_in(project_dir, &mut named.names, &mut named.computed);
        named
    }
}

impl NamedValues {
    /// The variables `env_var('NAME')` names with a literal name in the `.sql`, `.yml` and
    /// `.yaml` files under `project_dir` (templates, macros, properties files,
    /// dbt_project.yml, installed packages); when some call names one otherwise, every
    /// variable of the environment that dbt S2 did not set itself, or only the ones named
    /// by a literal, by `given` (when the caller says which it set) and by a name that says
    /// it holds a secret. A value that is one of
    /// the `shown` names is left out: dbt S2 shows it whatever variable has it.
    pub fn gather(
        project_dir: &Path,
        shown: &BTreeSet<String>,
        given: Option<&BTreeSet<String>>,
    ) -> NamedValues {
        NamedValues::from_variables(&NamedVariables::scan(project_dir), shown, given)
    }

    /// As `gather`, from the variables a scan of the project found.
    pub fn from_variables(
        named: &NamedVariables,
        shown: &BTreeSet<String>,
        given: Option<&BTreeSet<String>>,
    ) -> NamedValues {
        NamedValues::from_environment(named, shown, given, std::env::vars_os())
    }

    /// As `from_variables`, from the variables `environment` lists. A variable whose name
    /// or value is not Unicode is left out: `std::env::vars` panics on one.
    fn from_environment(
        named: &NamedVariables,
        shown: &BTreeSet<String>,
        given: Option<&BTreeSet<String>>,
        environment: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    ) -> NamedValues {
        let NamedVariables { names, computed } = named;
        let environment = environment.filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        });
        let mut values: Vec<String> = match (*computed, given) {
            (true, None) => environment
                .filter(|(name, value)| {
                    name != EXPERIMENTAL_ADAPTERS_VARIABLE && value != PLACEHOLDER_VALUE
                })
                .map(|(_, value)| value)
                .collect(),
            (true, Some(given)) => environment
                .filter(|(name, _)| {
                    names.contains(name) || given.contains(name) || names_a_secret(name)
                })
                .map(|(_, value)| value)
                .collect(),
            (false, _) => names
                .iter()
                .filter_map(|name| std::env::var(name).ok())
                .collect(),
        };
        values.retain(|value| !value.is_empty() && !shown.contains(value));
        values.sort();
        values.dedup();
        NamedValues { values }
    }

    /// Where `text` holds a value of 4 characters or more; a shorter one is no part of a
    /// text.
    pub fn find_in(&self, text: &str) -> Vec<TextSpan> {
        let mut found: Vec<TextSpan> = self
            .values
            .iter()
            .filter(|value| value.chars().count() >= LEAST_PART)
            .flat_map(|value| {
                text.match_indices(value.as_str())
                    .map(|(at, found)| TextSpan::new(at, at + found.len()))
            })
            .collect();
        found.sort_by_key(|span| (span.start, span.end));
        found
    }

    /// Whether `text` holds a value: as a part when the value has 4 characters or more,
    /// else as the whole text.
    pub fn held_by(&self, text: &str) -> bool {
        self.values
            .iter()
            .any(|value| match value.chars().count() >= LEAST_PART {
                true => text.contains(value.as_str()),
                false => text == value,
            })
    }
}

/// Words in the name of a variable that holds a secret.
const SECRET_WORDS: [&str; 16] = [
    "PASS",
    "PWD",
    "PW",
    "TOKEN",
    "SECRET",
    "KEY",
    "CREDENTIAL",
    "AUTH",
    "CERT",
    "DSN",
    "DATABASE_URL",
    "PRIVATE",
    "SALT",
    "SIGNATURE",
    "COOKIE",
    "BEARER",
];

fn names_a_secret(name: &str) -> bool {
    let name = name.to_uppercase();
    SECRET_WORDS.iter().any(|word| name.contains(word))
}

/// The names dbt S2 shows by decision: those of every relation (its database or schema,
/// and its table or alias) and `target`'s.
pub(crate) fn gather_shown_names(
    snapshot: &ProjectSnapshot,
    target: &BTreeSet<String>,
) -> BTreeSet<String> {
    let relations = snapshot
        .nodes
        .values()
        .flat_map(|node| [node.relation.database.clone(), node.relation.table.clone()]);
    relations
        .chain([snapshot.default_database.0.clone()])
        .chain(target.iter().cloned())
        .collect()
}

fn find_environment_names_in(
    folder: &Path,
    names: &mut BTreeSet<String>,
    computed: &mut bool,
) {
    for path in gather_project_files(folder) {
        if let Some(text) = read_project_text(&path) {
            *computed |= find_environment_names(&text, names);
        }
    }
}

fn has_text_extension(path: &Path) -> bool {
    ["sql", "yml", "yaml"]
        .iter()
        .any(|extension| path.extension().is_some_and(|found| found == *extension))
}

/// The deepest folder walked: more is a loop that the links did not show, or no project.
const DEEPEST_FOLDER: usize = 32;

/// The most a file of the project is read: more is no template or properties file.
const LARGEST_FILE: u64 = 4 << 20;

/// The `.sql`, `.yml` and `.yaml` files under `folder`, packages included, in the order of
/// the walk. A link is followed to a folder or a file inside the project, and a folder is
/// walked once whatever the links to it, so that `ln -s . loop` is no loop; a link out of
/// the project, a pipe, a device and a folder deeper than [`DEEPEST_FOLDER`] are not read.
fn gather_project_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(inside) = folder.canonicalize() else {
        return Vec::new();
    };
    let mut files = Vec::new();
    let mut walked: BTreeSet<PathBuf> = BTreeSet::from([inside.clone()]);
    let mut pending = vec![(folder.to_path_buf(), inside.clone(), 0usize)];
    while let Some((here, real, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&here) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let (is_folder, is_file, real_path) = match kind.is_symlink() {
                false => (kind.is_dir(), kind.is_file(), real.join(&name)),
                true => match (std::fs::metadata(&path), path.canonicalize()) {
                    (Ok(found), Ok(target)) if target.starts_with(&inside) => {
                        (found.is_dir(), found.is_file(), target)
                    }
                    _ => continue,
                },
            };
            if is_folder {
                let skipped = name.starts_with('.')
                    || ["target", "logs", "dbt_internal_packages", "node_modules"]
                        .contains(&name.as_str());
                if !skipped
                    && depth < DEEPEST_FOLDER
                    && walked.insert(real_path.clone())
                {
                    pending.push((path, real_path, depth + 1));
                }
            } else if is_file && has_text_extension(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// The text of a file of the project: a regular file of at most [`LARGEST_FILE`] bytes,
/// of which no more than that is ever read.
fn read_project_text(path: &Path) -> Option<String> {
    use std::io::Read;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(LARGEST_FILE + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= LARGEST_FILE).then_some(text)
}

/// Adds the names `env_var('NAME')` gives in `text`; whether some call or mention names a
/// variable in another way (a computed name, an alias).
pub(crate) fn find_environment_names(text: &str, names: &mut BTreeSet<String>) -> bool {
    let mut computed = false;
    for (at, _) in text.match_indices("env_var") {
        let after = &text[at + "env_var".len()..];
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let Some(arguments) = after.trim_start().strip_prefix('(') else {
            computed = true;
            continue;
        };
        match crate::reads::plain_first_argument(arguments) {
            Some((name, _)) => {
                names.insert(name.to_string());
            }
            None => computed = true,
        }
    }
    computed
}

/// Whether a YAML file of the project, installed packages included, reads the
/// environment: `variables` are those defined from it. The files of the connection and of
/// the packages are no node's.
pub(crate) fn read_properties_reading_environment(
    folder: &Path,
    variables: &BTreeSet<String>,
) -> bool {
    gather_project_files(folder).iter().any(|path| {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let is_yaml = name.ends_with(".yml") || name.ends_with(".yaml");
        let is_node_free = [
            "profiles.yml",
            "packages.yml",
            "package-lock.yml",
            "dependencies.yml",
            "selectors.yml",
        ]
        .contains(&name.as_str());
        is_yaml
            && !is_node_free
            && read_project_text(path)
                .is_some_and(|text| reads_environment(&text, variables))
    })
}

/// The names under `vars:` in dbt_project.yml, at any depth, whose definition mentions
/// `env_var`.
pub(crate) fn gather_environment_variables(project_yml: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some(project) = crate::snapshot::parse_yaml(project_yml) else {
        return names;
    };
    if let Some(vars) = project.as_mapping().and_then(|project| project.get("vars")) {
        collect_defined_from_environment(vars, &mut names);
    }
    names
}

/// The `vars:` of the project's and its installed packages' dbt_project.yml that are
/// defined from `env_var`.
pub fn read_environment_variables(
    project_dir: &Path,
    install_path: &Path,
) -> BTreeSet<String> {
    let mut variables = std::fs::read_to_string(project_dir.join("dbt_project.yml"))
        .map(|project_yml| gather_environment_variables(&project_yml))
        .unwrap_or_default();
    variables.extend(gather_package_variables(install_path));
    variables
}

/// Whether `text` reads the environment: it mentions `env_var` outside a Jinja comment,
/// or calls `var` for one of `variables`.
pub fn reads_environment(text: &str, variables: &BTreeSet<String>) -> bool {
    let is_jinja = ["{{", "{%", "{#"]
        .iter()
        .any(|opening| text.contains(opening));
    let names = match is_jinja {
        true => crate::reads::mentions_env_var(text),
        false => crate::reads::names_env_var(text),
    };
    names || calls_variable(text, variables)
}

pub(crate) fn calls_variable(text: &str, variables: &BTreeSet<String>) -> bool {
    text.match_indices("var").any(|(at, _)| {
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
            return false;
        }
        let Some(rest) = text[at + 3..].trim_start().strip_prefix('(') else {
            return false;
        };
        let rest = rest.trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))
        else {
            return false;
        };
        let name = rest[1..].split(quote).next().unwrap_or_default();
        variables.contains(name)
    })
}

/// As `gather_environment_variables`, over the dbt_project.yml of each installed package.
pub(crate) fn gather_package_variables(install_path: &Path) -> BTreeSet<String> {
    let Ok(packages) = std::fs::read_dir(install_path) else {
        return BTreeSet::new();
    };
    packages
        .flatten()
        .filter_map(|package| {
            std::fs::read_to_string(package.path().join("dbt_project.yml")).ok()
        })
        .flat_map(|project_yml| gather_environment_variables(&project_yml))
        .collect()
}

fn collect_defined_from_environment(vars: &Value, names: &mut BTreeSet<String>) {
    let Some(vars) = vars.as_mapping() else {
        return;
    };
    for (name, definition) in vars {
        if let Some(name) = name.as_str()
            && mentions_env_var(definition)
        {
            names.insert(name.to_string());
        }
        collect_defined_from_environment(definition, names);
    }
}

fn mentions_env_var(value: &Value) -> bool {
    match value {
        Value::String(text, _) => crate::reads::mentions_env_var(text),
        Value::Sequence(items, _) => items.iter().any(mentions_env_var),
        Value::Mapping(mapping, _) => mapping
            .iter()
            .any(|(key, value)| mentions_env_var(key) || mentions_env_var(value)),
        Value::Tagged(tagged, _) => mentions_env_var(&tagged.value),
        _ => false,
    }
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

    fn named_by_a_call_that_names_it_otherwise() -> NamedVariables {
        NamedVariables {
            names: BTreeSet::new(),
            computed: true,
        }
    }

    #[test]
    fn a_variable_whose_name_says_it_holds_a_secret_is_not_shown_whichever_the_word() {
        let nothing = BTreeSet::new();
        let given = BTreeSet::from(["S2_GIVEN".to_string()]);
        for name in [
            "DB_PW",
            "DATABASE_URL",
            "REPORTING_DSN",
            "TLS_PRIVATE_FILE",
            "PASSWORD_SALT",
            "REQUEST_SIGNATURE",
            "SESSION_COOKIE",
            "API_BEARER",
            "s2_lower_token",
        ] {
            let held = NamedValues::from_environment(
                &named_by_a_call_that_names_it_otherwise(),
                &nothing,
                Some(&given),
                [(name.into(), "hush-4711-value".into())].into_iter(),
            );
            assert!(held.held_by("see hush-4711-value here"), "{name}");
        }
        let plain = NamedValues::from_environment(
            &named_by_a_call_that_names_it_otherwise(),
            &nothing,
            Some(&given),
            [
                ("S2_PLAIN_REGION".into(), "region-4711-value".into()),
                ("S2_GIVEN".into(), "given-4711-value".into()),
            ]
            .into_iter(),
        );
        assert!(
            !plain.held_by("region-4711-value"),
            "a name that says nothing"
        );
        assert!(plain.held_by("given-4711-value"), "a variable dbt S2 set");
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_that_is_not_unicode_is_left_out_and_does_not_stop_the_others() {
        use std::os::unix::ffi::OsStringExt;
        let broken_name = std::ffi::OsString::from_vec(vec![b'B', 0xff, b'D']);
        let broken_value = std::ffi::OsString::from_vec(vec![b'v', 0xfe, 0xfd]);
        let nothing = BTreeSet::new();
        for given in [None, Some(BTreeSet::from(["S2_FINE".to_string()]))] {
            let held = NamedValues::from_environment(
                &named_by_a_call_that_names_it_otherwise(),
                &nothing,
                given.as_ref(),
                [
                    (broken_name.clone(), "value-of-broken-4711".into()),
                    ("S2_FINE".into(), broken_value.clone()),
                    ("S2_OTHER_TOKEN".into(), "fine-value-4711".into()),
                ]
                .into_iter(),
            );
            assert!(held.held_by("fine-value-4711"), "{given:?}");
        }
    }

    #[cfg(unix)]
    fn names_of(files: &[PathBuf], root: &Path) -> Vec<String> {
        files
            .iter()
            .map(|file| file.strip_prefix(root).unwrap().display().to_string())
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_walk_of_the_project_ends_through_links_to_itself_and_leaves_what_is_not_a_file()
     {
        use std::os::unix::fs::symlink;
        let outside = scratch("walk-outside", None);
        std::fs::write(outside.join("secret.yml"), "token: x\n").unwrap();
        let project = scratch("walk-project", None);
        std::fs::create_dir_all(project.join("models/staging")).unwrap();
        std::fs::write(project.join("models/a.sql"), "select 1").unwrap();
        std::fs::write(project.join("models/staging/b.yml"), "version: 2").unwrap();
        std::fs::write(project.join("models/notes.md"), "no").unwrap();
        // Links to the folder itself and to its parent, in several folders: each is a loop.
        for folder in ["models", "models/staging"] {
            symlink(".", project.join(folder).join("here")).unwrap();
            symlink("..", project.join(folder).join("up")).unwrap();
            symlink(&project, project.join(folder).join("root")).unwrap();
        }
        // A link to a folder and to a file outside the project is not followed.
        symlink(&outside, project.join("models/elsewhere")).unwrap();
        symlink(outside.join("secret.yml"), project.join("models/out.yml")).unwrap();
        // A link to a file of the project is a file; a pipe is not.
        symlink("a.sql", project.join("models/same.sql")).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(project.join("models/pipe.yml"))
            .status()
            .is_ok_and(|status| status.success());
        let files = gather_project_files(&project);
        let root = project.canonicalize().unwrap();
        let shown = names_of(&files, &project);
        assert!(shown.contains(&"models/a.sql".to_string()), "{shown:?}");
        assert!(
            shown.contains(&"models/staging/b.yml".to_string()),
            "{shown:?}"
        );
        assert!(shown.contains(&"models/same.sql".to_string()), "{shown:?}");
        assert!(
            !shown.iter().any(|name| name.contains("elsewhere")),
            "{shown:?}"
        );
        assert!(!shown.contains(&"models/out.yml".to_string()), "{shown:?}");
        assert!(
            !shown.iter().any(|name| name.ends_with("notes.md")),
            "{shown:?}"
        );
        if made {
            assert!(!shown.contains(&"models/pipe.yml".to_string()), "{shown:?}");
        }
        // Every folder once, whatever the links to it: the loops add no file.
        assert!(
            shown.len() <= 4,
            "{} files in a project of three: {shown:?}",
            shown.len()
        );
        assert!(
            files
                .iter()
                .all(|file| file.starts_with(&project) || file.starts_with(&root))
        );
    }

    #[test]
    fn a_file_larger_than_a_template_can_be_is_not_read_to_its_end() {
        let folder = scratch("big-file", None);
        let big = folder.join("big.yml");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(LARGEST_FILE + 1)
            .unwrap();
        assert_eq!(read_project_text(&big), None);
        std::fs::write(folder.join("small.yml"), "a: env_var('X')").unwrap();
        assert!(read_project_text(&folder.join("small.yml")).is_some());
        let mut names = BTreeSet::new();
        let mut computed = false;
        find_environment_names_in(&folder, &mut names, &mut computed);
        assert_eq!(names, BTreeSet::from(["X".to_string()]));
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

    #[test]
    fn the_variables_defined_from_the_environment_are_found_at_any_depth() {
        let project = r#"
name: shop
vars:
  plain: one
  from_env: "{{ env_var('SHOP_TOKEN') }}"
  with_default: "{{ env_var('SHOP_DAY', '2020-01-01') }}"
  listed: ["a", "{{ env_var('SHOP_ITEM') }}"]
  shop:
    scoped: "{{ env_var('SHOP_SCOPED') }}"
    scoped_plain: two
"#;
        let found: Vec<String> =
            gather_environment_variables(project).into_iter().collect();
        assert_eq!(
            found,
            ["from_env", "listed", "scoped", "shop", "with_default"]
        );
        assert!(gather_environment_variables("name: shop\n").is_empty());
        let with_mark = "\u{feff}name: shop\r\n\r\nvars:\r\n  from_env: \"{{ env_var('SHOP_TOKEN') }}\"\r\n";
        assert_eq!(gather_environment_variables(with_mark).len(), 1);
        assert!(gather_environment_variables("vars: [not a mapping").is_empty());
    }

    #[test]
    fn the_variables_of_installed_packages_are_read_too() {
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-package-variables-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (package, project_yml) in [
            (
                "alpha",
                "name: alpha\nvars:\n  alpha_token: \"{{ env_var('ALPHA_TOKEN') }}\"\n  alpha_plain: 1\n",
            ),
            ("beta", "name: beta\nvars:\n  beta_plain: two\n"),
        ] {
            std::fs::create_dir_all(root.join(package)).unwrap();
            std::fs::write(root.join(package).join("dbt_project.yml"), project_yml)
                .unwrap();
        }
        std::fs::create_dir_all(root.join("no_project_file")).unwrap();
        let found: Vec<String> = gather_package_variables(&root).into_iter().collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found, ["alpha_token"]);
        assert!(
            gather_package_variables(&root).is_empty(),
            "no folder, no variables"
        );
    }

    #[test]
    fn a_text_reads_the_environment_by_env_var_or_by_a_variable_defined_from_it() {
        let variables: BTreeSet<String> = ["from_env".to_string()].into();
        for text in [
            "{{ env_var('A') }}",
            "{{ var('from_env') }}",
            "{{ var( \"from_env\", 1) }}",
            "tags: {{var('from_env')}}",
        ] {
            assert!(reads_environment(text, &variables), "{text}");
        }
        for text in [
            "{{ var('plain') }}",
            "{{ my_var('from_env') }}",
            "{{ x.var('from_env') }}",
            "{# env_var #}one",
            "a variable from_env",
            "",
        ] {
            assert!(!reads_environment(text, &variables), "{text}");
        }
    }

    #[test]
    fn the_variables_a_project_names_are_those_its_calls_name_by_a_literal() {
        let mut names = BTreeSet::new();
        let computed = find_environment_names(
            "{{ env_var('A') }} {{ env_var( \"B\", 'x') }} {# env_var('C') #} env_variable('D')",
            &mut names,
        );
        assert!(!computed);
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["A", "B", "C"]);
        for text in [
            "{{ env_var(name) }}",
            "{{ env_var('A' ~ x) }}",
            "{% set f = env_var %}",
        ] {
            let mut names = BTreeSet::new();
            assert!(find_environment_names(text, &mut names), "{text}");
        }
    }

    #[test]
    fn a_text_holds_a_value_as_a_part_from_four_characters_and_as_a_whole_below() {
        let named = NamedValues {
            values: vec!["abcd".to_string(), "xy".to_string()],
        };
        assert!(named.held_by("a abcd b"));
        assert!(named.held_by("xy"));
        assert!(!named.held_by("xyz"));
        assert!(!named.held_by("abc"));
        assert!(!NamedValues { values: Vec::new() }.held_by("abcd"));
    }
}
