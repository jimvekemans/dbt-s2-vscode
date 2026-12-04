//! Drives `dbt-s2 lsp` like the extension does and measures it: time to ready, then
//! definition and hover latency over sampled `alias.column` positions.
//!
//! `cargo run --release -p s2-lsp --example probe_latency -- <dbt-s2 binary>
//!  <project dir> [samples] [file:line:column ...]`
//!
//! Each `file:line:column` (project-relative, 1-based) is answered in full: column,
//! definition, hover.

use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lsp_server::{Message, Notification, Request, RequestId};
use serde_json::{Value, json};

struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: i32,
}

impl Client {
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        Message::from(Request::new(id.clone(), method.to_string(), params))
            .write(&mut self.writer)
            .unwrap();
        loop {
            match Message::read(&mut self.reader).unwrap().unwrap() {
                Message::Response(response) if response.id == id => {
                    return response.response_result.unwrap_or(Value::Null);
                }
                _ => {}
            }
        }
    }

    fn wait_for_ready(&mut self) -> Value {
        loop {
            if let Message::Notification(note) =
                Message::read(&mut self.reader).unwrap().unwrap()
                && note.method == "dbtS2/status"
            {
                let phase = note.params["phase"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                if phase != "indexing" {
                    return note.params;
                }
            }
        }
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let binary = PathBuf::from(&arguments[1]);
    let project = PathBuf::from(&arguments[2]).canonicalize().unwrap();
    let samples: usize = arguments
        .get(3)
        .and_then(|text| text.parse().ok())
        .unwrap_or(300);
    let socket =
        std::env::temp_dir().join(format!("dbt-s2-probe-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    let started = Instant::now();
    let mut server = Command::new(&binary)
        .arg("lsp")
        .arg(format!("--pipe={}", socket.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut client = Client {
        reader: BufReader::new(stream.try_clone().unwrap()),
        writer: stream,
        next_id: 0,
    };
    let options = json!({"projectDir": project.display().to_string()});
    client.request(
        "initialize",
        json!({"processId": null, "rootUri": null, "capabilities": {},
               "initializationOptions": options}),
    );
    Message::from(Notification::new("initialized".to_string(), json!({})))
        .write(&mut client.writer)
        .unwrap();
    let status = client.wait_for_ready();
    println!(
        "ready after {} ms: {} ({} models, {} columns)",
        started.elapsed().as_millis(),
        status["phase"],
        status["models"],
        status["columns"]
    );

    let positions = gather_positions(&project, samples);
    for (method, name) in [
        ("textDocument/definition", "definition"),
        ("textDocument/hover", "hover"),
    ] {
        let mut timings = Vec::new();
        let mut answered = 0;
        for (path, line, character) in &positions {
            let params = position_params(path, *line, *character);
            let started = Instant::now();
            let result = client.request(method, params);
            timings.push(started.elapsed());
            answered += usize::from(!result.is_null());
        }
        report(name, &mut timings, answered);
    }
    for spot in arguments.iter().skip(4) {
        answer_in_full(&mut client, &project, spot);
    }
    let _ = client.request("shutdown", Value::Null);
    let _ = Message::from(Notification::new("exit".to_string(), Value::Null))
        .write(&mut client.writer);
    let _ = server.wait();
    let _ = std::fs::remove_file(&socket);
}

fn report(name: &str, timings: &mut [Duration], answered: usize) {
    timings.sort();
    let median = timings[timings.len() / 2];
    let p95 = timings[timings.len() * 95 / 100];
    let worst = timings[timings.len() - 1];
    println!(
        "{name}: {} positions, {answered} answered; median {:.1} ms, p95 {:.1} ms, worst {:.1} ms",
        timings.len(),
        median.as_secs_f64() * 1000.0,
        p95.as_secs_f64() * 1000.0,
        worst.as_secs_f64() * 1000.0
    );
}

fn position_params(path: &Path, line: u32, character: u32) -> Value {
    json!({"textDocument": {"uri": format!("file://{}", path.display())},
           "position": {"line": line, "character": character},
           "context": {"includeDeclaration": false}})
}

/// `file:line:column`, 1-based; or `trace:<unique id>:<column>`.
fn answer_in_full(client: &mut Client, project: &Path, spot: &str) {
    if let Some(column) = spot.strip_prefix("trace:") {
        let (node, column) = column.rsplit_once(':').unwrap();
        let column = json!({"node": node, "display": node, "column": column});
        println!("\n== trace upstream of {node}.{}", column["column"]);
        print_upstream(client, &column, 1);
        return;
    }
    let mut parts = spot.rsplitn(3, ':');
    let column: u32 = parts.next().unwrap().parse().unwrap();
    let line: u32 = parts.next().unwrap().parse().unwrap();
    let path = project.join(parts.next().unwrap());
    let params = position_params(&path, line - 1, column - 1);
    println!("\n== {spot}");
    for method in [
        "dbtS2/columnAt",
        "textDocument/definition",
        "textDocument/hover",
    ] {
        let started = Instant::now();
        let result = client.request(method, params.clone());
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        println!("-- {method} ({elapsed:.1} ms)\n{result:#}");
    }
    let column_at = client.request("dbtS2/columnAt", params);
    for column in column_at["columns"].as_array().cloned().unwrap_or_default() {
        println!(
            "-- trace upstream of {}.{}",
            column["display"], column["column"]
        );
        print_upstream(client, &column, 1);
    }
}

/// The "Comes from" tree, level by level as the extension expands it.
fn print_upstream(client: &mut Client, column: &Value, depth: usize) {
    if depth > 8 {
        return;
    }
    let level = client.request(
        "dbtS2/traceLevel",
        json!({"column": column, "direction": "upstream"}),
    );
    if let Some(gap) = level["gap"].as_str() {
        println!("{}(gap) {gap}", "  ".repeat(depth));
    }
    for item in level["items"].as_array().cloned().unwrap_or_default() {
        let line = item["location"]["range"]["start"]["line"]
            .as_u64()
            .map_or(0, |line| line + 1);
        println!(
            "{}{} [{}] line {line}",
            "  ".repeat(depth),
            item["display"],
            item["label"]
        );
        if item["expandable"] == true {
            print_upstream(client, &item["column"], depth + 1);
        }
    }
}

/// The column part of `alias.column` in model files, spread over the project.
fn gather_positions(project: &Path, samples: usize) -> Vec<(PathBuf, u32, u32)> {
    let mut files = Vec::new();
    gather_sql_files(&project.join("models"), &mut files);
    files.sort();
    let mut all = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        for (line_index, line) in text.lines().enumerate() {
            let bytes = line.as_bytes();
            for (index, _) in line.match_indices('.') {
                let before = index.checked_sub(1).map(|at| bytes[at]);
                let after = bytes.get(index + 1);
                let is_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
                if before.is_some_and(is_name)
                    && after.is_some_and(|byte| is_name(*byte))
                {
                    let character = line[..index + 1].encode_utf16().count() as u32;
                    all.push((file.clone(), line_index as u32, character));
                }
            }
        }
    }
    let step = (all.len() / samples.max(1)).max(1);
    all.into_iter().step_by(step).take(samples).collect()
}

fn gather_sql_files(folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            gather_sql_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "sql") {
            files.push(path);
        }
    }
}
