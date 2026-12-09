//! `dbt-s2 relations`: where each model lives under a target, from the project resolved
//! without rendering it. The editor and `preview --fallback-target` read it from a
//! child process, because the engine holds one project per process.

use crate::exit::Exit;
use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use miette::IntoDiagnostic;
use s2_catalog::RelationKey;
use s2_engine::{
    ConnectionStatus, EngineProject, RelationNames, prepare_default_cache_dir,
};
use s2_live::SharedBuild;
use s2_lsp::SharedBuildError;
use s2_project::NodeId;
use s2_warehouse::{ConnectionDetails, Secret, SettingValue};
use serde_json::{Map, Value, json};

use crate::cli::{Cli, RelationsArgs, RelationsOutputArg};
use crate::source::{engine_messages, prepare_engine_options};

pub fn run_relations(cli: &Cli, args: &RelationsArgs) -> miette::Result<Exit> {
    if args.output == RelationsOutputArg::Editor && std::io::stdout().is_terminal() {
        eprintln!(
            "Error: --output editor is for dbt S2's own server: it prints the password \
             of the target's connection. Use --output json."
        );
        return Ok(Exit::Usage);
    }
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
    if args.output == RelationsOutputArg::Editor {
        let (names, connection) = engine.resolve_target().into_diagnostic()?;
        let mut json = render_relations(names);
        json["connection"] = render_connection(&connection);
        sayln!("{json}");
        return Ok(Exit::Done);
    }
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
        RelationsOutputArg::Json | RelationsOutputArg::Editor => {
            sayln!("{}", render_relations(names));
        }
    }
    Ok(Exit::Done)
}

/// `{"target": …, "relations": {<unique id>: {"database": …, "table": …}}}`.
fn render_relations(names: RelationNames) -> Value {
    let relations: Map<String, Value> = names
        .relations
        .into_iter()
        .map(|(id, relation)| {
            let place = json!({"database": relation.database, "table": relation.table});
            (id.0, place)
        })
        .collect();
    json!({"target": names.target, "relations": relations})
}

/// Where live mode would connect, every setting with its kind; a secret in the clear,
/// because the server that reads it connects with it.
fn render_connection(connection: &ConnectionStatus) -> Value {
    match connection {
        ConnectionStatus::Ready(details) => {
            let settings: Map<String, Value> = details
                .settings()
                .map(|(key, value)| {
                    let value = match value {
                        SettingValue::Text(text) => json!({"text": text}),
                        SettingValue::Number(number) => json!({"number": number}),
                        SettingValue::Flag(flag) => json!({"flag": flag}),
                        SettingValue::Secret(secret) => {
                            json!({"secret": secret.expose()})
                        }
                    };
                    (key.to_string(), value)
                })
                .collect();
            json!({
                "kind": "ready",
                "profile": details.profile(),
                "target": details.target(),
                "settings": settings,
            })
        }
        ConnectionStatus::NeedsVariables(variables) => {
            json!({"kind": "needsVariables", "variables": variables})
        }
        ConnectionStatus::NotSingleStore {
            profile,
            target,
            adapter_type,
        } => json!({
            "kind": "notSingleStore",
            "profile": profile,
            "target": target,
            "adapterType": adapter_type,
        }),
    }
}

/// The other way round; `None` when the child wrote something else.
fn read_connection(json: &Value) -> Option<ConnectionStatus> {
    let text = |key: &str| json[key].as_str().map(str::to_string);
    match json["kind"].as_str()? {
        "ready" => {
            let mut details = ConnectionDetails::for_target(
                json["profile"].as_str()?,
                json["target"].as_str()?,
            );
            for (key, value) in json["settings"].as_object()? {
                let value = match (
                    value["text"].as_str(),
                    value["number"].as_str(),
                    value["flag"].as_bool(),
                    value["secret"].as_str(),
                ) {
                    (Some(text), None, None, None) => {
                        SettingValue::Text(text.to_string())
                    }
                    (None, Some(number), None, None) => {
                        SettingValue::Number(number.to_string())
                    }
                    (None, None, Some(flag), None) => SettingValue::Flag(flag),
                    (None, None, None, Some(secret)) => {
                        SettingValue::Secret(Secret::new(secret))
                    }
                    _ => return None,
                };
                details = details.with_setting(key, value);
            }
            Some(ConnectionStatus::Ready(details))
        }
        "needsVariables" => {
            let variables = json["variables"]
                .as_array()?
                .iter()
                .map(|name| name.as_str().map(str::to_string))
                .collect::<Option<Vec<String>>>()?;
            Some(ConnectionStatus::NeedsVariables(variables))
        }
        "notSingleStore" => Some(ConnectionStatus::NotSingleStore {
            profile: text("profile")?,
            target: text("target")?,
            adapter_type: text("adapterType")?,
        }),
        _ => None,
    }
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

/// The child's output, or why there is none: it did not start, it ran past `limit` and
/// was killed, or `cancelled` turned true and it was killed.
fn run_within(
    command: &mut Command,
    limit: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Output, SharedBuildError> {
    if cancelled() {
        return Err(SharedBuildError::Cancelled);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| SharedBuildError::NotStarted {
            reason: error.to_string(),
        })?;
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
            return Err(SharedBuildError::NotRead {
                reason: error.to_string(),
            });
        }
    };
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if cancelled() => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SharedBuildError::Cancelled);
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
        return Err(SharedBuildError::TimedOut {
            seconds: limit.as_secs(),
        });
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
) -> Result<SharedBuild, SharedBuildError> {
    let json = run_relations_child(ask, "json", cancelled)?;
    read_relations(ask, &json)
}

/// As `read_shared_build`, with where live mode would connect under the target.
pub fn resolve_target(
    ask: &SharedBuildAsk,
    cancelled: &dyn Fn() -> bool,
) -> Result<(SharedBuild, ConnectionStatus), SharedBuildError> {
    let json = run_relations_child(ask, "editor", cancelled)?;
    let build = read_relations(ask, &json)?;
    let connection = read_connection(&json["connection"]).ok_or_else(|| {
        SharedBuildError::NoConnection {
            target: ask.target.to_string(),
        }
    })?;
    Ok((build, connection))
}

/// Runs the child and reads what it printed.
fn run_relations_child(
    ask: &SharedBuildAsk,
    output_name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, SharedBuildError> {
    let executable =
        std::env::current_exe().map_err(|error| SharedBuildError::NoProgram {
            reason: error.to_string(),
        })?;
    let mut command = Command::new(executable);
    command
        .arg("relations")
        .arg("--output")
        .arg(output_name)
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
    read_child_output(ask.target, &output)
}

/// The last line of JSON the child printed, or why it failed.
fn read_child_output(target: &str, output: &Output) -> Result<Value, SharedBuildError> {
    let said = last_line_of(&output.stderr);
    let failed = || SharedBuildError::Failed {
        target: target.to_string(),
        said: said.clone(),
    };
    if !output.status.success() {
        return Err(find_missing_target(&said)
            .map_or_else(failed, |(target, profile)| {
                SharedBuildError::NoSuchTarget { target, profile }
            }));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with('{'))
        .ok_or_else(failed)?;
    serde_json::from_str(line).map_err(|_| failed())
}

/// What the child said last, for the person who reads why it failed.
fn last_line_of(stderr: &[u8]) -> String {
    let said = String::from_utf8_lossy(stderr);
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    last.unwrap_or("dbt-s2 relations failed").trim().to_string()
}

/// The target and the profile of dbt's "target 'a' not found in profile 'b'".
fn find_missing_target(said: &str) -> Option<(String, String)> {
    let (before, after) = said.split_once("' not found in profile '")?;
    let (profile, _) = after.split_once('\'')?;
    let (_, target) = before.rsplit_once("target '")?;
    Some((target.to_string(), profile.to_string()))
}

fn read_relations(
    ask: &SharedBuildAsk,
    json: &Value,
) -> Result<SharedBuild, SharedBuildError> {
    let failed = || SharedBuildError::UnreadableList {
        target: ask.target.to_string(),
    };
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
        assert_eq!(stopped, SharedBuildError::Cancelled);
        assert_eq!(stopped.to_string(), "the look-up was cancelled");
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
        assert_eq!(stopped, SharedBuildError::TimedOut { seconds: 0 });
        assert_eq!(
            stopped.to_string(),
            "dbt-s2 relations gave no answer within 0 s and was stopped"
        );
        let mut quick = Command::new("echo");
        quick.arg("{}");
        let output = run_within(&mut quick, Duration::from_secs(5), &|| false).unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "{}\n");
    }

    #[test]
    fn a_missing_target_is_told_by_its_name_and_its_profile() {
        let said = "Error:   \u{d7} dbt could not compile /home/me/shop: target 'nope' \
                    not found in profile 'live_shop'";
        assert_eq!(
            find_missing_target(said),
            Some(("nope".to_string(), "live_shop".to_string()))
        );
        let failure = SharedBuildError::NoSuchTarget {
            target: "nope".to_string(),
            profile: "live_shop".to_string(),
        };
        assert_eq!(
            failure.to_string(),
            "target nope not found in profile live_shop"
        );
    }

    #[test]
    fn another_failure_of_the_child_is_not_taken_for_a_missing_target() {
        for said in [
            "",
            "dbt-s2 relations failed",
            "Profile 'live_shop' not found in profiles.yml",
            "target 'run' in profile 'live_shop' must be a mapping",
            "' not found in profile '",
        ] {
            assert_eq!(find_missing_target(said), None, "{said}");
        }
    }

    fn child_output(code: i32, stdout: &str, stderr: &str) -> Output {
        use std::os::unix::process::ExitStatusExt;
        Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn a_child_that_failed_on_a_missing_target_is_told_by_the_target_and_the_profile() {
        let stderr = "Error:   \u{d7} dbt could not compile /home/me/shop: target 'nope' \
                      not found in profile 'live_shop'\n\n";
        let failure = read_child_output("nope", &child_output(1, "", stderr));
        let failure = failure.unwrap_err();
        assert_eq!(
            failure,
            SharedBuildError::NoSuchTarget {
                target: "nope".to_string(),
                profile: "live_shop".to_string(),
            }
        );
        assert!(
            !failure.to_string().contains("could not compile"),
            "{failure}"
        );
    }

    #[test]
    fn another_failure_of_the_child_keeps_its_last_line() {
        let stderr =
            "warning: first\nError: dbt could not compile /home/me/shop: oops\n";
        let failure = read_child_output("run", &child_output(1, "", stderr));
        assert_eq!(
            failure.unwrap_err().to_string(),
            "cannot resolve the project under target run: Error: dbt could not compile \
             /home/me/shop: oops"
        );
    }

    #[test]
    fn a_child_that_printed_no_json_failed_with_its_last_words() {
        let failure = read_child_output("run", &child_output(0, "no json here\n", ""));
        assert_eq!(
            failure.unwrap_err(),
            SharedBuildError::Failed {
                target: "run".to_string(),
                said: "dbt-s2 relations failed".to_string(),
            }
        );
    }

    #[test]
    fn the_last_line_of_json_the_child_printed_is_read() {
        let stdout = "debug:warning=noise\n{\"target\":\"run\"}\n";
        let read = read_child_output("run", &child_output(0, stdout, ""));
        assert_eq!(read.unwrap(), json!({"target": "run"}));
    }

    #[test]
    fn the_last_line_the_child_wrote_is_what_its_failure_says() {
        let stderr = b"warning: first\nError: second\n\n  \n";
        assert_eq!(last_line_of(stderr), "Error: second");
        assert_eq!(last_line_of(b""), "dbt-s2 relations failed");
    }

    #[test]
    fn the_server_reads_back_the_connection_the_child_wrote() {
        let details = ConnectionDetails::for_target("shop", "prod")
            .with_setting("host", SettingValue::Text("s2.example".to_string()))
            .with_setting("port", SettingValue::Number("3307".to_string()))
            .with_setting("password", SettingValue::Text("p4ss".to_string()))
            .with_setting("ssl_disable", SettingValue::Flag(false));
        let statuses = [
            ConnectionStatus::Ready(details),
            ConnectionStatus::NeedsVariables(vec!["S2_PASSWORD".to_string()]),
            ConnectionStatus::NotSingleStore {
                profile: "shop".to_string(),
                target: "prod".to_string(),
                adapter_type: "postgres".to_string(),
            },
        ];
        for status in statuses {
            let written = render_connection(&status);
            let line = serde_json::to_string(&written).unwrap();
            let read = read_connection(&serde_json::from_str(&line).unwrap());
            assert_eq!(read.as_ref(), Some(&status), "{line}");
        }
        let ready = render_connection(&ConnectionStatus::Ready(
            ConnectionDetails::for_target("shop", "prod")
                .with_setting("password", SettingValue::Text("p4ss".to_string())),
        ));
        assert_eq!(ready["settings"]["password"], json!({"secret": "p4ss"}));
    }

    #[test]
    fn a_connection_the_server_cannot_read_is_none() {
        for written in [
            json!(null),
            json!({"kind": "elsewhere"}),
            json!({"kind": "ready", "profile": "shop", "target": "prod"}),
            json!({"kind": "ready", "profile": "shop", "target": "prod",
                   "settings": {"host": {"text": "a", "number": "1"}}}),
            json!({"kind": "needsVariables", "variables": [1]}),
        ] {
            assert_eq!(read_connection(&written), None, "{written}");
        }
    }
}
