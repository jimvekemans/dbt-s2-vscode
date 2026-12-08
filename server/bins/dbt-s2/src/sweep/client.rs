//! The editor's side of a session with the language server in this process: what it
//! sends, and what the server tells it without being asked.

use std::collections::HashMap;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use lsp_server::{Message, Notification, Request, RequestId, Response, ResponseError};
use s2_lsp::protocol::{StatusParams, StatusPhase, TextAnalysedParams, method};
use serde_json::{Value, json};

/// The server hung up: it ended, or a thread of it panicked past its guards.
#[derive(Debug)]
pub struct Stopped;

/// A message and when it arrived.
struct Arrival {
    at: Instant,
    message: Message,
}

pub struct Reply {
    pub result: Result<Value, ResponseError>,
    pub took: Duration,
}

/// What the server published last for a file.
#[derive(Debug, Clone)]
pub struct Published {
    pub version: Option<i32>,
    pub at: Instant,
    pub diagnostics: Vec<Value>,
}

pub struct Client {
    writer: UnixStream,
    arrivals: Receiver<Arrival>,
    next_id: i32,
    status: Option<StatusParams>,
    analysed: HashMap<String, (i32, Instant)>,
    published: HashMap<String, Published>,
}

impl Client {
    /// Reads from the stream on a thread of its own, so that a wait can end on time.
    pub fn start(stream: UnixStream) -> std::io::Result<Client> {
        let writer = stream.try_clone()?;
        let (sender, arrivals) = channel();
        std::thread::Builder::new()
            .name("dbt-s2-sweep-read".to_string())
            .spawn(move || {
                let mut reader = BufReader::new(stream);
                while let Ok(Some(message)) = Message::read(&mut reader) {
                    let arrival = Arrival {
                        at: Instant::now(),
                        message,
                    };
                    if sender.send(arrival).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Client {
            writer,
            arrivals,
            next_id: 0,
            status: None,
            analysed: HashMap::new(),
            published: HashMap::new(),
        })
    }

    fn write(&mut self, message: impl Into<Message>) -> Result<(), Stopped> {
        message.into().write(&mut self.writer).map_err(|_| Stopped)
    }

    pub fn tell(&mut self, method: &str, params: Value) -> Result<(), Stopped> {
        self.write(Notification::new(method.to_string(), params))
    }

    /// The reply, or `None` when none came within `limit`. A reply that comes later
    /// is dropped.
    pub fn ask(
        &mut self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Option<Reply>, Stopped> {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        let started = Instant::now();
        self.write(Request::new(id.clone(), method.to_string(), params))?;
        let deadline = started + limit;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            match self.arrivals.recv_timeout(wait) {
                Ok(Arrival {
                    at,
                    message:
                        Message::Response(Response {
                            id: found,
                            response_result,
                        }),
                }) if found == id => {
                    return Ok(Some(Reply {
                        result: response_result,
                        took: at.saturating_duration_since(started),
                    }));
                }
                Ok(arrival) => self.take_in(arrival)?,
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => return Err(Stopped),
            }
        }
    }

    /// Takes in what the server sends until `done`, or `limit` has passed; whether
    /// it was done.
    fn wait_until(
        &mut self,
        limit: Duration,
        done: impl Fn(&Client) -> bool,
    ) -> Result<bool, Stopped> {
        let deadline = Instant::now() + limit;
        while !done(self) {
            let wait = deadline.saturating_duration_since(Instant::now());
            match self.arrivals.recv_timeout(wait) {
                Ok(arrival) => self.take_in(arrival)?,
                Err(RecvTimeoutError::Timeout) => return Ok(false),
                Err(RecvTimeoutError::Disconnected) => return Err(Stopped),
            }
        }
        Ok(true)
    }

    fn take_in(&mut self, arrival: Arrival) -> Result<(), Stopped> {
        let Arrival { at, message } = arrival;
        match message {
            // The server asks the editor for nothing that matters here.
            Message::Request(request) => {
                self.write(Response::new_ok(request.id, Value::Null))
            }
            Message::Response(_) => Ok(()),
            Message::Notification(note) => {
                self.read_notification(at, note);
                Ok(())
            }
        }
    }

    fn read_notification(&mut self, at: Instant, note: Notification) {
        match note.method.as_str() {
            method::STATUS => {
                if let Ok(status) = serde_json::from_value::<StatusParams>(note.params)
                {
                    self.status = Some(status);
                }
            }
            method::TEXT_ANALYSED => {
                if let Ok(params) =
                    serde_json::from_value::<TextAnalysedParams>(note.params)
                {
                    self.analysed.insert(params.uri, (params.version, at));
                }
            }
            "textDocument/publishDiagnostics" => {
                let Some(uri) = note.params["uri"].as_str() else {
                    return;
                };
                let diagnostics = note.params["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let published = Published {
                    version: note.params["version"].as_i64().map(|v| v as i32),
                    at,
                    diagnostics,
                };
                self.published.insert(uri.to_string(), published);
            }
            _ => {}
        }
    }

    /// Waits for a status that comes after this call.
    pub fn forget_status(&mut self) {
        self.status = None;
    }

    /// The server's newest status once it is no longer reading the project.
    pub fn wait_until_read(
        &mut self,
        limit: Duration,
    ) -> Result<Option<StatusParams>, Stopped> {
        let read = |client: &Client| {
            client
                .status
                .as_ref()
                .is_some_and(|status| status.phase != StatusPhase::Indexing)
        };
        let done = self.wait_until(limit, read)?;
        Ok(self.status.clone().filter(|_| done))
    }

    pub fn open(
        &mut self,
        uri: &str,
        language: &str,
        text: &str,
    ) -> Result<(), Stopped> {
        self.analysed.remove(uri);
        self.published.remove(uri);
        self.tell(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri, "languageId": language, "version": 1, "text": text
            }}),
        )
    }

    pub fn change(
        &mut self,
        uri: &str,
        version: i32,
        text: &str,
    ) -> Result<(), Stopped> {
        self.tell(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": text}],
            }),
        )
    }

    pub fn close(&mut self, uri: &str) -> Result<(), Stopped> {
        self.tell(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        )
    }

    /// When the server had read `version` of the file and published its problems:
    /// the publication, else (for a file that is no model) the reading. `None` when it
    /// had not within `limit`.
    pub fn wait_for_diagnostics(
        &mut self,
        uri: &str,
        version: i32,
        limit: Duration,
    ) -> Result<Option<Instant>, Stopped> {
        let read = |client: &Client| {
            client
                .analysed
                .get(uri)
                .is_some_and(|(found, _)| *found >= version)
        };
        if !self.wait_until(limit, read)? {
            return Ok(None);
        }
        // Published right after the reading, by the same thread.
        let published = |client: &Client| client.find_published(uri, version).is_some();
        self.wait_until(PUBLISH_GRACE, published)?;
        let read_at = self.analysed.get(uri).map(|(_, at)| *at);
        Ok(self
            .find_published(uri, version)
            .map(|found| found.at)
            .or(read_at))
    }

    fn find_published(&self, uri: &str, version: i32) -> Option<&Published> {
        self.published
            .get(uri)
            .filter(|found| found.version.is_some_and(|found| found >= version))
    }

    /// What the server last published for a file.
    pub fn find_diagnostics(&self, uri: &str) -> Vec<Value> {
        self.published
            .get(uri)
            .map(|found| found.diagnostics.clone())
            .unwrap_or_default()
    }
}

/// A file that is no model of the project is read without a publication.
const PUBLISH_GRACE: Duration = Duration::from_millis(300);
