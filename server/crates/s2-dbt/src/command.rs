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

    /// The `--select` value for the model; `None` for the whole project.
    pub fn selection(self, model: &str) -> Option<String> {
        match self {
            DbtCommand::BuildModel | DbtCommand::RunModel | DbtCommand::TestModel => {
                Some(model.to_string())
            }
            DbtCommand::BuildWithUpstream => Some(format!("+{model}")),
            DbtCommand::BuildWithDownstream => Some(format!("{model}+")),
            DbtCommand::BuildWithBoth => Some(format!("+{model}+")),
            DbtCommand::BuildProject => None,
        }
    }
}

/// What dbt S2 reads the project with, as the command line gives it to dbt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectSettings {
    pub target: Option<String>,
    pub profiles_dir: Option<String>,
    pub vars: Option<String>,
}

const SELECTION_FLAGS: [&str; 4] = ["--select", "-s", "--models", "-m"];

/// The arguments after the program: the command and its selection, the project
/// settings, then `build_args`. A flag of `build_args` replaces the same flag of the
/// settings; one that selects is left out, the selection being the command's.
pub fn compose_arguments(
    command: DbtCommand,
    model: Option<&str>,
    settings: &ProjectSettings,
    build_args: &[String],
) -> Vec<String> {
    let user_args = drop_selection(build_args);
    let user_flags: Vec<String> = user_args
        .iter()
        .filter(|argument| argument.starts_with('-'))
        .map(|argument| name_flag(argument).to_string())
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
    std::iter::once(command.verb().to_string())
        .chain(
            selection
                .into_iter()
                .flat_map(|value| ["--select".to_string(), value]),
        )
        .chain(ours.flat_map(|(flag, value)| [flag.to_string(), value]))
        .chain(user_args)
        .collect()
}

/// The long name of a flag, without a value given with `=`.
fn name_flag(argument: &str) -> &str {
    let name = argument.split('=').next().unwrap_or(argument);
    match name {
        "-t" => "--target",
        other => other,
    }
}

fn drop_selection(build_args: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut in_selection = false;
    for argument in build_args {
        let flag = argument.starts_with('-').then(|| name_flag(argument));
        match flag {
            Some(name) if SELECTION_FLAGS.contains(&name) => {
                in_selection = !argument.contains('=');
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
