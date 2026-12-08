//! The seven commands and the command line each one composes.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DbtCommand {
    BuildModel,
    BuildWithUpstream,
    BuildWithDownstream,
    BuildWithBoth,
    RunModel,
    TestModel,
    BuildProject,
}

impl DbtCommand {
    pub const ALL: [DbtCommand; 7] = [
        DbtCommand::BuildModel,
        DbtCommand::BuildWithUpstream,
        DbtCommand::BuildWithDownstream,
        DbtCommand::BuildWithBoth,
        DbtCommand::RunModel,
        DbtCommand::TestModel,
        DbtCommand::BuildProject,
    ];

    pub fn title(self) -> &'static str {
        match self {
            DbtCommand::BuildModel => "Build Model",
            DbtCommand::BuildWithUpstream => "Build with Upstream",
            DbtCommand::BuildWithDownstream => "Build with Downstream",
            DbtCommand::BuildWithBoth => "Build with Both",
            DbtCommand::RunModel => "Run Model",
            DbtCommand::TestModel => "Test Model",
            DbtCommand::BuildProject => "Build Project",
        }
    }

    /// dbt's own subcommand.
    pub fn verb(self) -> &'static str {
        match self {
            DbtCommand::RunModel => "run",
            DbtCommand::TestModel => "test",
            _ => "build",
        }
    }

    /// The `--select` value for the model; `None` for the whole project. The name of a
    /// model that [`compose_arguments`] refuses is left as it is.
    pub fn selection(self, model: &str) -> Option<String> {
        let name = spell_name(model);
        match self {
            DbtCommand::BuildModel | DbtCommand::RunModel | DbtCommand::TestModel => {
                Some(name)
            }
            DbtCommand::BuildWithUpstream => Some(format!("+{name}")),
            DbtCommand::BuildWithDownstream => Some(format!("{name}+")),
            DbtCommand::BuildWithBoth => Some(format!("+{name}+")),
            DbtCommand::BuildProject => None,
        }
    }
}

/// The name as dbt reads it in a selection as exactly that name: `fqn:` where it would be
/// read as a method, a file or a graph operator, and `[ ]` around what would match other
/// names.
fn spell_name(model: &str) -> String {
    let lower = model.to_ascii_lowercase();
    let read_as_other = model.starts_with('@')
        || model.contains(':')
        || [".sql", ".py", ".csv"]
            .iter()
            .any(|end| lower.ends_with(end));
    let mut spelled = String::from(if read_as_other { "fqn:" } else { "" });
    for found in model.chars() {
        match "*?[".contains(found) {
            true => spelled.extend(['[', found, ']']),
            false => spelled.push(found),
        }
    }
    spelled
}

/// The sentence for a name that dbt cannot be told to select alone, which is a flag, or
/// holds a space, a comma or a `+`.
fn refuse_name(model: &str) -> Option<String> {
    let reason = if model.starts_with('-') {
        "dbt would read the name as a flag."
    } else if model.contains(' ') {
        "dbt does not accept a space in a name. Rename the model."
    } else if model.contains(',') {
        "dbt would read the comma as a join of two selections, and has no selector that names only this model. Rename the model, or use Build Project."
    } else if model.contains('+') {
        "dbt would read the + as a request for the models before or after it, and has no selector that names only this model. Rename the model, or use Build Project."
    } else {
        return None;
    };
    Some(format!(
        "dbt S2 cannot run dbt on a model named {model}: {reason}"
    ))
}

/// What dbt S2 reads the project with, as the command line gives it to dbt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectSettings {
    pub target: Option<String>,
    pub profiles_dir: Option<String>,
    pub vars: Option<String>,
}

const SELECTION_FLAGS: [&str; 5] = ["--select", "-s", "--models", "-m", "--selector"];

/// The short flags that take a value, which may be written right after them.
const SHORT_FLAGS_WITH_VALUE: [&str; 3] = ["-t", "-s", "-m"];

/// The arguments after the program: the command and its selection, the project
/// settings, then `build_args`. A flag of `build_args` replaces the same flag of the
/// settings; one that selects is left out, the selection being the command's. A model
/// that dbt cannot be told to select alone is refused.
pub fn compose_arguments(
    command: DbtCommand,
    model: Option<&str>,
    settings: &ProjectSettings,
    build_args: &[String],
) -> Result<Vec<String>, String> {
    if let Some(refusal) = model.and_then(refuse_name) {
        return Err(refusal);
    }
    let user_args = drop_selection(build_args);
    let user_flags: Vec<String> = user_args
        .iter()
        .filter(|argument| argument.starts_with('-'))
        .map(|argument| read_flag(argument).0.to_string())
        .collect();
    let selection = model.and_then(|model| command.selection(model));
    let settings_flags = [
        ("--target", settings.target.as_ref()),
        ("--profiles-dir", settings.profiles_dir.as_ref()),
        ("--vars", settings.vars.as_ref()),
    ];
    let ours = settings_flags
        .into_iter()
        .filter_map(|(flag, value)| Some((flag, value?.clone())))
        .filter(|(flag, _)| !user_flags.iter().any(|user| user == flag));
    Ok(std::iter::once(command.verb().to_string())
        .chain(
            selection
                .into_iter()
                .flat_map(|value| ["--select".to_string(), value]),
        )
        .chain(ours.flat_map(|(flag, value)| [flag.to_string(), value]))
        .chain(user_args)
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlagValue {
    /// `--target=dev`, `-tdev`.
    Attached,
    /// `--target dev`, or no value.
    Apart,
}

/// The flag an argument is, `-t` as `--target`, and where its value stands.
fn read_flag(argument: &str) -> (&str, FlagValue) {
    let short = argument.get(..2).filter(|prefix| {
        !argument.starts_with("--")
            && argument.len() > 2
            && SHORT_FLAGS_WITH_VALUE.contains(prefix)
    });
    let (name, value) = match (short, argument.split_once('=')) {
        (Some(short), _) => (short, FlagValue::Attached),
        (None, Some((name, _))) => (name, FlagValue::Attached),
        (None, None) => (argument, FlagValue::Apart),
    };
    match name {
        "-t" => ("--target", value),
        other => (other, value),
    }
}

fn drop_selection(build_args: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut in_selection = false;
    for argument in build_args {
        let flag = argument.starts_with('-').then(|| read_flag(argument));
        match flag {
            Some((name, value)) if SELECTION_FLAGS.contains(&name) => {
                in_selection = value == FlagValue::Apart;
            }
            Some(_) => {
                in_selection = false;
                kept.push(argument.clone());
            }
            None if in_selection => {}
            None => kept.push(argument.clone()),
        }
    }
    kept
}

/// The command line as the user reads it.
pub fn show_command_line(program: &str, arguments: &[String]) -> String {
    std::iter::once(program)
        .chain(arguments.iter().map(String::as_str))
        .map(quote_shown)
        .collect::<Vec<_>>()
        .join(" ")
}

/// In single quotes unless it holds only letters, digits and `-_./+:=@,`.
pub fn quote_shown(argument: &str) -> String {
    let plain = !argument.is_empty()
        && argument
            .chars()
            .all(|found| found.is_alphanumeric() || "-_./+:=@,".contains(found));
    match plain {
        true => argument.to_string(),
        false => format!("'{}'", argument.replace('\'', r"'\''")),
    }
}

/// The profiles folder as given to dbt, which runs in the project folder: relative
/// when it is inside it.
pub fn show_profiles_dir(project_dir: &Path, profiles_dir: &Path) -> String {
    match profiles_dir.strip_prefix(project_dir) {
        Ok(inside) if inside.as_os_str().is_empty() => ".".to_string(),
        Ok(inside) => inside.display().to_string(),
        Err(_) => profiles_dir.display().to_string(),
    }
}

/// The target dbt uses when none is given: `target:` of the project's profile in
/// `profiles.yml`, read from `profiles_dir`, else the project folder, else `~/.dbt`.
pub fn find_default_target(
    project_dir: &Path,
    profiles_dir: Option<&Path>,
    home: Option<&Path>,
) -> Option<String> {
    let project = std::fs::read_to_string(project_dir.join("dbt_project.yml")).ok()?;
    let profile = read_top_key(&project, "profile")?;
    let folders = [
        profiles_dir.map(Path::to_path_buf),
        Some(project_dir.to_path_buf()),
        home.map(|home| home.join(".dbt")),
    ];
    let profiles = folders
        .into_iter()
        .flatten()
        .find_map(|folder| std::fs::read_to_string(folder.join("profiles.yml")).ok())?;
    read_profile_target(&profiles, &profile)
}

fn unquote(value: &str) -> &str {
    value
        .split(" #")
        .next()
        .unwrap_or(value)
        .trim()
        .trim_matches(|found| found == '"' || found == '\'')
}

fn read_top_key(yaml: &str, key: &str) -> Option<String> {
    yaml.lines().find_map(|line| {
        let value = line.strip_prefix(key)?.trim_start().strip_prefix(':')?;
        let value = unquote(value);
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// `target:` directly under `<profile>:`; none when it is templated.
fn read_profile_target(profiles: &str, profile: &str) -> Option<String> {
    let mut inside = false;
    let mut child_indent = None;
    for line in profiles.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - trimmed.len();
        if indent == 0 {
            inside = trimmed
                .split(':')
                .next()
                .is_some_and(|key| unquote(key) == profile);
            child_indent = None;
            continue;
        }
        if !inside {
            continue;
        }
        let child = *child_indent.get_or_insert(indent);
        if indent != child {
            continue;
        }
        if let Some(value) = trimmed.strip_prefix("target:") {
            let value = unquote(value);
            return (!value.is_empty() && !value.contains("{{"))
                .then(|| value.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_target_is_the_profiles() {
        let profiles = "\
other:
  target: prod
live_shop:
  outputs:
    dev:
      target: inner
  target: \"default\"  # the default
templated:
  target: \"{{ env_var('T') }}\"
";
        assert_eq!(
            read_profile_target(profiles, "live_shop").as_deref(),
            Some("default")
        );
        assert_eq!(
            read_profile_target(profiles, "other").as_deref(),
            Some("prod")
        );
        assert_eq!(read_profile_target(profiles, "templated"), None);
        assert_eq!(read_profile_target(profiles, "missing"), None);
        assert_eq!(
            read_top_key("name: x\nprofile: 'live_shop'\n", "profile").as_deref(),
            Some("live_shop")
        );
    }
}
