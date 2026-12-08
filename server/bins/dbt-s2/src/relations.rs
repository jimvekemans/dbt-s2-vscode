//! `dbt-s2 relations`: where each model lives under a target, from the project resolved
//! without rendering it. The editor and `preview --fallback-target` read it from a
//! child process, because the engine holds one project per process.

use crate::exit::Exit;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use miette::IntoDiagnostic;
use s2_catalog::RelationKey;
use s2_engine::{EngineProject, prepare_default_cache_dir};
use s2_live::SharedBuild;
use s2_project::NodeId;
use serde_json::{Map, Value, json};

use crate::cli::{Cli, RelationsArgs, RelationsOutputArg};
use crate::source::{engine_messages, prepare_engine_options};

pub fn run_relations(cli: &Cli, args: &RelationsArgs) -> miette::Result<Exit> {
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
                sayln!("{:<width$}  {}.{}", id.0, relation.database, relation.table);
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
            sayln!("{json}");
        }
    }
    Ok(Exit::Done)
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

/// How long the child may take before it is stopped and counts as failed.
const RELATIONS_TIME_LIMIT: Duration = Duration::from_secs(30);

const LOOK_UP_CANCELLED: &str = "the look-up was cancelled";

/// The child's output, or why there is none: it did not start, it ran past `limit` and
/// was killed, or `cancelled` turned true and it was killed.
fn run_within(
    command: &mut Command,
    limit: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Output, String> {
    if cancelled() {
        return Err(LOOK_UP_CANCELLED.to_string());
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot start dbt-s2 relations: {error}"))?;
    let read_all = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::Builder::new().spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = read_all(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let stderr = read_all(child.stderr.take().map(|pipe| Box::new(pipe) as _));
    let (stdout, stderr) = match (stdout, stderr) {
        (Ok(stdout), Ok(stderr)) => (stdout, stderr),
        (Err(error), _) | (_, Err(error)) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("cannot read what dbt-s2 relations writes: {error}"));
        }
    };
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if cancelled() => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(LOOK_UP_CANCELLED.to_string());
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => break None,
        }
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "dbt-s2 relations gave no answer within {} s and was stopped",
            limit.as_secs()
        ));
    };
    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// Runs `dbt-s2 relations` for the target as a child of this process.
pub fn read_shared_build(
    ask: &SharedBuildAsk,
    cancelled: &dyn Fn() -> bool,
) -> Result<SharedBuild, String> {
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
        .arg(prepare_relations_cache_dir(ask.cache_dir, ask.target));
    if let Some(profiles_dir) = ask.profiles_dir {
        command.arg("--profiles-dir").arg(profiles_dir);
    }
    if let Some(vars) = ask.vars {
        command.arg("--vars").arg(vars);
    }
    let output = run_within(&mut command, RELATIONS_TIME_LIMIT, cancelled)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancel_stops_the_child_at_once() {
        let started = std::time::Instant::now();
        let mut slow = Command::new("sleep");
        slow.arg("10");
        let asked = started + Duration::from_millis(200);
        let cancelled = || std::time::Instant::now() >= asked;
        let stopped =
            run_within(&mut slow, Duration::from_secs(30), &cancelled).unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(stopped, "the look-up was cancelled");
        let mut before = Command::new("sleep");
        before.arg("10");
        let started = std::time::Instant::now();
        assert!(run_within(&mut before, Duration::from_secs(30), &|| true).is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_child_past_its_time_is_stopped() {
        let started = std::time::Instant::now();
        let mut slow = Command::new("sleep");
        slow.arg("10");
        let stopped =
            run_within(&mut slow, Duration::from_millis(200), &|| false).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(
            stopped,
            "dbt-s2 relations gave no answer within 0 s and was stopped"
        );
        let mut quick = Command::new("echo");
        quick.arg("{}");
        let output = run_within(&mut quick, Duration::from_secs(5), &|| false).unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "{}\n");
    }
}
