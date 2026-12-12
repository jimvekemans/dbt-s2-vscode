//! The rules a command reads: built in, `dbt_s2.yml`, the workspace's
//! `.vscode/settings.json` and the command line, the most specific place last; and
//! `dbt-s2 rules`, which prints them.

use std::path::{Path, PathBuf};

use miette::miette;
use s2_refactor::{
    CustomRuleMode, ExtendsRoot, ImportSettings, ImportStyle, InForce, Place,
    PlaceKind, PlaceRules, PresetName, ProjectRule, RuleGroup, RulesInForce, ValueName,
    describe_rules_from, describe_rules_plainly, find_settings_json,
    read_project_file_in, read_settings_json, read_settings_scope_in,
};
use s2_sql::SqlText;
use serde_json::{Map, Value, json};

use crate::cli::{Cli, OutputFormat, RulesArgs, SettingsArg};
use crate::exit::Exit;

/// How the diagnostics of the editor name the problems of the project file.
const PROJECT_FILE_CODE: &str = "style-file";
const SETTINGS_FILE_CODE: &str = "settings-file";

/// A problem of a place that names rules: on its line in the project file, on the file
/// of the settings without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesProblemShown {
    place: Place,
    file: String,
    line: Option<u64>,
    column: Option<u64>,
    message: String,
}

impl RulesProblemShown {
    fn code(&self) -> &'static str {
        match self.place {
            Place::ProjectFile { .. } => PROJECT_FILE_CODE,
            _ => SETTINGS_FILE_CODE,
        }
    }

    fn describe_position(&self) -> String {
        match (self.line, self.column) {
            (Some(line), Some(column)) => format!("{}:{line}:{column}", self.file),
            (Some(line), None) => format!("{}:{line}", self.file),
            _ => self.file.clone(),
        }
    }

    /// `dbt_s2.yml:3:3  warning  style-file`, and the message under it.
    pub fn describe(&self) -> String {
        format!(
            "{}  warning  {}\n    {}\n",
            self.describe_position(),
            self.code(),
            self.message
        )
    }

    /// One shape for `dbt-s2 rules`, `lint` and `style`: the kind of place that said it
    /// and the file as texts name it (an extended file by its number).
    pub fn to_json(&self) -> Value {
        json!({
            "place": self.place.kind().id(),
            "file": self.file,
            "line": self.line,
            "column": self.column,
            "message": self.message,
        })
    }
}

/// What was read for one command: the rules in force, and the places they came from.
pub struct RulesRead {
    pub in_force: RulesInForce,
    /// `built in`, `dbt_s2.yml`, `.vscode/settings.json`, `the command line`.
    pub rules_from: Vec<String>,
    pub problems: Vec<RulesProblemShown>,
}

impl RulesRead {
    #[cfg(test)]
    pub fn only_built_in() -> RulesRead {
        RulesRead {
            in_force: RulesInForce::built_in(),
            rules_from: vec![PlaceKind::BuiltIn.describe().to_string()],
            problems: Vec::new(),
        }
    }

    /// `Rules: built in, dbt_s2.yml`, then a blank line.
    pub fn describe_places_read(&self) -> String {
        format!("{}\n\n", describe_rules_from(&self.rules_from))
    }

    pub fn problems_to_json(&self) -> Vec<Value> {
        self.problems
            .iter()
            .map(RulesProblemShown::to_json)
            .collect()
    }

    pub fn describe_problems(&self) -> String {
        self.problems
            .iter()
            .map(RulesProblemShown::describe)
            .collect()
    }
}

/// The settings file to read, and the name texts give it.
struct SettingsFile {
    path: PathBuf,
    shown: String,
}

/// Places 1, 3, 4 and 6 for a project (`None`: no folder to look in, as for `lint
/// --artifacts`), the command line's own place last. A settings file that cannot be read
/// stops the command: a pipeline that silently drops a team's rules is worse than one
/// that stops.
pub fn read_rules(
    project: Option<&Path>,
    settings: Option<&SettingsArg>,
    command_line: &PlaceRules,
) -> miette::Result<RulesRead> {
    let project_file = project.map(read_project_file_in);
    let settings_file = choose_settings_file(project, settings);
    let workspace = match &settings_file {
        Some(file) => {
            let named =
                read_settings_json(&file.path).map_err(|error| miette!("{error}"))?;
            // The same reader as the editor's, so the files that `extends` names are read
            // from the project's folder, inside its repository.
            let root = ExtendsRoot::of_project(project.unwrap_or(Path::new(".")));
            Some(read_settings_scope_in(
                &named,
                PlaceKind::WorkspaceSettings,
                &root,
            ))
        }
        None => None,
    };
    let mut in_force = RulesInForce::built_in();
    let mut rules_from = vec![PlaceKind::BuiltIn.describe().to_string()];
    let mut problems = Vec::new();
    if let Some(read) = project_file.as_ref().filter(|read| read.name.is_some()) {
        in_force = in_force.then(&read.file.rules);
        rules_from.push(read.name_or_default().as_str().to_string());
        problems.extend(describe_project_file_problems(read));
    }
    if let (Some(file), Some(workspace)) = (&settings_file, &workspace) {
        in_force = in_force.then(workspace);
        rules_from.push(file.shown.clone());
        problems.extend(workspace.problems.iter().map(|problem| RulesProblemShown {
            place: problem.place,
            file: file.shown.clone(),
            line: None,
            column: None,
            message: problem.message.clone(),
        }));
    }
    if command_line.names_anything() {
        in_force = in_force.then(command_line);
        rules_from.push(PlaceKind::CommandLine.describe().to_string());
    }
    // What is known only once every place is read: a name that no place defines, a `fix`
    // without a replacement. Each is shown once, where the place that said it is.
    let in_force = in_force.finalize();
    let settings_shown = settings_file.map(|file| file.shown);
    for problem in in_force.problems() {
        if problems
            .iter()
            .any(|shown| shown.message == problem.message)
        {
            continue;
        }
        problems.push(match problem.place {
            Place::ProjectFile { file, line } => RulesProblemShown {
                place: problem.place,
                file: file.as_str().to_string(),
                line: Some(u64::from(line)),
                column: None,
                message: problem.message.clone(),
            },
            place => RulesProblemShown {
                place,
                file: match place {
                    Place::Extended { .. } => place.describe(),
                    _ => settings_shown.clone().unwrap_or_else(|| place.describe()),
                },
                line: None,
                column: None,
                message: problem.message.clone(),
            },
        });
    }
    Ok(RulesRead {
        in_force,
        rules_from,
        problems,
    })
}

/// The problems of the project file read and of each other file that is not read, on
/// their lines.
fn describe_project_file_problems(
    read: &s2_refactor::ProjectFileRead,
) -> Vec<RulesProblemShown> {
    let Some(name) = read.name else {
        return Vec::new();
    };
    let text = SqlText::new(&read.text);
    let mut shown: Vec<RulesProblemShown> = read
        .file
        .problems
        .iter()
        .map(|problem| {
            let at = text.line_column(problem.span.start);
            RulesProblemShown {
                place: Place::ProjectFile {
                    file: name,
                    line: at.line as u32,
                },
                file: name.as_str().to_string(),
                line: Some(at.line),
                column: Some(at.column),
                message: problem.message.clone(),
            }
        })
        .collect();
    shown.extend(read.not_read.iter().map(|other| RulesProblemShown {
        place: Place::ProjectFile {
            file: other.name,
            line: 1,
        },
        file: other.name.as_str().to_string(),
        line: Some(1),
        column: Some(1),
        message: other.problem.message.clone(),
    }));
    shown
}

fn choose_settings_file(
    project: Option<&Path>,
    settings: Option<&SettingsArg>,
) -> Option<SettingsFile> {
    match settings {
        Some(SettingsArg::NoFile) => None,
        Some(SettingsArg::File(path)) => Some(SettingsFile {
            path: path.clone(),
            shown: path.display().to_string(),
        }),
        None => {
            let project = project?;
            let path = find_settings_json(project)?;
            let shown = name_found_settings_file(project, &path);
            Some(SettingsFile { path, shown })
        }
    }
}

/// `.vscode/settings.json` when it is the project's own, else `../.vscode/settings.json`
/// as far up as the file was found.
fn name_found_settings_file(project: &Path, found: &Path) -> String {
    let own = Path::new(".vscode").join("settings.json");
    let folder = found.parent().and_then(Path::parent);
    let steps_up = std::fs::canonicalize(project).ok().zip(folder).and_then(
        |(project, folder)| {
            project
                .strip_prefix(folder)
                .ok()
                .map(|below| below.components().count())
        },
    );
    match steps_up {
        Some(steps) => format!("{}{}", "../".repeat(steps), own.display()),
        None => found.display().to_string(),
    }
}

/// The command line's own place: `--skip` turns checks off, `--only` leaves the checks
/// it names on and turns every other off. A rule in both is off.
pub fn name_checks_on_the_command_line(
    skip: &[s2_lint::Rule],
    only: &[s2_lint::Rule],
) -> PlaceRules {
    use s2_refactor::RuleState;
    let mut place = PlaceRules::of(PlaceKind::CommandLine);
    if !only.is_empty() {
        for rule in s2_lint::Rule::ALL {
            let state = match only.contains(&rule) {
                true => RuleState::On,
                false => RuleState::Off,
            };
            place = place.name(ProjectRule::Check(rule), state);
        }
    }
    for rule in skip {
        place = place.name(ProjectRule::Check(*rule), RuleState::Off);
    }
    place
}

// ---- dbt-s2 rules ----------------------------------------------------------------

pub fn run_rules(cli: &Cli, args: &RulesArgs) -> miette::Result<Exit> {
    if !args.project.is_dir() {
        return Err(miette!("{} is not a folder", args.project.display()));
    }
    let nothing = PlaceRules::of(PlaceKind::CommandLine);
    let read = read_rules(
        Some(&args.project),
        args.settings.settings.as_ref(),
        &nothing,
    )?;
    match cli.format {
        OutputFormat::Text => say!(
            "{}",
            describe_rules_plainly(&read.in_force, &read.rules_from)
        ),
        OutputFormat::Json => sayln!("{:#}", rules_to_json(&read)),
    }
    Ok(Exit::Done)
}

fn rules_to_json(read: &RulesRead) -> Value {
    let rules: Vec<Value> = RuleGroup::ALL
        .into_iter()
        .flat_map(|group| {
            ProjectRule::all()
                .filter(move |rule| rule.group() == group)
                .map(move |rule| (group, rule))
        })
        .map(|(group, rule)| {
            let in_force = read.in_force.rule(rule);
            json!({
                "rule": rule.id(),
                "group": group.id(),
                "state": in_force.value().id(),
                "named_by": place_to_json(in_force.place()),
                "others": others_to_json(in_force, |state| json!(state.id())),
            })
        })
        .collect();
    let in_force = &read.in_force;
    let original = [
        value_to_json(ValueName::FinalCte, in_force.final_cte(), |name| {
            json!(name)
        }),
        value_to_json(ValueName::Imports, in_force.imports(), imports_to_json),
        value_to_json(
            ValueName::RemoveCommentsStartingWith,
            in_force.remove_comments_starting_with(),
            |texts| json!(texts),
        ),
        value_to_json(
            ValueName::AvoidFunctions,
            in_force.avoid_functions(),
            |functions| {
                Value::Array(
                    functions
                        .iter()
                        .map(|function| {
                            let mut entry = Map::new();
                            entry.insert("name".to_string(), json!(function.name));
                            if let Some(replacement) = &function.replacement {
                                entry.insert("use".to_string(), json!(replacement));
                            }
                            if let Some(reason) = &function.reason {
                                entry.insert("because".to_string(), json!(reason));
                            }
                            Value::Object(entry)
                        })
                        .collect(),
                )
            },
        ),
    ];
    // The values that came with the presets and `style:` keys of the house style: the
    // line that says each, as the text lists it.
    let expanded = ValueName::ALL
        .into_iter()
        .filter(|name| !name.is_original())
        .filter_map(|name| {
            in_force
                .option(name)
                .map(|found| value_to_json(name, found, |line| json!(line)))
        });
    let values: Vec<Value> = original.into_iter().chain(expanded).collect();
    json!({
        "rules_from": read.rules_from,
        "rules": rules,
        "values": values,
        "extends": extends_to_json(in_force),
        "custom_rules": custom_rules_to_json(in_force),
        "problems": read.problems_to_json(),
    })
}

/// What `extends:` brought in: the scope that wrote the entry, and the entry as written.
fn extends_to_json(in_force: &RulesInForce) -> Vec<Value> {
    in_force
        .extended()
        .iter()
        .map(|by| {
            let kind = match PresetName::parse(&by.entry) {
                Some(_) => "preset",
                None => "file",
            };
            json!({ "scope": by.scope.id(), "entry": by.entry, "kind": kind })
        })
        .collect()
}

/// The rules the project defines, shorthands included: each with its state, the place
/// that says it, and what it matches and writes.
fn custom_rules_to_json(in_force: &RulesInForce) -> Vec<Value> {
    in_force
        .custom_rules()
        .iter()
        .map(|rule| {
            let state = in_force.custom_state(rule.id());
            let spec = rule.spec();
            let mode = match rule.mode() {
                CustomRuleMode::Fix => "fix",
                CustomRuleMode::Decide => "decide",
            };
            let guards: Map<String, Value> = spec
                .guards
                .iter()
                .map(|(variable, guard)| (variable.clone(), json!(guard.id())))
                .collect();
            json!({
                "rule": rule.id().as_str(),
                "state": state.value().id(),
                "named_by": place_to_json(state.place()),
                "defined_in": place_to_json(in_force.value_places(defined_by(rule.id())).place),
                "others": others_to_json(&state, |state| json!(state.id())),
                "mode": mode,
                "summary": rule.summary(),
                "match": spec.pattern.as_str(),
                "replace": spec.replacement.as_ref().map(|text| text.as_str()),
                "where": guards,
                "because": spec.because,
            })
        })
        .collect()
}

/// The value of `style:` that defines a rule: the shorthands make their rules' ids.
fn defined_by(id: &s2_refactor::CustomRuleId) -> ValueName {
    match id.as_str() {
        name if name.starts_with("function-rename-") => ValueName::FunctionRenames,
        name if name.starts_with("type-rename-") => ValueName::TypeRenames,
        _ => ValueName::CustomRules,
    }
}

fn place_to_json(place: Place) -> Value {
    json!({ "place": place.kind().id(), "line": place.line() })
}

fn others_to_json<T: Clone + PartialEq>(
    in_force: &InForce<T>,
    to_json: impl Fn(&T) -> Value,
) -> Vec<Value> {
    in_force
        .overruled()
        .iter()
        .map(|said| {
            let mut other = place_to_json(said.place);
            other["state"] = to_json(&said.value);
            other
        })
        .collect()
}

fn value_to_json<T: Clone + PartialEq>(
    name: ValueName,
    in_force: &InForce<T>,
    to_json: impl Fn(&T) -> Value,
) -> Value {
    let others: Vec<Value> = in_force
        .overruled()
        .iter()
        .map(|said| {
            let mut other = place_to_json(said.place);
            other["in_force"] = to_json(&said.value);
            other
        })
        .collect();
    json!({
        "value": name.id(),
        "in_force": to_json(in_force.value()),
        "named_by": place_to_json(in_force.place()),
        "others": others,
    })
}

/// As the project file writes it.
fn imports_to_json(imports: &ImportSettings) -> Value {
    let mut entry = Map::new();
    let style = match imports.style {
        ImportStyle::Cte => "cte",
        ImportStyle::Macro => "macro",
    };
    entry.insert("style".to_string(), json!(style));
    if let Some(name) = &imports.macro_name {
        entry.insert("macro".to_string(), json!(name));
    }
    if let Some(call) = &imports.call {
        entry.insert("call".to_string(), json!(call));
    }
    let entries = [
        ("ref", &imports.entries.reference),
        ("source", &imports.entries.source),
    ];
    let named: Map<String, Value> = entries
        .into_iter()
        .filter_map(|(key, text)| {
            text.as_ref().map(|text| (key.to_string(), json!(text)))
        })
        .collect();
    if !named.is_empty() {
        entry.insert("entries".to_string(), Value::Object(named));
    }
    Value::Object(entry)
}
