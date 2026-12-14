//! The commands that run dbt and the command line each one composes: the seven of the
//! editor, and the seven that run what changed since a checkpoint.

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
    /// The modified nodes with one verb of dbt; `ModifiedClone` is the step before it
    /// that clones what they read.
    ModifiedBuild,
    ModifiedRun,
    ModifiedTest,
    ModifiedSeed,
    ModifiedSnapshot,
    ModifiedCompile,
    ModifiedClone,
}

impl DbtCommand {
    /// The seven commands of the editor.
    pub const ALL: [DbtCommand; 7] = [
        DbtCommand::BuildModel,
        DbtCommand::BuildWithUpstream,
        DbtCommand::BuildWithDownstream,
        DbtCommand::BuildWithBoth,
        DbtCommand::RunModel,
        DbtCommand::TestModel,
        DbtCommand::BuildProject,
    ];

    /// The seven commands of the modified nodes.
    pub const MODIFIED: [DbtCommand; 7] = [
        DbtCommand::ModifiedBuild,
        DbtCommand::ModifiedRun,
        DbtCommand::ModifiedTest,
        DbtCommand::ModifiedSeed,
        DbtCommand::ModifiedSnapshot,
        DbtCommand::ModifiedCompile,
        DbtCommand::ModifiedClone,
    ];

    pub fn is_modified(self) -> bool {
        DbtCommand::MODIFIED.contains(&self)
    }

    pub fn title(self) -> &'static str {
        match self {
            DbtCommand::BuildModel => "Build Model",
            DbtCommand::BuildWithUpstream => "Build with Upstream",
            DbtCommand::BuildWithDownstream => "Build with Downstream",
            DbtCommand::BuildWithBoth => "Build with Both",
            DbtCommand::RunModel => "Run Model",
            DbtCommand::TestModel => "Test Model",
            DbtCommand::BuildProject => "Build Project",
            DbtCommand::ModifiedBuild => "Build Modified",
            DbtCommand::ModifiedRun => "Run Modified",
            DbtCommand::ModifiedTest => "Test Modified",
            DbtCommand::ModifiedSeed => "Seed Modified",
            DbtCommand::ModifiedSnapshot => "Snapshot Modified",
            DbtCommand::ModifiedCompile => "Compile Modified",
            DbtCommand::ModifiedClone => "Clone Upstream of Modified",
        }
    }

    /// dbt's own subcommand.
    pub fn verb(self) -> &'static str {
        match self {
            DbtCommand::RunModel | DbtCommand::ModifiedRun => "run",
            DbtCommand::TestModel | DbtCommand::ModifiedTest => "test",
            DbtCommand::ModifiedSeed => "seed",
            DbtCommand::ModifiedSnapshot => "snapshot",
            DbtCommand::ModifiedCompile => "compile",
            DbtCommand::ModifiedClone => "clone",
            DbtCommand::BuildModel
            | DbtCommand::BuildWithUpstream
            | DbtCommand::BuildWithDownstream
            | DbtCommand::BuildWithBoth
            | DbtCommand::BuildProject
            | DbtCommand::ModifiedBuild => "build",
        }
    }

    /// The `--select` value for the model; `None` for the whole project. The name of a
    /// model that [`compose_arguments`] refuses is left as it is.
    pub fn selection(self, model: &str) -> Option<String> {
        match self {
            DbtCommand::BuildModel | DbtCommand::RunModel | DbtCommand::TestModel => {
                Some(spell_name(model))
            }
            DbtCommand::BuildWithUpstream => Some(format!("+{}", spell_name(model))),
            DbtCommand::BuildWithDownstream => Some(format!("{}+", spell_name(model))),
            DbtCommand::BuildWithBoth => Some(format!("+{}+", spell_name(model))),
            // The whole project, and the modified commands, which select a list of
            // nodes: [`plan_modified_steps`].
            DbtCommand::BuildProject
            | DbtCommand::ModifiedBuild
            | DbtCommand::ModifiedRun
            | DbtCommand::ModifiedTest
            | DbtCommand::ModifiedSeed
            | DbtCommand::ModifiedSnapshot
            | DbtCommand::ModifiedCompile
            | DbtCommand::ModifiedClone => None,
        }
    }
}

/// Whether a run builds incremental models and seeds on what is there, or from scratch
/// (`--full-refresh`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Refresh {
    #[default]
    Normal,
    Full,
}

impl Refresh {
    pub fn is_normal(&self) -> bool {
        *self == Refresh::Normal
    }
}

/// A command of the editor as the user chose it: the command, and whether it rebuilds
/// from scratch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunChoice {
    pub command: DbtCommand,
    pub refresh: Refresh,
}

impl From<DbtCommand> for RunChoice {
    fn from(command: DbtCommand) -> RunChoice {
        RunChoice {
            command,
            refresh: Refresh::Normal,
        }
    }
}

impl RunChoice {
    /// `Build Model stg_orders`, `Build with Downstream stg_orders (full refresh)`.
    pub fn write_title(&self, model: Option<&str>) -> String {
        let title = match model {
            Some(model) => format!("{} {model}", self.command.title()),
            None => self.command.title().to_string(),
        };
        match self.refresh {
            Refresh::Normal => title,
            Refresh::Full => format!("{title} (full refresh)"),
        }
    }
}

/// The verbs of dbt that take `--full-refresh`: `build` and `run` here (`dbt test` does
/// not).
fn takes_full_refresh(command: DbtCommand) -> bool {
    matches!(command.verb(), "build" | "run")
}

/// The flag of a full refresh, and its short form.
const FULL_REFRESH_FLAGS: [&str; 2] = ["--full-refresh", "-f"];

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
/// settings, then `build_args`, and `--full-refresh` last for a full refresh that
/// `build_args` does not already ask for. A flag of `build_args` replaces the same flag
/// of the settings; one that selects is left out, the selection being the command's. A
/// model that dbt cannot be told to select alone is refused, and so is a full refresh of
/// a command whose verb does not take it.
pub fn compose_arguments(
    choice: impl Into<RunChoice>,
    model: Option<&str>,
    settings: &ProjectSettings,
    build_args: &[String],
) -> Result<Vec<String>, String> {
    let RunChoice { command, refresh } = choice.into();
    if command.is_modified() {
        return Err(format!(
            "{} selects the modified nodes: it is planned, not composed from a model.",
            command.title()
        ));
    }
    if let Some(refusal) = model.and_then(refuse_name) {
        return Err(refusal);
    }
    if refresh == Refresh::Full && !takes_full_refresh(command) {
        return Err(format!(
            "dbt S2 cannot run {} with a full refresh: dbt {} does not take --full-refresh.",
            command.title(),
            command.verb()
        ));
    }
    let flags = SelectionFlags {
        select: model
            .and_then(|model| command.selection(model))
            .into_iter()
            .collect(),
        ..SelectionFlags::default()
    };
    let mut arguments =
        compose_selection_arguments(command.verb(), &flags, settings, build_args);
    let asked = arguments
        .iter()
        .any(|argument| FULL_REFRESH_FLAGS.contains(&argument.as_str()));
    if refresh == Refresh::Full && !asked {
        arguments.push(FULL_REFRESH_FLAGS[0].to_string());
    }
    Ok(arguments)
}

/// How a run of dbt reads the state of an earlier run, its `manifest.json` in a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StateFlags {
    #[default]
    Unused,
    /// `--state`: for `state:modified`, or for a clone.
    Read { path: String },
    /// `--defer --state`: a node not selected is read from the state's schema.
    Defer { path: String },
}

/// What one run of dbt selects, besides the project settings and the user's arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionFlags {
    /// The values of `--select`; no `--select` when there are none.
    pub select: Vec<String>,
    /// The values of `--exclude`.
    pub exclude: Vec<String>,
    pub state: StateFlags,
}

/// The arguments after the program: `verb`, the selection and the state, the project
/// settings, then `build_args`. A flag of `build_args` replaces the same flag of the
/// settings and of the state (`--state`, `--defer`, `--no-defer`); one that selects is
/// left out, the selection being ours.
pub fn compose_selection_arguments(
    verb: &str,
    flags: &SelectionFlags,
    settings: &ProjectSettings,
    build_args: &[String],
) -> Vec<String> {
    let user_args = drop_selection(build_args);
    let user_flags: Vec<String> = user_args
        .iter()
        .filter(|argument| argument.starts_with('-'))
        .map(|argument| read_flag(argument).0.to_string())
        .collect();
    let user_has =
        |names: &[&str]| user_flags.iter().any(|user| names.contains(&user.as_str()));
    let (defer, state) = match &flags.state {
        StateFlags::Unused => (false, None),
        StateFlags::Read { path } => (false, Some(path)),
        StateFlags::Defer { path } => (true, Some(path)),
    };
    let state_flags = [
        (defer && !user_has(&["--defer", "--no-defer"]))
            .then(|| vec!["--defer".to_string()]),
        state
            .filter(|_| !user_has(&["--state"]))
            .map(|path| vec!["--state".to_string(), path.clone()]),
    ];
    let settings_flags = [
        ("--target", settings.target.as_ref()),
        ("--profiles-dir", settings.profiles_dir.as_ref()),
        ("--vars", settings.vars.as_ref()),
    ];
    let ours = settings_flags
        .into_iter()
        .filter_map(|(flag, value)| Some((flag, value?.clone())))
        .filter(|(flag, _)| !user_flags.iter().any(|user| user == flag));
    let listed = |flag: &str, values: &[String]| {
        (!values.is_empty())
            .then(|| std::iter::once(flag.to_string()).chain(values.iter().cloned()))
            .into_iter()
            .flatten()
            .collect::<Vec<String>>()
    };
    std::iter::once(verb.to_string())
        .chain(listed("--select", &flags.select))
        .chain(listed("--exclude", &flags.exclude))
        .chain(state_flags.into_iter().flatten().flatten())
        .chain(ours.flat_map(|(flag, value)| [flag.to_string(), value]))
        .chain(user_args)
        .collect()
}

/// What the modified nodes are run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifiedScope {
    /// Every listed node.
    All,
    /// The one node listed.
    One,
    /// What dbt itself finds modified (`state:modified`), and what lies between. A run
    /// of it names none; a clone before it names the members of the chain.
    Chain,
}

/// What a run of the modified nodes does about what they read and have not rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateMode {
    /// Nothing: dbt reads the schema of the target.
    None,
    /// `--defer --state`: dbt reads the state's schema.
    Defer,
    /// A `dbt clone` of the direct parents of what the nodes read, then the run.
    Clone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifiedVerb {
    Build,
    Run,
    Test,
    Seed,
    Snapshot,
    Compile,
}

impl ModifiedVerb {
    pub fn command(self) -> DbtCommand {
        match self {
            ModifiedVerb::Build => DbtCommand::ModifiedBuild,
            ModifiedVerb::Run => DbtCommand::ModifiedRun,
            ModifiedVerb::Test => DbtCommand::ModifiedTest,
            ModifiedVerb::Seed => DbtCommand::ModifiedSeed,
            ModifiedVerb::Snapshot => DbtCommand::ModifiedSnapshot,
            ModifiedVerb::Compile => DbtCommand::ModifiedCompile,
        }
    }
}

/// What dbt `state:modified` selects, and what lies between two of those.
const MODIFIED_CHAIN: &str = "state:modified+,+state:modified";
/// What a clone of the chain falls back to when it is given no names: the direct
/// parents of the modified nodes (those of a node in between are missed).
const MODIFIED_PARENTS: &str = "1+state:modified";

/// One run of dbt of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModifiedStep {
    pub command: DbtCommand,
    pub flags: SelectionFlags,
}

impl ModifiedStep {
    pub fn compose(
        &self,
        settings: &ProjectSettings,
        build_args: &[String],
    ) -> Vec<String> {
        compose_selection_arguments(
            self.command.verb(),
            &self.flags,
            settings,
            build_args,
        )
    }

    /// The selection as the user reads it, without the state flags: what a run keeps,
    /// `a b c`, or `+a --exclude a` for a clone.
    pub fn write_selection(&self) -> String {
        let exclude = (!self.flags.exclude.is_empty())
            .then_some("--exclude")
            .into_iter()
            .chain(self.flags.exclude.iter().map(String::as_str));
        self.flags
            .select
            .iter()
            .map(String::as_str)
            .chain(exclude)
            .map(quote_shown)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The most nodes a plan names: a command line that names more does not start on every
/// system (Windows allows 32,767 characters), and the list is kept with the run.
pub const MOST_NAMED_NODES: usize = 500;

/// The runs of dbt for the modified nodes: one, or two when the mode clones, the clone
/// first. `selection` is the names of the nodes, for `All` and `One`; `Chain` leaves the
/// run to dbt (`state:modified+,+state:modified`), and only its clone uses the names:
/// those of the chain's members, because dbt has no selector for the direct parents of
/// an intersection (without names the clone takes the parents of the modified nodes).
/// A clone reads the direct parents (`1+`) of each node, the nodes themselves excluded.
/// `state_path` is the folder of the state's `manifest.json`, as dbt is given it.
/// Refused: a name dbt cannot be told to select alone, no node, two nodes for `One`,
/// more than [`MOST_NAMED_NODES`] names, and no state folder where the plan reads state.
pub fn plan_modified_steps(
    scope: ModifiedScope,
    mode: StateMode,
    verb: ModifiedVerb,
    selection: &[String],
    state_path: Option<&str>,
) -> Result<Vec<ModifiedStep>, String> {
    let reads_state = scope == ModifiedScope::Chain || mode != StateMode::None;
    let path = match (reads_state, state_path.filter(|path| !path.is_empty())) {
        (true, None) => {
            return Err("dbt S2: name the folder of the state to compare with.".into());
        }
        (_, path) => path.map(str::to_string),
    };
    let state = |path: &Option<String>| match (path, mode) {
        (Some(path), StateMode::Defer) => StateFlags::Defer { path: path.clone() },
        (Some(path), _) => StateFlags::Read { path: path.clone() },
        (None, _) => StateFlags::Unused,
    };
    let names: Vec<String> = match scope {
        ModifiedScope::Chain if mode != StateMode::Clone || selection.is_empty() => {
            Vec::new()
        }
        ModifiedScope::Chain | ModifiedScope::All | ModifiedScope::One => {
            if selection.is_empty() {
                return Err("dbt S2: there is no modified node to run.".into());
            }
            if scope == ModifiedScope::One && selection.len() != 1 {
                return Err("dbt S2: name one node, not several.".into());
            }
            if selection.len() > MOST_NAMED_NODES {
                return Err(match scope {
                    ModifiedScope::Chain => format!(
                        "dbt S2: {} nodes in the chain are too many to clone by name on \
                         one command line (at most {MOST_NAMED_NODES}). Use the mode None \
                         or Defer, which leave the chain to dbt.",
                        selection.len()
                    ),
                    _ => format!(
                        "dbt S2: {} modified nodes are too many to name on one command \
                         line (at most {MOST_NAMED_NODES}). Choose the chain scope, and \
                         dbt finds them itself from the state folder.",
                        selection.len()
                    ),
                });
            }
            if let Some(refusal) = selection.iter().find_map(|name| refuse_name(name)) {
                return Err(refusal);
            }
            selection.iter().map(|name| spell_name(name)).collect()
        }
    };
    let parents = |names: &[String]| -> Vec<String> {
        names.iter().map(|name| format!("1+{name}")).collect()
    };
    let (clone_select, clone_exclude, run_select) = match scope {
        ModifiedScope::Chain if names.is_empty() => (
            vec![MODIFIED_PARENTS.to_string()],
            vec![MODIFIED_CHAIN.to_string()],
            vec![MODIFIED_CHAIN.to_string()],
        ),
        ModifiedScope::Chain => (
            parents(&names),
            vec![MODIFIED_CHAIN.to_string()],
            vec![MODIFIED_CHAIN.to_string()],
        ),
        ModifiedScope::All | ModifiedScope::One => {
            (parents(&names), names.clone(), names)
        }
    };
    let run_state = match (scope, mode) {
        (ModifiedScope::Chain, _) | (_, StateMode::Defer) => state(&path),
        (_, StateMode::None | StateMode::Clone) => StateFlags::Unused,
    };
    let run = ModifiedStep {
        command: verb.command(),
        flags: SelectionFlags {
            select: run_select,
            exclude: Vec::new(),
            state: run_state,
        },
    };
    let clone = (mode == StateMode::Clone).then(|| ModifiedStep {
        command: DbtCommand::ModifiedClone,
        flags: SelectionFlags {
            select: clone_select,
            exclude: clone_exclude,
            state: state(&path),
        },
    });
    Ok(clone.into_iter().chain([run]).collect())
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
