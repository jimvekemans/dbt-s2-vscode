//! `dbt-s2 relations`: where each model lives under a target, from the project resolved
//! without rendering it. The editor and `preview --fallback-target` read it from a
//! child process, because the engine holds one project per process.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use miette::IntoDiagnostic;
use s2_catalog::RelationKey;
use s2_engine::{EngineProject, prepare_default_cache_dir};
use s2_live::SharedBuild;
use s2_project::NodeId;
use serde_json::{Map, Value, json};

use crate::cli::{Cli, RelationsArgs, RelationsOutputArg};
use crate::source::{engine_messages, prepare_engine_options};

pub fn run_relations(cli: &Cli, args: &RelationsArgs) -> miette::Result<ExitCode> {
    let mut engine_args = args.engine.clone();
    if engine_args.cache_dir.is_none() {
        let target = engine_args.target.as_deref().unwrap_or("default");
        engine_args.cache_dir = Some(prepare_relations_cache_dir(
            &prepare_default_cache_dir(&args.project),
            target,
        ));
    }
    let options = prepare_engine_options(&engine_args, &args.project)
        .messages(engine_messages(cli));
    let mut engine = EngineProject::open(options).into_diagnostic()?;
    let names = engine.list_relation_names().into_diagnostic()?;
    match args.output {
        RelationsOutputArg::Text => {
            let width = names
                .relations
                .keys()
                .map(|id| id.0.len())
                .max()
                .unwrap_or_default();
            for (id, relation) in &names.relations {
                println!("{:<width$}  {}.{}", id.0, relation.database, relation.table);
            }
        }
        RelationsOutputArg::Json => {
            let relations: Map<String, Value> = names
                .relations
                .into_iter()
                .map(|(id, relation)| {
                    let place =
                        json!({"database": relation.database, "table": relation.table});
                    (id.0, place)
                })
                .collect();
            let json = json!({"target": names.target, "relations": relations});
            println!("{json}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// A cache folder of its own per target, so the child never writes where the project
/// served from it does.
pub fn prepare_relations_cache_dir(cache_dir: &Path, target: &str) -> PathBuf {
    let safe: String = target
        .chars()
        .map(|character| match character.is_ascii_alphanumeric() {
            true => character,
            false => '_',
        })
        .collect();
    cache_dir.join("relations").join(safe)
}

/// What `dbt-s2 relations --output json` needs to resolve the same project.
#[derive(Debug, Clone)]
pub struct SharedBuildAsk<'a> {
    pub project_dir: &'a Path,
    pub profiles_dir: Option<&'a Path>,
    pub vars: Option<&'a str>,
    pub target: &'a str,
    pub cache_dir: &'a Path,
}

/// Runs `dbt-s2 relations` for the target as a child of this process.
pub fn read_shared_build(ask: &SharedBuildAsk) -> Result<SharedBuild, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("cannot find the dbt-s2 program: {error}"))?;
    let mut command = Command::new(executable);
    command
        .arg("relations")
        .arg("--output")
        .arg("json")
        .arg("--target")
        .arg(ask.target)
        .arg("--project")
        .arg(ask.project_dir)
        .arg("--cache-dir")
        .arg(prepare_relations_cache_dir(ask.cache_dir, ask.target))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(profiles_dir) = ask.profiles_dir {
        command.arg("--profiles-dir").arg(profiles_dir);
    }
    if let Some(vars) = ask.vars {
        command.arg("--vars").arg(vars);
    }
    let output = command
        .output()
        .map_err(|error| format!("cannot start dbt-s2 relations: {error}"))?;
    let failed = || {
        let said = String::from_utf8_lossy(&output.stderr);
        let last = said.lines().rev().find(|line| !line.trim().is_empty());
        format!(
            "cannot resolve the project under target {}: {}",
            ask.target,
            last.unwrap_or("dbt-s2 relations failed").trim()
        )
    };
    if !output.status.success() {
        return Err(failed());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with('{'))
        .ok_or_else(failed)?;
    let json: Value = serde_json::from_str(line).map_err(|_| failed())?;
    let entries = json["relations"].as_object().ok_or_else(failed)?;
    let mut relations = BTreeMap::new();
    for (id, place) in entries {
        let (Some(database), Some(table)) =
            (place["database"].as_str(), place["table"].as_str())
        else {
            return Err(failed());
        };
        relations.insert(NodeId(id.clone()), RelationKey::new(database, table));
    }
    Ok(SharedBuild {
        target: ask.target.to_string(),
        relations,
    })
}
