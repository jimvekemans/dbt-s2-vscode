//! How long the server takes from `initialized` to `ready` on a generated project of
//! 2,000 models whose sources declare 12,000 columns. A plain `main`, as in the other
//! sessions: the offline placeholders are set before any thread exists.

#[allow(dead_code)]
#[path = "support/generated.rs"]
mod generated;

use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use lsp_server::{Message, Notification, Request, RequestId, Response};
use s2_engine::{EngineOptions, gather_offline_environment};
use serde_json::{Value, json};

/// Debug build, a project of 2,000 models: about 3 s today. A start-up that reads
/// the text of a YAML again for every column of every source took 300 s.
const MOST_SECONDS: u64 = 40;

struct NeverConnector;

impl s2_lsp::WarehouseConnector for NeverConnector {
    fn connect(
        &self,
        _request: &s2_lsp::ConnectRequest,
    ) -> Result<std::sync::Arc<dyn s2_warehouse::Warehouse>, s2_warehouse::WarehouseError>
    {
        panic!("a session without live mode connected");
    }
}

fn main() {
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-startup-tests-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let project = scratch.join("project");
    generated::generate_project(
        &project,
        &generated::Size {
            models: 2_000,
            source_tables: 300,
            columns_per_table: 40,
        },
    );
    let placeholders =
        gather_offline_environment(&EngineOptions::for_project(&project))
            .expect("fixture environment");
    for placeholder in &placeholders {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(&placeholder.name, &placeholder.value)
        };
    }
    println!("\nrunning 1 test");
    let took = start_and_wait_until_ready(&scratch, &project, &placeholders);
    println!("    ready {:.1} s after `initialized`", took.as_secs_f64());
    let verdict = match took < Duration::from_secs(MOST_SECONDS) {
        true => "ok",
        false => "FAILED",
    };
    println!("test start_up_stays_fast_on_a_large_project ... {verdict}");
    let _ = std::fs::remove_dir_all(&scratch);
    println!(
        "\ntest result: {verdict}. {} passed; {} failed\n",
        usize::from(verdict == "ok"),
        usize::from(verdict != "ok")
    );
    if verdict != "ok" {
        std::process::exit(101);
    }
}

fn start_and_wait_until_ready(
    scratch: &std::path::Path,
    project: &std::path::Path,
    placeholders: &[s2_engine::EnvPlaceholder],
) -> Duration {
    let socket = scratch.join("lsp.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let placeholders = placeholders.to_vec();
    let server = std::thread::spawn(move || {
        let session = s2_lsp::connect_to_pipe(&socket).unwrap();
        let connector = std::sync::Arc::new(NeverConnector);
        session.serve(&placeholders, connector).unwrap();
    });
    let (stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(MOST_SECONDS * 3)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut writer = stream;
    let mut send = |message: Message| message.write(&mut writer).unwrap();
    let options = json!({
        "projectDir": project.display().to_string(),
        "cacheDir": scratch.join("cache").display().to_string(),
        "debounceMs": 50,
    });
    send(
        Request::new(
            RequestId::from(1),
            "initialize".to_string(),
            json!({"processId": null, "rootUri": null, "capabilities": {},
               "initializationOptions": options}),
        )
        .into(),
    );
    loop {
        match Message::read(&mut reader)
            .unwrap()
            .expect("the server hung up")
        {
            Message::Response(response) if response.id == RequestId::from(1) => break,
            _ => {}
        }
    }
    send(Notification::new("initialized".to_string(), json!({})).into());
    let started = Instant::now();
    let took = loop {
        let message = Message::read(&mut reader)
            .unwrap()
            .expect("the server hung up");
        match message {
            Message::Notification(note)
                if note.method == "dbtS2/status"
                    && matches!(
                        note.params["phase"].as_str(),
                        Some("ready" | "error")
                    ) =>
            {
                assert_eq!(note.params["phase"], "ready", "{}", note.params);
                break started.elapsed();
            }
            Message::Request(request) => {
                send(Response::new_ok(request.id, Value::Null).into());
            }
            _ => {}
        }
    };
    send(Request::new(RequestId::from(2), "shutdown".to_string(), Value::Null).into());
    loop {
        if let Message::Response(response) = Message::read(&mut reader)
            .unwrap()
            .expect("the server hung up")
            && response.id == RequestId::from(2)
        {
            break;
        }
    }
    send(Notification::new("exit".to_string(), Value::Null).into());
    server.join().unwrap();
    took
}
