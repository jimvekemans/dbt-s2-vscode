//! The dbt S2 language server: column lineage behind F12, Shift+F12, hover, problems
//! and the `dbtS2/...` requests of the VS Code extension.
//!
//! The server connects to the Unix socket its client listens on (never stdio: the
//! embedded engine may print to stdout), reads `initialize` before any thread starts,
//! and then serves one project.

mod analysis;
mod buffer;
mod cancel_token;
mod check;
mod completion;
mod dbt_runs;
mod describe;
pub mod diagnose;
mod docs;
#[doc(hidden)]
pub use buffer::fail_analysis_of;
pub use errors::{
    DbtRunError, InitializationError, LiveError, NothingToComplete, SharedBuildError,
};
pub use hover::describe_function_card;
pub use paths::uri_from_path;
mod diagnostics;
mod documents;
mod errors;
pub mod format;
mod hover;
mod jinja;
mod kept_rows;
mod lint;
mod live;
mod locks;
mod modified;
mod names;
mod navigate;
mod no_lineage;
mod paths;
mod plan;
mod preview;
pub mod protocol;
mod query_lanes;
mod reading;
pub mod refactor;
mod reports;
mod routine_places;
mod routines;
mod run_target;
mod scratch;
mod scratch_file_run;
mod scratch_run;
mod server;
mod shown_sql;
mod sources;
mod stars;
mod style;
mod symbols;
mod transport;
mod waiting;
mod worker;

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lsp_server::{Message, RequestId, Response};
use lsp_types::{
    CallHierarchyServerCapability, CodeActionKind, CodeActionOptions,
    CodeActionProviderCapability, CodeLensOptions, CompletionOptions,
    DocumentLinkOptions, FileOperationFilter, FileOperationPattern,
    FileOperationPatternKind, FileOperationRegistrationOptions,
    FoldingRangeProviderCapability, HoverProviderCapability, OneOf, RenameOptions,
    SaveOptions, SelectionRangeProviderCapability, SemanticTokenModifier,
    SemanticTokenType, SemanticTokensFullOptions, SemanticTokensLegend,
    SemanticTokensOptions, SemanticTokensServerCapabilities, ServerCapabilities,
    ServerInfo, SignatureHelpOptions, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncOptions, TextDocumentSyncSaveOptions,
    WorkspaceFileOperationsServerCapabilities, WorkspaceServerCapabilities,
};
use s2_engine::{
    EngineMessages, EngineOptions, EnvPlaceholder, prepare_default_cache_dir,
};
use s2_project::SourceColumns;
use s2_warehouse::{ConnectionDetails, StatementLog, Warehouse, WarehouseError};
use serde_json::Value;

use crate::paths::{path_from_uri, shorten_paths};
use crate::protocol::{
    EditorOptions, InitializationOptions, PlaceholderInfo, RulesOptions,
    SourceColumnPolicy,
};

const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(300);

/// What the client's `initializationOptions` ask for.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerOptions {
    pub project_dir: PathBuf,
    pub profiles_dir: Option<PathBuf>,
    pub target: Option<String>,
    pub vars: Option<String>,
    pub cache_dir: Option<PathBuf>,
    pub source_columns: SourceColumns,
    pub debounce: Duration,
    /// The variables the client set; none when it does not say.
    pub environment_names: Option<Vec<String>>,
    /// What each scope of the settings names of the rules and values.
    pub rules: RulesOptions,
    pub as_you_type: AsYouType,
    pub editor: EditorOptions,
}

/// Whether problems follow the text on screen or the last save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsYouType {
    Diagnostics,
    OnSave,
}

impl ServerOptions {
    pub fn from_initialization(options: InitializationOptions) -> ServerOptions {
        let source_columns = match options.source_columns {
            None | Some(SourceColumnPolicy::Auto) => SourceColumns::Auto,
            Some(SourceColumnPolicy::Complete) => SourceColumns::Complete,
            Some(SourceColumnPolicy::Partial) => SourceColumns::Partial,
        };
        ServerOptions {
            project_dir: PathBuf::from(options.project_dir),
            profiles_dir: options.profiles_dir.map(PathBuf::from),
            target: options.target.filter(|target| !target.is_empty()),
            vars: options.vars.filter(|vars| !vars.trim().is_empty()),
            cache_dir: options.cache_dir.map(PathBuf::from),
            source_columns,
            debounce: options
                .debounce_ms
                .map_or(DEFAULT_DEBOUNCE, |ms| Duration::from_millis(ms.into())),
            environment_names: options.environment_names,
            rules: options.rules.unwrap_or_default(),
            as_you_type: match options.diagnostics.and_then(|found| found.as_you_type) {
                Some(false) => AsYouType::OnSave,
                _ => AsYouType::Diagnostics,
            },
            editor: options.editor.unwrap_or_default(),
        }
    }

    /// Where the engine writes, and live mode keeps its statement log and warehouse
    /// columns.
    pub fn cache_dir(&self) -> PathBuf {
        self.cache_dir
            .clone()
            .unwrap_or_else(|| prepare_default_cache_dir(&self.project_dir))
    }

    pub fn engine_options(&self) -> EngineOptions {
        let mut options = EngineOptions::for_project(&self.project_dir)
            .cache_in(&self.cache_dir())
            .messages(EngineMessages::Hidden);
        if let Some(profiles_dir) = &self.profiles_dir {
            options = options.profiles_in(profiles_dir);
        }
        if let Some(target) = &self.target {
            options = options.target(target);
        }
        if let Some(vars) = &self.vars {
            options = options.vars(vars);
        }
        if let Some(names) = &self.environment_names {
            options = options.environment_names(names.iter().cloned());
        }
        options
    }

    /// The project folder as the engine reports paths under it.
    pub fn project_root(&self) -> PathBuf {
        self.project_dir
            .canonicalize()
            .unwrap_or_else(|_| self.project_dir.clone())
    }
}

/// How the server reaches the warehouse: given by the program that starts it, so
/// that the server itself never loads a driver.
pub trait WarehouseConnector: Send + Sync {
    /// Opens the connection and checks that it answers. Only called after the client
    /// asked to go live.
    fn connect(
        &self,
        request: &ConnectRequest,
    ) -> Result<Arc<dyn Warehouse>, WarehouseError>;

    /// Where each model lives under another target, resolved outside this process:
    /// the engine holds one project per process. `cancelled` turns true once the request
    /// it is for is cancelled: the lookup stops then.
    fn read_shared_build(
        &self,
        request: &SharedBuildRequest,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<s2_live::SharedBuild, SharedBuildError> {
        Err(SharedBuildError::Unsupported {
            target: request.target.clone(),
        })
    }

    /// As `read_shared_build`, with where live mode would connect under the target:
    /// a scratch statement can run there.
    fn resolve_target(
        &self,
        request: &SharedBuildRequest,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<ResolvedTarget, SharedBuildError> {
        Err(SharedBuildError::Unsupported {
            target: request.target.clone(),
        })
    }
}

/// The project under another target: where each model lives, and where live mode would
/// connect.
#[derive(Debug, Clone)]
pub struct ResolvedTarget {
    pub build: s2_live::SharedBuild,
    pub connection: s2_engine::ConnectionStatus,
}

/// The project as the server reads it, under another target.
#[derive(Debug, Clone)]
pub struct SharedBuildRequest {
    pub project_dir: PathBuf,
    pub profiles_dir: Option<PathBuf>,
    pub vars: Option<String>,
    pub target: String,
    /// The server's cache folder; the child works in a folder of its own under it.
    pub cache_dir: PathBuf,
}

pub struct ConnectRequest {
    pub details: ConnectionDetails,
    /// From the client; searched before the bundled location.
    pub driver_path: Option<PathBuf>,
    /// Every statement sent is appended here.
    pub statement_log: Arc<StatementLog>,
}

#[derive(Debug, thiserror::Error)]
pub enum LspError {
    #[error("cannot connect to the client's socket {path}: {reason}")]
    Connect { path: PathBuf, reason: String },
    #[error("the client hung up before sending `initialize`")]
    NoInitialize,
    #[error("the client's `initialize` names no project: {0}")]
    NoProject(InitializationError),
    #[error("lost the connection to the client: {0}")]
    Io(String),
}

/// Connected, with `initialize` read and not yet answered; no thread started.
pub struct PendingSession {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    initialize_id: RequestId,
    options: ServerOptions,
    refreshes: ClientRefreshes,
}

/// Whether the client asks again for something when told to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refresh {
    Supported,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClientRefreshes {
    pub code_lenses: Refresh,
    pub colours: Refresh,
    pub inlay_hints: Refresh,
    /// The client takes watchers for single files, by folder and name, after the start.
    pub file_watching: Refresh,
}

impl ClientRefreshes {
    fn read(capabilities: &Value) -> ClientRefreshes {
        let supported =
            |kind: &str| match capabilities["workspace"][kind]["refreshSupport"]
                .as_bool()
            {
                Some(true) => Refresh::Supported,
                _ => Refresh::Unsupported,
            };
        ClientRefreshes {
            code_lenses: supported("codeLens"),
            colours: supported("semanticTokens"),
            inlay_hints: supported("inlayHint"),
            file_watching: match (
                capabilities["workspace"]["didChangeWatchedFiles"]["dynamicRegistration"]
                    .as_bool(),
                capabilities["workspace"]["didChangeWatchedFiles"]["relativePatternSupport"]
                    .as_bool(),
            ) {
                (Some(true), Some(true)) => Refresh::Supported,
                _ => Refresh::Unsupported,
            },
        }
    }
}

/// Connects to the socket at `pipe` and reads the client's `initialize` request.
pub fn connect_to_pipe(pipe: &Path) -> Result<PendingSession, LspError> {
    let stream = UnixStream::connect(pipe).map_err(|error| LspError::Connect {
        path: pipe.to_path_buf(),
        reason: error.to_string(),
    })?;
    let writer = stream
        .try_clone()
        .map_err(|error| LspError::Io(error.to_string()))?;
    let mut reader = BufReader::new(stream);
    loop {
        let message = Message::read(&mut reader)
            .map_err(|error| LspError::Io(error.to_string()))?
            .ok_or(LspError::NoInitialize)?;
        let Message::Request(request) = message else {
            continue;
        };
        if request.method != "initialize" {
            continue;
        }
        let mut session = PendingSession {
            reader,
            writer,
            initialize_id: request.id.clone(),
            options: ServerOptions::from_initialization(
                InitializationOptions::default(),
            ),
            refreshes: ClientRefreshes::read(&request.params["capabilities"]),
        };
        match read_initialization(&request.params) {
            Ok(options) => {
                session.options = ServerOptions::from_initialization(options)
            }
            Err(error) => {
                session.refuse(&error.to_string());
                return Err(LspError::NoProject(error));
            }
        }
        return Ok(session);
    }
}

/// `initializationOptions`, with the project folder defaulting to the workspace root.
fn read_initialization(
    params: &Value,
) -> Result<InitializationOptions, InitializationError> {
    let given = params
        .get("initializationOptions")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| Value::Object(Default::default()));
    let mut given = given;
    let has_project = given
        .get("projectDir")
        .and_then(Value::as_str)
        .is_some_and(|dir| !dir.is_empty());
    if !has_project {
        let root_uri = params["rootUri"]
            .as_str()
            .or_else(|| params["workspaceFolders"][0]["uri"].as_str())
            .ok_or(InitializationError::NoFolder)?;
        let root = path_from_uri(root_uri).ok_or(InitializationError::NotLocal)?;
        given["projectDir"] = Value::String(root.display().to_string());
    }
    serde_json::from_value(given).map_err(InitializationError::Unreadable)
}

impl PendingSession {
    pub fn options(&self) -> &ServerOptions {
        &self.options
    }

    /// Answers `initialize` and serves until the client sends `exit` or hangs up.
    /// `placeholders` are the variables the caller set before any thread started;
    /// `connector` is used only when the client asks to go live.
    pub fn serve(
        self,
        placeholders: &[EnvPlaceholder],
        connector: Arc<dyn WarehouseConnector>,
    ) -> Result<(), LspError> {
        let root = self.options.project_root();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let placeholders: Vec<PlaceholderInfo> = placeholders
            .iter()
            .map(|placeholder| PlaceholderInfo {
                name: placeholder.name.clone(),
                needed_by: shorten_paths(
                    &placeholder.needed_by,
                    &root,
                    home.as_deref(),
                ),
            })
            .collect();
        let (connection, io_threads) =
            transport::spawn_transport(self.reader, self.writer)
                .map_err(|error| LspError::Io(error.to_string()))?;
        let result = serde_json::json!({
            "capabilities": prepare_capabilities(),
            "serverInfo": ServerInfo {
                name: "dbt-s2".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            },
        });
        let response = Response::new_ok(self.initialize_id, result);
        let _ = connection.sender.send(response.into());
        let outcome = server::run(
            &connection,
            self.options,
            placeholders,
            connector,
            self.refreshes,
        );
        drop(connection);
        io_threads.join();
        outcome
    }

    fn refuse(&mut self, reason: &str) {
        let response = Response::new_err(
            self.initialize_id.clone(),
            lsp_server::ErrorCode::InvalidParams as i32,
            reason.to_string(),
        );
        let _ = Message::from(response).write(&mut self.writer);
    }
}

pub(crate) fn prepare_capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::FULL),
                save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                    include_text: Some(false),
                })),
                ..TextDocumentSyncOptions::default()
            },
        )),
        completion_provider: Some(CompletionOptions {
            resolve_provider: Some(true),
            trigger_characters: Some(
                [".", " ", "'", "\"", "(", "{", ","]
                    .map(str::to_string)
                    .to_vec(),
            ),
            ..CompletionOptions::default()
        }),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: Some(vec!["(".to_string(), ",".to_string()]),
            retrigger_characters: None,
            work_done_progress_options: Default::default(),
        }),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        code_lens_provider: Some(CodeLensOptions {
            resolve_provider: Some(false),
        }),
        code_action_provider: Some(CodeActionProviderCapability::Options(
            CodeActionOptions {
                code_action_kinds: Some(vec![
                    CodeActionKind::QUICKFIX,
                    CodeActionKind::REFACTOR_REWRITE,
                ]),
                ..CodeActionOptions::default()
            },
        )),
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: Default::default(),
        })),
        workspace: Some(WorkspaceServerCapabilities {
            workspace_folders: None,
            file_operations: Some(WorkspaceFileOperationsServerCapabilities {
                will_rename: Some(FileOperationRegistrationOptions {
                    filters: vec![FileOperationFilter {
                        scheme: Some("file".to_string()),
                        pattern: FileOperationPattern {
                            glob: "**/*.sql".to_string(),
                            matches: Some(FileOperationPatternKind::File),
                            options: None,
                        },
                    }],
                }),
                ..WorkspaceFileOperationsServerCapabilities::default()
            }),
        }),
        semantic_tokens_provider: Some(
            SemanticTokensServerCapabilities::SemanticTokensOptions(
                SemanticTokensOptions {
                    legend: prepare_colour_legend(),
                    full: Some(SemanticTokensFullOptions::Bool(true)),
                    ..SemanticTokensOptions::default()
                },
            ),
        ),
        folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
        selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
        document_link_provider: Some(DocumentLinkOptions {
            resolve_provider: Some(false),
            work_done_progress_options: Default::default(),
        }),
        workspace_symbol_provider: Some(OneOf::Left(true)),
        document_highlight_provider: Some(OneOf::Left(true)),
        inlay_hint_provider: Some(OneOf::Left(true)),
        call_hierarchy_provider: Some(CallHierarchyServerCapability::Simple(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        ..ServerCapabilities::default()
    }
}

fn prepare_colour_legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: s2_outline::TOKEN_KINDS
            .iter()
            .map(|kind| SemanticTokenType::new(kind))
            .collect(),
        token_modifiers: s2_outline::TOKEN_MARKS
            .iter()
            .map(|mark| SemanticTokenModifier::new(mark))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;

    fn engine_names(initialization: Value) -> Option<BTreeSet<String>> {
        let options = serde_json::from_value(initialization).unwrap();
        let options = ServerOptions::from_initialization(options);
        options.engine_options().given_environment_names().cloned()
    }

    #[test]
    fn the_names_of_the_variables_the_client_set_reach_the_engine() {
        let names = engine_names(json!({
            "projectDir": "/shop", "environmentNames": ["SHOP_TOKEN", "SHOP_HOST"],
        }));
        let expected: BTreeSet<String> =
            ["SHOP_HOST", "SHOP_TOKEN"].map(str::to_string).into();
        assert_eq!(names, Some(expected));
        assert_eq!(
            engine_names(json!({"projectDir": "/shop", "environmentNames": []})),
            Some(BTreeSet::new()),
            "a client that set none says so"
        );
        assert_eq!(
            engine_names(json!({"projectDir": "/shop"})),
            None,
            "a client that does not say leaves the engine to take every variable"
        );
    }
}
