//! The wire contract with the VS Code extension: method names and payloads of the
//! `dbtS2/...` requests and notifications, exported to TypeScript with `ts-rs`.
//!
//! Positions and ranges have the shape of LSP's (0-based lines, UTF-16 characters).
//!
//! Regenerate the TypeScript in `extension/src/generated/` after changing anything
//! here: `cargo run -p s2-lsp --example export_typescript`.

use std::fmt::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub mod method {
    /// Notification, server to client: [`super::StatusParams`].
    pub const STATUS: &str = "dbtS2/status";
    /// Notification, server to client, after each attempt to read the newest text of
    /// an open file: [`super::TextAnalysedParams`].
    pub const TEXT_ANALYSED: &str = "dbtS2/textAnalysed";
    /// [`super::DocumentPosition`] → [`super::ColumnAt`], or null off a column.
    /// Fails with [`super::NoLineage`] when the file has no lineage.
    pub const COLUMN_AT: &str = "dbtS2/columnAt";
    /// [`super::TraceLevelParams`] → [`super::TraceLevel`].
    pub const TRACE_LEVEL: &str = "dbtS2/traceLevel";
    /// [`super::NeighbourhoodParams`] → [`super::GraphPayload`].
    /// Fails with [`super::NoLineage`] when the file has no lineage.
    pub const NEIGHBOURHOOD: &str = "dbtS2/neighbourhood";
    /// [`super::ImpactReportParams`] → [`super::ImpactReport`].
    pub const IMPACT_REPORT: &str = "dbtS2/impactReport";
    /// [`super::CompiledSqlParams`] → [`super::CompiledSql`], or null for a variant
    /// the model does not render in. Fails with [`super::NoLineage`] when the file
    /// has no lineage.
    pub const COMPILED_SQL: &str = "dbtS2/compiledSql";
    /// [`super::MapRangeParams`] → [`super::MappedRanges`].
    pub const MAP_RANGE: &str = "dbtS2/mapRange";
    /// No params → [`super::CoverageSummary`].
    pub const COVERAGE: &str = "dbtS2/coverage";
    /// No params → null once queued; progress arrives as status notifications.
    pub const REINDEX: &str = "dbtS2/reindex";
    /// No params → null once queued; progress arrives as status notifications.
    pub const INSTALL_PACKAGES: &str = "dbtS2/installPackages";
    /// No params → [`super::ConnectionTarget`]: what a consent prompt names. Sends
    /// nothing to the warehouse.
    pub const CONNECTION_TARGET: &str = "dbtS2/connectionTarget";
    /// [`super::GoLiveParams`] → [`super::GoLiveResult`], once connected or
    /// failed, and once the warehouse columns are read when they were missing or older
    /// than a day; the steps arrive as status notifications.
    pub const GO_LIVE: &str = "dbtS2/goLive";
    /// No params → [`super::ConnectionState`].
    pub const GO_OFFLINE: &str = "dbtS2/goOffline";
    /// No params → [`super::SyncCatalogResult`]. Fails while offline.
    pub const SYNC_CATALOG: &str = "dbtS2/syncCatalog";
    /// [`super::PreviewParams`] → [`super::PreviewResult`], once the rows are in, the
    /// statement was refused or failed, or the request was cancelled with
    /// `$/cancelRequest`. A newer preview cancels the one that is running. Fails while
    /// offline, and with [`super::NoLineage`] when the file has no lineage.
    pub const PREVIEW_ROWS: &str = "dbtS2/previewRows";
    /// [`super::CheckParams`] → [`super::CheckResult`]: SingleStore's result shape of
    /// the saved model, without rows. Its problems are published on the template; a
    /// newer check of the same file cancels the older one. Fails while offline.
    pub const CHECK_MODEL: &str = "dbtS2/checkModel";
    /// [`super::ScratchRunParams`] → [`super::PreviewResult`]: the SELECT on a line of
    /// a scratch SQL file, `ref` and `source` filled in, through the read-only guard.
    /// Cancelled like a preview; a newer preview or run replaces it. With a `target`
    /// other than the editor's, it runs on a connection of that target's own.
    pub const RUN_SCRATCH: &str = "dbtS2/runScratch";
    /// [`super::ScratchFileRunParams`] → [`super::ScratchRunEnd`]: the statements of a
    /// selection or a whole scratch file, one after another, each as `RUN_SCRATCH`
    /// sends one. Each is told by [`SCRATCH_RUN_PROGRESS`] as it runs and ends; the
    /// answer says how the run ended. Cancelled like a preview, which stops the
    /// statements still to run; a newer preview or run replaces it. Fails, with
    /// nothing run, for a file of more than 100 statements.
    pub const RUN_SCRATCH_FILE: &str = "dbtS2/runScratchFile";
    /// Notification, server to client, while a `RUN_SCRATCH_FILE` runs:
    /// [`super::ScratchRunProgress`].
    pub const SCRATCH_RUN_PROGRESS: &str = "dbtS2/scratchRunProgress";
    /// [`super::RunTargetParams`] → [`super::ConnectionTarget`]: where a scratch
    /// statement run on that target would connect, for the consent prompt. Resolves the
    /// project under the target in a child process; sends nothing to the warehouse.
    pub const RUN_TARGET: &str = "dbtS2/runTarget";
    /// [`super::PlanParams`] → [`super::PlanResult`]: SingleStore's plan of the model
    /// or CTE a preview would send, as a tree with flagged steps. Cancelled like a
    /// preview.
    pub const EXPLAIN_QUERY: &str = "dbtS2/explainQuery";
    /// [`super::PlanParams`] → [`super::PlanResult`]: runs the whole statement, its
    /// rows counted and dropped, and answers the plan with what each step did. The
    /// client asks the user first, with the `profilePrompt` of an explain.
    pub const PROFILE_QUERY: &str = "dbtS2/profileQuery";
    /// [`super::CellTextParams`] → [`super::CellText`]: the whole value of a cell the
    /// page shows shortened. Fails once a newer result replaced it.
    pub const CELL_TEXT: &str = "dbtS2/cellText";
    /// No params → [`super::StatementLog`].
    pub const STATEMENT_LOG: &str = "dbtS2/statementLog";
    /// No params → null once queued: deletes the kept warehouse columns of this
    /// connection and traces from YAML alone again; progress arrives as status
    /// notifications.
    pub const FORGET_WAREHOUSE_COLUMNS: &str = "dbtS2/forgetWarehouseColumns";
    /// [`super::ChunkPlanParams`] → [`super::ChunkPlanView`], or null when the file is
    /// not a model of the project.
    pub const CHUNK_PLAN: &str = "dbtS2/chunkPlan";
    /// [`super::ExplainRuleParams`] → [`super::RuleExplanation`]. Fails for a rule
    /// that does not exist, naming the rules.
    pub const EXPLAIN_RULE: &str = "dbtS2/explainRule";
    /// [`super::RefactorFileParams`] → [`super::RefactorFileResult`]: the model file
    /// written in the house style, as the edit the preview shows, with the proof and
    /// the report. Nothing is written.
    pub const REFACTOR_FILE: &str = "dbtS2/refactorFile";
    /// Notification, server to client: [`super::SettingChangesNothing`], when someone set
    /// a rule or a value in a place and a more specific place names it. Once per change.
    pub const SETTING_CHANGES_NOTHING: &str = "dbtS2/settingChangesNothing";
    /// [`super::TurnOffRuleParams`] → [`super::TurnOffRuleResult`]: the edit of the
    /// project file that makes it say `<rule>: off`, against the text that is saved.
    /// Fails for a rule that does not exist, and for a file it does not edit.
    pub const TURN_OFF_RULE: &str = "dbtS2/turnOffRule";
    /// Notification, client to server: [`super::RulesOptions`], at every change of one
    /// of the six settings that name rules and values. The rules in force are read
    /// again: the lint runs again, open files are analysed again.
    pub const RULES_OPTIONS: &str = "dbtS2/rulesOptions";
    /// No params → [`super::ShowRulesResult`]: every rule with its state and the place
    /// that named it, the values, the problems of the places.
    pub const SHOW_RULES: &str = "dbtS2/showRules";
    /// No params → [`super::ProjectFileStarter`]: the project file with every rule and
    /// value as in force, and the project file that is there already, if one is.
    pub const PROJECT_FILE_STARTER: &str = "dbtS2/projectFileStarter";
    /// Notification, client to server: [`super::EditorOptions`], whenever a setting
    /// of the editor changes.
    pub const EDITOR_OPTIONS: &str = "dbtS2/editorOptions";
    /// [`super::FormatDocumentParams`] → [`super::FormatDocumentResult`], once
    /// `sqlfmt` answered. Fails with `ContentModified` when the text changed while it
    /// ran.
    pub const FORMAT_DOCUMENT: &str = "dbtS2/formatDocument";
    /// Notification, server to client, before the answer to a rename that leaves
    /// places to change by hand or to look at: [`super::ChangePlacesParams`]. The
    /// client names them once the editor made the change.
    pub const CHANGE_PLACES: &str = "dbtS2/changePlaces";
    /// [`super::DbtCommandParams`] → [`super::DbtCommandLine`]: what a run of dbt
    /// gets as its arguments, and how it is shown.
    pub const DBT_COMMAND: &str = "dbtS2/dbtCommand";
    /// [`super::DbtRunEndedParams`] → [`super::DbtRunEnded`], once the run's target
    /// folder is read: the lenses and problems of its models are replaced, and the run
    /// is added to the list.
    pub const DBT_RUN_ENDED: &str = "dbtS2/dbtRunEnded";
    /// No params → [`super::DbtRuns`]: the last runs of the project, newest first.
    pub const DBT_RUNS: &str = "dbtS2/runs";
    /// [`super::ModifiedNodesParams`] → [`super::ModifiedNodesResult`], once the project
    /// is indexed: the nodes the changed files of a checkpoint change, upstream first.
    pub const MODIFIED_NODES: &str = "dbtS2/modifiedNodes";
    /// [`super::ModifiedCommandParams`] → [`super::ModifiedCommandResult`]: the runs of
    /// dbt for the modified nodes, as shown and as run. Refused when the plan reads a
    /// state folder that holds no `manifest.json`.
    pub const MODIFIED_COMMAND: &str = "dbtS2/modifiedCommand";
    /// [`super::ProjectTaskParams`] → [`super::ProjectTaskLine`]: what a command of dbt
    /// that builds nothing (clean, the docs site) gets as its arguments.
    pub const PROJECT_TASK: &str = "dbtS2/projectTask";
    /// No params → [`super::MissingSources`]: the `source()` calls no YAML declares and
    /// the tables written by hand that no node of the project writes, with the sources
    /// files of the project.
    pub const MISSING_SOURCES: &str = "dbtS2/missingSources";
    /// [`super::PlanSourcesParams`] → [`super::PlannedChange`]: the edit of the sources
    /// files that declares the tables. Nothing is written.
    pub const PLAN_SOURCES: &str = "dbtS2/planSources";
    /// [`super::ConvertToModelParams`] → [`super::ConvertToModelResult`]: the tables a
    /// file writes by hand, written as `ref()` and `source()` where the project has
    /// them. Nothing is written.
    pub const CONVERT_TO_MODEL: &str = "dbtS2/convertToModel";
    /// [`super::ModelDocsParams`] → [`super::ModelDocs`], or null when the place is no
    /// model or snapshot of the project: what the Documentation tab shows.
    pub const MODEL_DOCS: &str = "dbtS2/modelDocs";
    /// [`super::DescribeParams`] → [`super::PlannedChange`]: the edit of the properties
    /// file that writes the descriptions. Nothing is written.
    pub const DESCRIBE: &str = "dbtS2/describe";
    /// [`super::NodeOfFileParams`] → [`super::NodeOfFile`], or null when the file is
    /// no model, snapshot or seed of the project.
    pub const NODE_OF_FILE: &str = "dbtS2/nodeOfFile";

    /// The error code of a request about a file without lineage; the error's `data`
    /// is a [`super::NoLineage`].
    pub const NO_LINEAGE_ERROR: i32 = -32803;
}

/// Commands the server's code lenses and code actions invoke; the extension registers
/// them.
pub mod command {
    /// Arguments: the model file's URI. A lens while live.
    pub const PREVIEW_MODEL: &str = "dbtS2.previewModel";
    /// Arguments: the model file's URI, the name of a top-level CTE. A lens while live.
    pub const PREVIEW_CTE: &str = "dbtS2.previewCte";
    /// Arguments: the scratch file's URI, the 0-based line its statement starts on.
    /// A lens while live.
    pub const RUN_SCRATCH: &str = "dbtS2.runScratch";
    /// Arguments: the file's URI, and for a scratch file the 0-based line its
    /// statement starts on. A lens while live.
    pub const EXPLAIN: &str = "dbtS2.explain";
    /// Arguments: the model file's URI. The lens of a model rebuilt in chunks.
    pub const SHOW_CHUNK_PLAN: &str = "dbtS2.showChunkPlan";
    /// Arguments: a lint rule's name. The code action on a lint finding.
    pub const EXPLAIN_RULE: &str = "dbtS2.explainRule";
    /// Arguments: the model file's URI. The lens of a model with something to change in
    /// its style, and the Refactor File command.
    pub const REFACTOR_FILE: &str = "dbtS2.refactorFile";
    /// Arguments: a rule's name, and `projectFile` or `workspace`. The code actions that
    /// turn the rule of a finding off for the project or in the workspace's settings.
    pub const TURN_OFF_RULE: &str = "dbtS2.turnOffRule";
    /// No arguments: the project of the active editor. The Command Palette.
    pub const SHOW_RULES: &str = "dbtS2.showRules";
    /// No arguments: the project of the active editor. The Command Palette.
    pub const CREATE_PROJECT_FILE: &str = "dbtS2.createProjectFile";
    /// Arguments: the model file's URI. The `Build` lens.
    pub const BUILD_MODEL: &str = "dbtS2.buildModel";
    /// No arguments. The lens of a run's outcome.
    pub const SHOW_RUNS: &str = "dbtS2.showRuns";
    /// Arguments: optionally a table as `database.table`. The code action on a table
    /// the project does not have, and the Command Palette.
    pub const ADD_SOURCE: &str = "dbtS2.addSource";
}

/// `initializationOptions` of the `initialize` request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "InitializationOptions.ts")]
pub struct InitializationOptions {
    /// Absolute path of the folder holding `dbt_project.yml`.
    pub project_dir: String,
    /// Default: the project folder.
    #[serde(default)]
    #[ts(optional)]
    pub profiles_dir: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub target: Option<String>,
    /// As `dbt --vars`: a YAML mapping.
    #[serde(default)]
    #[ts(optional)]
    pub vars: Option<String>,
    /// Default: `~/.cache/dbt-s2/projects/<folder>-<hash>`.
    #[serde(default)]
    #[ts(optional)]
    pub cache_dir: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub source_columns: Option<SourceColumnPolicy>,
    /// Quiet time after a save before re-indexing; default 300.
    #[serde(default)]
    #[ts(optional)]
    pub debounce_ms: Option<u32>,
    /// Names of the variables the client set from its env files and settings, never their
    /// values. When a project names a variable by a computed name, these, the names it
    /// writes and the names that hold a secret (PASS, TOKEN, KEY, …) are the variables whose
    /// values no card or problem shows; without this, all of the environment's.
    #[serde(default)]
    #[ts(optional)]
    pub environment_names: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub rules: Option<RulesOptions>,
    #[serde(default)]
    #[ts(optional)]
    pub diagnostics: Option<DiagnosticsOptions>,
    #[serde(default)]
    #[ts(optional)]
    pub editor: Option<EditorOptions>,
}

/// `initializationOptions.editor`, and the params of `dbtS2/editorOptions`. A part
/// left out has its default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export_to = "EditorOptions.ts")]
pub struct EditorOptions {
    pub completion: CompletionOptions,
    pub format: FormatOptions,
    pub inlay_hints: InlayHintOptions,
    pub style: StyleEditorOptions,
}

/// The house style's findings and its lens; Refactor File works either way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export_to = "StyleEditorOptions.ts")]
pub struct StyleEditorOptions {
    /// Default true.
    pub enabled: bool,
}

impl Default for StyleEditorOptions {
    fn default() -> StyleEditorOptions {
        StyleEditorOptions { enabled: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export_to = "CompletionOptions.ts")]
pub struct CompletionOptions {
    /// Default true.
    pub models_as_ref: bool,
}

impl Default for CompletionOptions {
    fn default() -> CompletionOptions {
        CompletionOptions {
            models_as_ref: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export_to = "FormatOptions.ts")]
pub struct FormatOptions {
    /// Empty: `sqlfmt` on the PATH.
    pub sqlfmt_path: String,
    /// Before the `-` that makes `sqlfmt` read standard input.
    pub sqlfmt_args: Vec<String>,
    /// For tests only; the extension never sends it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(skip)]
    pub time_limits_ms: Option<FormatTimeLimits>,
}

/// How long `sqlfmt` may take, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatTimeLimits {
    pub by_hand: u64,
    pub on_save: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export_to = "InlayHintOptions.ts")]
pub struct InlayHintOptions {
    /// The count of columns after a star. Default true.
    pub star_columns: bool,
}

impl Default for InlayHintOptions {
    fn default() -> InlayHintOptions {
        InlayHintOptions { star_columns: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "FormatDocumentParams.ts")]
pub struct FormatDocumentParams {
    pub uri: String,
    /// Format on save: `sqlfmt` gets less time.
    pub on_save: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "outcome", rename_all = "camelCase")]
#[ts(export_to = "FormatDocumentResult.ts")]
pub enum FormatDocumentResult {
    /// One edit that replaces the whole text.
    Formatted {
        edits: Vec<TextEditView>,
    },
    Unchanged,
    /// `message` is the one line the user reads.
    NotFormatted {
        message: String,
    },
}

/// LSP's `TextEdit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "TextEditView.ts")]
pub struct TextEditView {
    pub range: TextRange,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "TextAnalysedParams.ts")]
pub struct TextAnalysedParams {
    pub uri: String,
    pub version: i32,
    pub outcome: TextAnalysedOutcome,
    /// Scratch SQL: an untitled editor, or a `.sql` file outside the project's model,
    /// test, snapshot, analysis and macro folders. Its statements run one at a time.
    pub scratch: bool,
}

/// How the newest text of an open file was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "TextAnalysedOutcome.ts")]
pub enum TextAnalysedOutcome {
    /// Every answer on this file is about this text.
    Current,
    /// Its Jinja is not complete; answers come from the last text that was read.
    JinjaIncomplete,
    TookTooLong,
    /// The project is being read; this text is read when it is.
    WaitingForProject,
    /// dbt S2 failed on this text; answers come from the last text that was read.
    Failed,
}

/// When problems are published.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DiagnosticsOptions.ts")]
pub struct DiagnosticsOptions {
    /// Problems of the text on screen while typing; `false` publishes them on save
    /// only. Default true.
    #[serde(default)]
    #[ts(optional)]
    pub as_you_type: Option<bool>,
}

/// What each scope of VS Code's settings holds of the six settings that name rules and
/// values (`dbtS2.rules`, `dbtS2.style.*`, `dbtS2.lint.disabledRules`), by the setting's
/// name: `inspect()`'s value of that scope, never the merged one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "RulesOptions.ts")]
pub struct RulesOptions {
    #[serde(default)]
    #[ts(type = "Record<string, unknown>")]
    pub user: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    #[ts(type = "Record<string, unknown>")]
    pub workspace: serde_json::Map<String, serde_json::Value>,
    /// The folder's settings, in a workspace of several folders only.
    #[serde(default)]
    #[ts(optional, type = "Record<string, unknown>")]
    pub folder: Option<serde_json::Map<String, serde_json::Value>>,
}

/// *Show Rules*: a Markdown document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ShowRulesResult.ts")]
pub struct ShowRulesResult {
    pub title: String,
    pub markdown: String,
}

/// What *Create dbt_s2.yml* writes, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ProjectFileStarter.ts")]
pub struct ProjectFileStarter {
    /// The file to write: `dbt_s2.yml` next to `dbt_project.yml`.
    pub path: String,
    /// The project file that is there already, under one of its four names.
    pub existing: Option<String>,
    pub text: String,
}

/// How far to trust the columns a source's YAML lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "SourceColumnPolicy.ts")]
pub enum SourceColumnPolicy {
    /// Complete until a model reads a column the YAML does not list.
    Auto,
    Complete,
    Partial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "StatusPhase.ts")]
pub enum StatusPhase {
    Indexing,
    Ready,
    /// Lineage from before the last save is served: the newest compile failed.
    Stale,
    PackagesMissing,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "StatusParams.ts")]
pub struct StatusParams {
    pub phase: StatusPhase,
    pub models: u32,
    pub columns: u32,
    /// Columns traced with certainty or through declared sources, 0 to 1.
    pub traced_share: f64,
    /// Columns traced with certainty, 0 to 1.
    pub certain_share: f64,
    pub connection: ConnectionState,
    /// Environment variables that were missing and got an offline placeholder.
    pub placeholders: Vec<PlaceholderInfo>,
    /// One plain sentence for the tooltip.
    pub message: String,
    /// Project-relative files whose lineage is older than their last save.
    pub stale_files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ConnectionPhase.ts")]
pub enum ConnectionPhase {
    /// No warehouse connection is used; the default.
    Offline,
    Connecting,
    Live,
    /// The last attempt to go live failed; `message` says why. Nothing is connected.
    Failed,
}

/// Where live mode stands, and how old the warehouse columns in use are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ConnectionState.ts")]
pub struct ConnectionState {
    pub phase: ConnectionPhase,
    /// The dbt target live mode connects with; null until the project is read.
    pub target: Option<String>,
    /// Why going live failed, or where it is live, in plain words.
    pub message: Option<String>,
    /// When the warehouse columns in use were read (local time, `2026-12-07 09:12`);
    /// null when none are in use.
    pub columns_read_at: Option<String>,
    pub columns_age_seconds: Option<f64>,
    /// How the warehouse converts values (`8.0`), as the kept columns say; null when
    /// that is not known.
    pub conversion_level: Option<String>,
}

impl ConnectionState {
    pub fn offline() -> ConnectionState {
        ConnectionState {
            phase: ConnectionPhase::Offline,
            target: None,
            message: None,
            columns_read_at: None,
            columns_age_seconds: None,
            conversion_level: None,
        }
    }
}

/// Where going live would connect, or why it cannot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export_to = "ConnectionTarget.ts")]
pub enum ConnectionTarget {
    Ready {
        host: String,
        port: String,
        user: String,
        profile: String,
        target: String,
        database: String,
    },
    /// The profile reads environment variables that are not set.
    NeedsVariables {
        variables: Vec<String>,
        message: String,
    },
    NotSingleStore {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "GoLiveParams.ts")]
pub struct GoLiveParams {
    /// The SingleStore driver file, from the machine-scope setting
    /// `dbtS2.live.driverPath`; searched before the bundled location.
    #[serde(default)]
    #[ts(optional)]
    pub driver_path: Option<String>,
    /// The host, port and user named in the consent prompt the user accepted. Going
    /// live is refused when the profile now resolves to another one.
    pub accepted: AcceptedTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "AcceptedTarget.ts")]
pub struct AcceptedTarget {
    pub host: String,
    pub port: String,
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "GoLiveResult.ts")]
pub struct GoLiveResult {
    pub connection: ConnectionState,
    /// When going live read the warehouse columns.
    pub sync: Option<SyncCatalogResult>,
    /// Why reading them failed, while the connection stays.
    pub sync_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "SyncCatalogResult.ts")]
pub struct SyncCatalogResult {
    /// The report, ready to show in a Markdown preview.
    pub markdown: String,
    pub tables_asked: u32,
    pub found: u32,
    pub not_found: u32,
    /// Columns YAML declares that the warehouse lacks.
    pub declared_but_absent: u32,
    /// Warehouse columns YAML does not declare.
    pub undeclared: u32,
    /// Columns traced with certainty from YAML alone (measured when the project was
    /// indexed), and with the warehouse's columns, 0 to 1.
    pub certain_from_yaml: f64,
    pub certain_with_warehouse: f64,
}

/// What to preview in a model file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export_to = "PreviewScope.ts")]
pub enum PreviewScope {
    Model,
    /// The top-level CTE the position is in, or the one a macro argument at the
    /// position names; the whole model when it is in neither.
    At {
        position: TextPosition,
    },
    /// A top-level CTE by name.
    Cte {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PreviewParams.ts")]
pub struct PreviewParams {
    pub text_document: DocumentRef,
    pub scope: PreviewScope,
    /// Absent: the incremental run when the model's own table exists, else the full
    /// refresh.
    #[serde(default)]
    #[ts(optional)]
    pub variant: Option<RenderVariantName>,
    /// Rows to show at most, 1 to 5,000 (`dbtS2.live.rowLimit`).
    pub row_limit: u32,
    /// Seconds after which the statement is stopped, 1 to 600
    /// (`dbtS2.live.timeoutSeconds`).
    pub timeout_seconds: u32,
    /// The editor holds changes that are not saved: the preview runs the saved file
    /// and its header says so.
    pub unsaved: bool,
    /// A missing upstream model is read from its table under this target when that
    /// exists (`dbtS2.live.fallbackTarget`); absent or empty: none.
    #[serde(default)]
    #[ts(optional)]
    pub fallback_target: Option<String>,
    /// Upstream models computed on the fly at most; 0
    /// stops at the first missing one. Absent: 20.
    #[serde(default)]
    #[ts(optional)]
    pub inline_limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PreviewOutcome.ts")]
pub enum PreviewOutcome {
    /// The statement ran; `page` holds its rows, possibly none.
    Rows,
    /// The read-only guard refused the statement. Nothing was sent.
    NotSent,
    /// The run stopped before the statement was reached. Nothing was sent.
    NotRun,
    /// A table the statement reads was not found. Nothing was sent.
    TableMissing,
    /// SingleStore rejected the statement.
    Rejected,
    Cancelled,
    TimedOut,
    /// The connection was lost while the statement ran.
    ConnectionLost,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PreviewResult.ts")]
pub struct PreviewResult {
    /// Names this result in [`CellTextParams`].
    pub result_id: u32,
    pub outcome: PreviewOutcome,
    /// What ran, in one line: scope, target, variant, rows, time.
    pub header: String,
    /// The model's name.
    pub model: String,
    /// The model's node id when the whole model was previewed: its result columns
    /// are the model's columns.
    pub node: Option<String>,
    /// The CTE that was previewed; null for the whole model.
    pub cte: Option<String>,
    pub target: String,
    pub variant: RenderVariantName,
    /// Every variant this model renders in.
    pub variants: Vec<RenderVariantName>,
    pub row_limit: u32,
    /// The rows, when the statement ran.
    pub page: Option<ResultPage>,
    /// The statement has more rows than the page shows.
    pub more_rows: bool,
    /// Why there are no rows, or why they stop early.
    pub problem: Option<PreviewProblem>,
    /// The statement as it was sent, or as it would have been; null when none could
    /// be built.
    pub sql: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "PreviewProblem.ts")]
pub struct PreviewProblem {
    /// In plain words, ready to show.
    pub message: String,
    /// SingleStore's error number, when it rejected the statement.
    pub code: Option<u32>,
    /// A shell command that fixes it, to copy: `dbt run --select stg_customers`.
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanParams.ts")]
pub struct PlanParams {
    pub text_document: DocumentRef,
    /// Of a model; ignored for a scratch file.
    pub scope: PreviewScope,
    /// Of a scratch file: the cursor, 0-based, the character in UTF-16 units. The
    /// statement it is in runs; outside any, the nearest one above, else the first.
    #[serde(default)]
    #[ts(optional)]
    pub line: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub character: Option<u32>,
    /// Of a profile: the `statementToken` of the explain whose question was asked.
    #[serde(default)]
    #[ts(optional)]
    pub explained: Option<String>,
    /// Seconds after which the statement is stopped on the warehouse, 1 to 600.
    pub timeout_seconds: u32,
    /// The editor holds changes that are not saved: the plan is of the saved file and
    /// its header says so.
    #[serde(default)]
    pub unsaved: bool,
    #[serde(default)]
    #[ts(optional)]
    pub fallback_target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanKind.ts")]
pub enum PlanKind {
    Explain,
    Profile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanOutcome.ts")]
pub enum PlanOutcome {
    /// `steps` hold the plan.
    Plan,
    /// The guard refused the statement, or a table it reads is missing.
    NotSent,
    Rejected,
    Cancelled,
    TimedOut,
    ConnectionLost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanResult.ts")]
pub struct PlanResult {
    pub kind: PlanKind,
    pub outcome: PlanOutcome,
    /// What ran, in one line.
    pub header: String,
    pub model: String,
    pub cte: Option<String>,
    pub steps: Vec<PlanStep>,
    /// The engine's JSON, as it gave it.
    pub raw: Option<String>,
    /// Of an explain: the question to ask before a profile.
    pub profile_prompt: Option<String>,
    pub problem: Option<PreviewProblem>,
    pub sql: Option<String>,
    /// Of the statement explained or profiled: a profile request carries the one of
    /// its explain back.
    pub statement_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanFlagName.ts")]
pub enum PlanFlagName {
    Repartition,
    Broadcast,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanStep.ts")]
pub struct PlanStep {
    pub operator: String,
    pub detail: Option<String>,
    #[ts(type = "number | null")]
    pub estimated_rows: Option<u64>,
    #[ts(type = "number | null")]
    pub actual_rows: Option<u64>,
    #[ts(type = "number | null")]
    pub actual_millis: Option<u64>,
    pub flag: Option<PlanFlagName>,
    /// The flag in one plain sentence.
    pub finding: Option<String>,
    /// A scan's model, seed or source.
    pub location: Option<FileLocation>,
    /// The table a scan reads.
    pub table: Option<PlanTable>,
    /// The engine's cost of a step that moves rows.
    #[ts(type = "number | null")]
    pub estimated_cost: Option<u64>,
    /// Of a profile: bytes the step sent over the network.
    #[ts(type = "number | null")]
    pub network_bytes: Option<u64>,
    /// Every value the engine gave for the step, by its name.
    pub fields: Vec<PlanField>,
    pub children: Vec<PlanStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanTable.ts")]
pub struct PlanTable {
    pub database: Option<String>,
    pub table: String,
    pub alias: Option<String>,
    /// How many rows the engine thinks the table holds.
    #[ts(type = "number | null")]
    pub estimated_rows: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "PlanField.ts")]
pub struct PlanField {
    /// As the engine names it: `est_table_rows`.
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ScratchFileRunParams.ts")]
pub struct ScratchFileRunParams {
    pub text_document: DocumentRef,
    /// The selected text, in the file's positions. Each selection is cut into
    /// statements on its own, in file order. None, or only white space: the whole
    /// file.
    pub selections: Vec<TextRange>,
    /// As for a preview.
    pub row_limit: u32,
    pub timeout_seconds: u32,
    /// As for `ScratchRunParams`; for the whole run.
    #[serde(default)]
    #[ts(optional)]
    pub target: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub accepted: Option<AcceptedTarget>,
    /// Names this run in its progress.
    pub progress_token: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ScratchRunProgress.ts")]
pub struct ScratchRunProgress {
    pub progress_token: String,
    pub step: ScratchRunStep,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export_to = "ScratchRunStep.ts")]
pub enum ScratchRunStep {
    /// The run starts: its statements, in order, none of them run yet.
    Planned {
        /// The file's name, as the header shows it.
        file: String,
        target: String,
        statements: Vec<PlannedStatement>,
    },
    /// The statement with this 0-based index is sent.
    Running { index: u32 },
    /// The statement ended, or will not run: its result is the one of a single
    /// statement, `NotSent` (refused by the guard) or `NotRun` (the run stopped before
    /// it) with the reason in its problem when it did not run.
    Done {
        index: u32,
        result: Box<PreviewResult>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "PlannedStatement.ts")]
pub struct PlannedStatement {
    /// From its first word to its last, in the file.
    pub range: TextRange,
    /// Its first line, cut at 80 characters; ends in `…` when the cut is made or the
    /// statement goes on.
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ScratchRunEnd.ts")]
pub struct ScratchRunEnd {
    pub ended: ScratchRunEnded,
    /// From the first statement sent to the end.
    pub elapsed_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ScratchRunEnded.ts")]
pub enum ScratchRunEnded {
    /// Every statement was sent or refused.
    Finished,
    Cancelled,
    ConnectionLost,
    /// The results of the run reached the size a run keeps.
    SizeLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ScratchRunParams.ts")]
pub struct ScratchRunParams {
    pub text_document: DocumentRef,
    /// The cursor, 0-based, the character in UTF-16 units: the statement it is in, from
    /// its first word to its `;`; outside any, the nearest one above, else the first.
    pub line: u32,
    pub character: u32,
    /// As for a preview.
    pub row_limit: u32,
    pub timeout_seconds: u32,
    /// The dbt target to run on; absent, empty or the editor's own: the live
    /// connection.
    #[serde(default)]
    #[ts(optional)]
    pub target: Option<String>,
    /// For another target: the host, port and user the user accepted for it. The run
    /// is refused when the target now resolves to another one.
    #[serde(default)]
    #[ts(optional)]
    pub accepted: Option<AcceptedTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "RunTargetParams.ts")]
pub struct RunTargetParams {
    /// A target of the project's dbt profile.
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CheckParams.ts")]
pub struct CheckParams {
    pub text_document: DocumentRef,
    /// As for a preview: `dbtS2.live.fallbackTarget`.
    #[serde(default)]
    #[ts(optional)]
    pub fallback_target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CheckOutcomeName.ts")]
pub enum CheckOutcomeName {
    /// SingleStore accepts the SQL, with the columns lineage traced.
    Clean,
    /// SingleStore accepts the SQL, with other columns than lineage traced.
    Differs,
    Rejected,
    /// Nothing was sent: the guard refused it, or a table it reads is missing.
    NotSent,
    /// A newer check of the file replaced this one, or the connection went.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CheckResult.ts")]
pub struct CheckResult {
    pub outcome: CheckOutcomeName,
    pub model: String,
    /// The problem published, or why nothing was sent.
    pub message: Option<String>,
    /// SingleStore's columns, when it accepted the SQL.
    pub columns: Vec<ResultColumnType>,
    /// The statement as sent, or as it would have been.
    pub sql: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ResultColumnType.ts")]
pub struct ResultColumnType {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
}

/// The shape of `fixtures/live/goldens/result_page_type_probe.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ResultPage.ts")]
pub struct ResultPage {
    pub columns: Vec<ResultColumn>,
    /// One array per row, one cell per column.
    pub rows: Vec<Vec<ResultCell>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ResultColumn.ts")]
pub struct ResultColumn {
    pub name: String,
    /// SingleStore's name of the type.
    #[serde(rename = "type")]
    pub type_name: String,
    pub kind: CellKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CellKind.ts")]
pub enum CellKind {
    Number,
    Text,
    Time,
    Json,
    Binary,
}

/// A value as exact text, or null, or the first 2,000 characters of a longer text
/// with its whole length in characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export_to = "ResultCell.ts")]
pub enum ResultCell {
    Null,
    Text(String),
    Long { text: String, length: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CellTextParams.ts")]
pub struct CellTextParams {
    pub result_id: u32,
    /// 0-based, as in the page.
    pub row: u32,
    pub column: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "CellText.ts")]
pub struct CellText {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "StatementLog.ts")]
pub struct StatementLog {
    /// The file every statement sent to the warehouse is written to.
    pub path: String,
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlaceholderInfo.ts")]
pub struct PlaceholderInfo {
    pub name: String,
    /// The file that reads it, project-relative (`~/` for the home folder), or what
    /// needs it.
    pub needed_by: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "TextPosition.ts")]
pub struct TextPosition {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "TextRange.ts")]
pub struct TextRange {
    pub start: TextPosition,
    pub end: TextPosition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "FileLocation.ts")]
pub struct FileLocation {
    pub uri: String,
    pub range: TextRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "DocumentRef.ts")]
pub struct DocumentRef {
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DocumentPosition.ts")]
pub struct DocumentPosition {
    pub text_document: DocumentRef,
    pub position: TextPosition,
}

/// A column of a model, seed, snapshot or source.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export_to = "ColumnRef.ts")]
pub struct ColumnRef {
    /// dbt unique id, e.g. `model.shop.orders`.
    pub node: String,
    /// What users call it: the model name, or `source_name.table`.
    pub display: String,
    /// Lowercase.
    pub column: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ColumnAtKind.ts")]
pub enum ColumnAtKind {
    /// An output column of this file's model.
    Output,
    /// A column of an upstream model or source, as read here.
    Upstream,
    /// A column of a CTE or subquery; `columns` are what it comes from.
    Step,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ColumnAt.ts")]
pub struct ColumnAt {
    /// As written at the position.
    pub name: String,
    pub kind: ColumnAtKind,
    /// One for `output` and `upstream`; for `step`, every model column it comes from.
    pub columns: Vec<ColumnRef>,
    pub stale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "NoLineageReason.ts")]
pub enum NoLineageReason {
    /// The project is still being read.
    Indexing,
    /// The project could not be read at all; `error` says why.
    ProjectNotRead,
    /// Turned off with `enabled: false`.
    Disabled,
    /// Not a model, seed or snapshot of the project: a macro, a test, an analysis,
    /// or a file outside the project.
    NotInProject,
    /// dbt could not load the file; `error` is its message.
    LoadFailed,
    /// A model that did not compile; `error` is dbt's message, also in Problems.
    NotCompiled,
}

/// Why a file has no lineage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "NoLineage.ts")]
pub struct NoLineage {
    pub reason: NoLineageReason,
    /// Project-relative; null when the reason is about the whole project.
    pub file: Option<String>,
    /// What dbt said, for `loadFailed`, `notCompiled` and `projectNotRead`.
    pub error: Option<String>,
    /// What is wrong and what to do next, in plain words.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "TraceDirection.ts")]
pub enum TraceDirection {
    /// "Comes from".
    Upstream,
    /// "Feeds into".
    Downstream,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "TraceLevelParams.ts")]
pub struct TraceLevelParams {
    pub column: ColumnRef,
    pub direction: TraceDirection,
}

/// One level of a column trace, for a lazily expanded tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export_to = "TraceLevel.ts")]
pub struct TraceLevel {
    pub column: ColumnRef,
    pub direction: TraceDirection,
    pub items: Vec<TraceItem>,
    /// Why the column has no upstream, when it is untraced.
    pub gap: Option<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "TraceItem.ts")]
pub struct TraceItem {
    /// dbt unique id of the model, seed, snapshot or source.
    pub node: String,
    /// What users call it: the model name, or `source_name.table`.
    pub model: String,
    /// Lowercase; null for a row use: the model filters or joins on the traced column.
    pub column: Option<String>,
    /// The database the model writes to (staging, vault, marts, ...); null outside
    /// the project.
    pub layer: Option<String>,
    /// How the value is made: copied, renamed, cast, computed, aggregated, window,
    /// condition; for a row use: filter, join key, group key, sort key, having.
    pub how: String,
    /// E.g. "may come from more than one table"; null when nothing unusual.
    pub note: Option<String>,
    /// Where the column is computed, or where the model uses it.
    pub location: Option<FileLocation>,
    pub expandable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "NeighbourhoodParams.ts")]
pub struct NeighbourhoodParams {
    /// The centre: a model file ...
    #[serde(default)]
    #[ts(optional)]
    pub text_document: Option<DocumentRef>,
    /// ... or a unique id or model name.
    #[serde(default)]
    #[ts(optional)]
    pub node: Option<String>,
    /// Narrow the graph to this column's path.
    #[serde(default)]
    #[ts(optional)]
    pub column: Option<String>,
    /// Node hops each side; default 1.
    #[serde(default)]
    #[ts(optional)]
    pub upstream: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub downstream: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export_to = "GraphPayload.ts")]
pub struct GraphPayload {
    pub centre: String,
    /// The column the graph is narrowed to, if any.
    pub column: Option<String>,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export_to = "GraphNode.ts")]
pub struct GraphNode {
    pub id: String,
    pub display: String,
    /// model, seed, snapshot, source or relation (outside the project).
    pub kind: String,
    /// The database the node writes to (staging, vault, marts, ...).
    pub layer: String,
    /// `docs.node_color`.
    pub color: Option<String>,
    /// table, view, incremental, ephemeral, seed or other.
    pub materialization: String,
    /// Negative upstream, 0 for the centre, positive downstream.
    pub distance: i32,
    pub uri: Option<String>,
    /// Only the columns involved; all of the centre's when no column is picked.
    pub columns: Vec<GraphColumn>,
    /// Why the node has no lineage, in plain words.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "GraphColumn.ts")]
pub struct GraphColumn {
    pub name: String,
    pub data_type: Option<String>,
    /// declared, traced, uncertain or untraced.
    pub coverage: String,
    /// The reason and the fix, for an untraced or uncertain column.
    pub note: Option<String>,
    /// Named by the node's `primary_key` setting.
    pub primary_key: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "GraphEdgeKind.ts")]
pub enum GraphEdgeKind {
    /// Column to column: the value flows.
    Column,
    /// Column to node: the node filters or joins on it.
    Rows,
    /// Node to node, for the collapsed view.
    Model,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "GraphEndpoint.ts")]
pub struct GraphEndpoint {
    pub node: String,
    pub column: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "GraphEdge.ts")]
pub struct GraphEdge {
    pub kind: GraphEdgeKind,
    pub from: GraphEndpoint,
    pub to: GraphEndpoint,
    /// copied, renamed, computed, aggregated, window, filter, join key, ...
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ImpactReportParams.ts")]
pub struct ImpactReportParams {
    pub column: ColumnRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ImpactReport.ts")]
pub struct ImpactReport {
    /// Ready to paste into a merge request; links are project-relative with `#L<line>`.
    pub markdown: String,
    pub value_flow_columns: u32,
    pub value_flow_models: u32,
    pub row_use_models: u32,
    pub stale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "RenderVariantName.ts")]
pub enum RenderVariantName {
    Normal,
    /// Incremental models only: as on `--full-refresh`.
    FullRefresh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CompiledSqlParams.ts")]
pub struct CompiledSqlParams {
    pub text_document: DocumentRef,
    /// Default: normal.
    #[serde(default)]
    #[ts(optional)]
    pub variant: Option<RenderVariantName>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "CompiledSql.ts")]
pub struct CompiledSql {
    /// Without the lines dbt adds only for itself; ranges for [`MapRangeParams`] are
    /// in this text.
    pub sql: String,
    pub variant: RenderVariantName,
    /// Every variant this model renders in.
    pub variants: Vec<RenderVariantName>,
    pub stale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MapDirection.ts")]
pub enum MapDirection {
    TemplateToCompiled,
    CompiledToTemplate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MapRangeParams.ts")]
pub struct MapRangeParams {
    /// The model file, also when mapping from its compiled SQL.
    pub text_document: DocumentRef,
    #[serde(default)]
    #[ts(optional)]
    pub variant: Option<RenderVariantName>,
    pub direction: MapDirection,
    pub range: TextRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "MappedRanges.ts")]
pub struct MappedRanges {
    /// Every copy on the other side (a template line can render more than once).
    pub ranges: Vec<TextRange>,
    /// False when only the enclosing `{{ ... }}` call, or its whole output, is known.
    pub exact: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CoverageSummary.ts")]
pub struct CoverageSummary {
    pub models: u32,
    pub compiled: u32,
    pub traced: u32,
    pub columns: u32,
    pub certain_columns: u32,
    pub uncertain_columns: u32,
    pub untraced_columns: u32,
    pub traced_share: f64,
    /// At most 500, in dependency order.
    pub untraced: Vec<GapItem>,
    pub models_not_compiled: Vec<GapItem>,
    pub partial_sources: Vec<PartialSourceItem>,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "GapItem.ts")]
pub struct GapItem {
    pub node: String,
    pub display: String,
    /// Null for a whole model.
    pub column: Option<String>,
    pub reason: String,
    pub fix: String,
    pub location: Option<FileLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PartialSourceItem.ts")]
pub struct PartialSourceItem {
    pub source: String,
    pub missing_columns: Vec<String>,
    pub read_by: Vec<String>,
    pub location: Option<FileLocation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ChunkPlanParams.ts")]
pub struct ChunkPlanParams {
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "NodeOfFileParams.ts")]
pub struct NodeOfFileParams {
    pub uri: String,
}

/// The node a file of the project defines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "NodeOfFile.ts")]
pub struct NodeOfFile {
    /// The name `ref()` takes.
    pub name: String,
    /// model, seed or snapshot.
    pub kind: String,
    /// The node's unique id.
    pub node: String,
}

/// How a planned change ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlannedOutcome.ts")]
pub enum PlannedOutcome {
    /// `edit` holds the change.
    Changes,
    /// There is nothing to change; `message` says so.
    Nothing,
    /// The change cannot be made; `message` says why.
    Refused,
}

/// A change the server planned and the editor makes: the answer of `planSources` and
/// `describe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlannedChange.ts")]
pub struct PlannedChange {
    pub outcome: PlannedOutcome,
    /// One sentence: what the edit does, or why there is none.
    pub message: String,
    /// The edit, as the editor's `WorkspaceEdit`; null unless the outcome is `changes`.
    #[ts(type = "unknown")]
    pub edit: Option<serde_json::Value>,
    /// The URIs of the files the edit changes or creates: the editor saves the ones
    /// that had no unsaved changes before.
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MissingSourceKind.ts")]
pub enum MissingSourceKind {
    /// A `source('a', 'b')` call that no YAML declares.
    UndeclaredCall,
    /// A `database.table` written by hand that no node of the project writes.
    HandWrittenTable,
}

/// A table the project reads and no sources file declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MissingSource.ts")]
pub struct MissingSource {
    pub kind: MissingSourceKind,
    /// The source's name: as the call writes it; for a hand-written table the name
    /// dbt S2 suggests (the one source of that database, else the database's name).
    pub source: String,
    pub table: String,
    /// The table's database; null for an undeclared call, which names none.
    pub database: Option<String>,
    /// The places that read it, at most 20.
    pub read_by: Vec<FileLocation>,
    /// How many places read it in all.
    pub readers: u32,
    /// The sources file it belongs in, project-relative, when one stands out: the file
    /// that declares that source, else the one file with a source of that database.
    pub suggested_file: Option<String>,
    /// How many of its columns dbt S2 knows from the warehouse; they are written too.
    pub known_columns: u32,
}

/// A YAML file of the project with a `sources:` list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "SourceFile.ts")]
pub struct SourceFile {
    /// Project-relative.
    pub file: String,
    /// The names of the sources it declares, in its order.
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "MissingSources.ts")]
pub struct MissingSources {
    /// Undeclared calls first, each group by source and table.
    pub items: Vec<MissingSource>,
    pub source_files: Vec<SourceFile>,
    /// Where a new sources file goes when the project has none to add to,
    /// project-relative: `models/sources.yml` under the first folder of models.
    pub new_file: String,
}

/// A table to declare, and the file that declares it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "SourceToAdd.ts")]
pub struct SourceToAdd {
    pub source: String,
    pub table: String,
    /// Written as the source's `database` and `schema` when the source is new; left out
    /// for a call whose database is not known.
    #[serde(default)]
    #[ts(optional)]
    pub database: Option<String>,
    /// Project-relative: a YAML file of the project, or one to create.
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlanSourcesParams.ts")]
pub struct PlanSourcesParams {
    pub items: Vec<SourceToAdd>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ConvertToModelParams.ts")]
pub struct ConvertToModelParams {
    /// A model of the project, or scratch SQL (an untitled editor included).
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ConvertToModelResult.ts")]
pub struct ConvertToModelResult {
    pub outcome: PlannedOutcome,
    /// One sentence: what was written as `ref()` and `source()`, or why nothing was.
    pub message: String,
    /// For a model of the project: the edit of its file, as the editor's
    /// `WorkspaceEdit` with the annotation the preview shows. Null for scratch SQL.
    #[ts(type = "unknown")]
    pub edit: Option<serde_json::Value>,
    /// For scratch SQL: the whole text of the model to write. Null for a model.
    pub text: Option<String>,
    /// The places written as `ref()` or `source()`.
    pub replaced: u32,
    /// The tables the file reads that the project does not have, as `database.table`:
    /// they stay as written until a source declares them.
    pub unknown_tables: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModelDocsParams.ts")]
pub struct ModelDocsParams {
    /// A model's or snapshot's template, or a properties file.
    pub text_document: DocumentRef,
    /// In a properties file: the place whose model entry is meant.
    #[serde(default)]
    #[ts(optional)]
    pub position: Option<TextPosition>,
}

/// What the properties file says of a column, against what the model returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DocColumnState.ts")]
pub enum DocColumnState {
    /// Listed, with a description.
    Described,
    /// Listed, without a description.
    Listed,
    /// The model returns it and the properties file does not list it.
    NotInYaml,
    /// The properties file lists it and the model no longer returns it.
    NotReturned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DocColumn.ts")]
pub struct DocColumn {
    pub name: String,
    /// The engine's type when live, else the type dbt S2 infers; null when unknown.
    pub data_type: Option<String>,
    /// As the properties file writes it; for one written with Jinja, as dbt renders it.
    pub description: String,
    pub state: DocColumnState,
    /// The names of its tests, as the properties file writes them (`unique`,
    /// `not_null`, `relationships`).
    pub tests: Vec<String>,
    /// The description is written with Jinja (`{{ doc('x') }}`): it is edited in the
    /// file, not here.
    pub read_only: bool,
}

/// A model, seed, snapshot or source next to the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DocNeighbour.ts")]
pub struct DocNeighbour {
    /// The model's name, or `source_name.table`.
    pub name: String,
    /// model, seed, snapshot or source.
    pub kind: String,
    /// Its file; null for a relation without one.
    pub uri: Option<String>,
}

/// A model as its properties file and its SQL describe it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModelDocs.ts")]
pub struct ModelDocs {
    /// The node's unique id.
    pub node: String,
    pub name: String,
    /// model or snapshot.
    pub kind: String,
    /// table, view, incremental, ephemeral or other.
    pub materialization: String,
    pub tags: Vec<String>,
    /// The template's file.
    pub uri: String,
    /// The entry in the properties file; null when the model has none yet.
    pub entry: Option<FileLocation>,
    /// Where a save writes, project-relative: the file of the entry, or the file an
    /// entry would be written to.
    pub writes_to: String,
    /// A save creates `writes_to`.
    pub creates_file: bool,
    pub description: String,
    /// The model's description is written with Jinja: it is edited in the file.
    pub description_read_only: bool,
    /// What the model returns, in its order, then what only the properties file lists.
    pub columns: Vec<DocColumn>,
    /// The names of the model's own tests, as the properties file writes them.
    pub tests: Vec<String>,
    pub parents: Vec<DocNeighbour>,
    pub children: Vec<DocNeighbour>,
    /// Why descriptions cannot be saved from here (columns in brackets, an anchor);
    /// null when they can.
    pub not_editable: Option<String>,
    /// The SQL on screen changed since the columns were read.
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ColumnDescription.ts")]
pub struct ColumnDescription {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DescribeParams.ts")]
pub struct DescribeParams {
    /// The node's unique id, as [`ModelDocs::node`] gave it.
    pub node: String,
    /// The model's description; left out when it does not change.
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
    /// The columns whose description changes; a column the properties file does not
    /// list yet is added.
    pub columns: Vec<ColumnDescription>,
}

/// What each chunk of a model's rebuild reads: the lens and the quick pick it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ChunkPlanView.ts")]
pub struct ChunkPlanView {
    pub model: String,
    /// Why the model is not rebuilt in chunks; null when it is.
    pub not_chunked: Option<String>,
    /// The first line of `dbt-s2 chunks`.
    pub summary: String,
    /// The lens title; empty when the model is not rebuilt in chunks.
    pub lens: String,
    /// The quick pick's title; empty when there is no input to list.
    pub pick_title: String,
    /// What was checked and what was found; for a rebuild that splits its result,
    /// how it splits it.
    pub checked: String,
    pub inputs: Vec<ChunkPlanInputView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ChunkPlanInputView.ts")]
pub struct ChunkPlanInputView {
    pub name: String,
    /// `its part, by <key>` or `all of it`.
    pub detail: String,
    /// Where the model reads it, in the template.
    pub uri: String,
    pub range: TextRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "ExplainRuleParams.ts")]
pub struct ExplainRuleParams {
    pub rule: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "RuleExplanation.ts")]
pub struct RuleExplanation {
    pub rule: String,
    pub text: String,
}

/// A setting that changes nothing, said in a sentence; the client offers *Show Rules*.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "SettingChangesNothing.ts")]
pub struct SettingChangesNothing {
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "TurnOffRuleParams.ts")]
pub struct TurnOffRuleParams {
    pub rule: String,
}

/// The edit of the project file that turns a rule off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "TurnOffRuleResult.ts")]
pub struct TurnOffRuleResult {
    /// The file is not there yet: it is created first, and the edit is its text.
    pub creates_the_file: bool,
    pub edit: PlannedEdit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export_to = "RefactorFileParams.ts")]
pub struct RefactorFileParams {
    pub uri: String,
}

/// What *Refactor File* found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "RefactorFileOutcome.ts")]
pub enum RefactorFileOutcome {
    /// There is an edit to preview.
    Changes,
    NothingToDo,
    NothingProven,
    NotCompiling,
    NotAModel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "RefactorFileResult.ts")]
pub struct RefactorFileResult {
    pub outcome: RefactorFileOutcome,
    /// Said once the edit is applied, or at once when there is none.
    pub message: String,
    /// The report, as text; empty when there is none to show.
    pub report: String,
    /// The edit, as the editor's `WorkspaceEdit`, with the annotation the preview shows.
    #[ts(type = "unknown")]
    pub edit: Option<serde_json::Value>,
    pub places: u32,
    pub rules: u32,
}

/// A change the editor was given, with what it leaves to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ChangePlacesParams.ts")]
pub struct ChangePlacesParams {
    /// The first line of the report: what is changed.
    pub title: String,
    /// The edits, by which the client tells that the change was made.
    pub edits: Vec<PlannedEdit>,
    pub renamed_files: Vec<PlannedRename>,
    pub by_hand: Vec<ChangePlace>,
    pub look_at: Vec<ChangePlace>,
    /// "After the rename".
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlannedEdit.ts")]
pub struct PlannedEdit {
    pub uri: String,
    /// In the text the change was planned on.
    pub range: TextRange,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "PlannedRename.ts")]
pub struct PlannedRename {
    pub old_uri: String,
    pub new_uri: String,
}

/// A place the change does not edit, and why the user should.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ChangePlace.ts")]
pub struct ChangePlace {
    pub uri: String,
    pub range: TextRange,
    /// `file:line:column`, project-relative, 1-based.
    pub place: String,
    pub reason: String,
}

/// The commands that run dbt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtCommandKind.ts")]
pub enum DbtCommandKind {
    BuildModel,
    BuildWithUpstream,
    BuildWithDownstream,
    BuildWithBoth,
    RunModel,
    TestModel,
    BuildProject,
    /// The commands of the modified nodes, one per verb of dbt, and the clone before a
    /// run. They come from `dbtS2/modifiedCommand`, not `dbtS2/dbtCommand`.
    ModifiedBuild,
    ModifiedRun,
    ModifiedTest,
    ModifiedSeed,
    ModifiedSnapshot,
    ModifiedCompile,
    ModifiedClone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtCommandParams.ts")]
pub struct DbtCommandParams {
    pub command: DbtCommandKind,
    /// The model's file; none for `buildProject`.
    #[serde(default)]
    #[ts(optional)]
    pub uri: Option<String>,
    /// The model by name, when no file is given: a run again from the list.
    #[serde(default)]
    #[ts(optional)]
    pub model: Option<String>,
    /// `dbtS2.dbt.buildArgs`.
    #[serde(default)]
    pub build_args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtCommandLine.ts")]
pub struct DbtCommandLine {
    /// After the program, each one argument of the task.
    pub arguments: Vec<String>,
    /// As the user reads it, the program shown as `dbt`.
    pub command_line: String,
    /// `Build Model stg_orders`.
    pub title: String,
    pub model: Option<String>,
    /// The project's name.
    pub project: String,
    /// Where dbt writes `run_results.json`: absolute.
    pub target_path: String,
    /// Asked before the run, for `buildProject`.
    pub question: Option<String>,
}

/// The commands of dbt that build nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ProjectTaskKind.ts")]
pub enum ProjectTaskKind {
    CleanProject,
    GenerateDocs,
    OpenDocs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ProjectTaskParams.ts")]
pub struct ProjectTaskParams {
    pub task: ProjectTaskKind,
    /// `dbtS2.docs.port`; 8580 when left out.
    #[serde(default)]
    #[ts(optional)]
    pub docs_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ProjectTaskLine.ts")]
pub struct ProjectTaskLine {
    /// After the program, each one argument of the task.
    pub arguments: Vec<String>,
    /// As the user reads it, the program shown as `dbt`.
    pub command_line: String,
    /// `Clean Project`.
    pub title: String,
    /// The project's name.
    pub project: String,
    /// Asked before the run, for `cleanProject`.
    pub question: Option<String>,
    /// Where the docs site answers, for `openDocs`.
    pub url: Option<String>,
    /// Whether the target folder holds what `dbt docs serve` reads: a build, a run or
    /// `generateDocs` wrote it.
    pub docs_generated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtRunEndedParams.ts")]
pub struct DbtRunEndedParams {
    pub command: DbtCommandKind,
    #[serde(default)]
    #[ts(optional)]
    pub model: Option<String>,
    /// For a modified command: [`ModifiedStepLine::selection`], which the list of runs
    /// keeps.
    #[serde(default)]
    #[ts(optional)]
    pub selection: Option<String>,
    /// As [`DbtCommandLine::target_path`] gave it.
    pub target_path: String,
    /// RFC 3339.
    pub started: String,
    /// RFC 3339.
    pub ended: String,
    pub exit_code: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtMessageSeverity.ts")]
pub enum DbtMessageSeverity {
    Error,
    Warning,
}

/// The one message at the end of a run; none when every model built and every test
/// passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtRunEnded.ts")]
pub struct DbtRunEnded {
    pub message: Option<String>,
    pub severity: DbtMessageSeverity,
    /// The message offers `Show Runs`.
    pub show_runs: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtRuns.ts")]
pub struct DbtRuns {
    pub runs: Vec<DbtRunRow>,
}

/// A row of Show Runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "DbtRunRow.ts")]
pub struct DbtRunRow {
    pub command: DbtCommandKind,
    pub model: Option<String>,
    /// `Build Model stg_orders`.
    pub label: String,
    /// `built · 14:02`.
    pub description: String,
    /// The command line as shown.
    pub detail: String,
}

/// How a file differs from the checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ChangeStatus.ts")]
pub enum ChangeStatus {
    Modified,
    Added,
    Deleted,
    /// `ChangedFile::path` is the new place, `old_path` the one it left.
    Renamed,
}

/// Lines of the file as it is now, 1-based, both ends included. A change that only
/// deletes lines is the line before and the line after the deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ChangedLines.ts")]
pub struct ChangedLines {
    pub start: u32,
    pub end: u32,
}

/// One file the checkpoint differs on, as git says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ChangedFile.ts")]
pub struct ChangedFile {
    /// Relative to the project folder, with `/`.
    pub path: String,
    pub status: ChangeStatus,
    /// The place a renamed file left.
    #[serde(default)]
    #[ts(optional)]
    pub old_path: Option<String>,
    /// Empty for a file that is added, deleted or only renamed: whole, gone or the same.
    #[serde(default)]
    pub lines: Vec<ChangedLines>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedNodesParams.ts")]
pub struct ModifiedNodesParams {
    pub files: Vec<ChangedFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedKind.ts")]
pub enum ModifiedKind {
    Model,
    Snapshot,
    Seed,
    Source,
    /// A singular test.
    Test,
    /// Only a macro file that was deleted: what it defined is not known any more.
    Macro,
}

/// A node, source or test the changes touch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedRow.ts")]
pub struct ModifiedRow {
    pub kind: ModifiedKind,
    /// As dbt selects it; a source is `source.table`.
    pub name: String,
    /// Why, in the order found: `template`, `added`, `renamed`, `seedData`,
    /// `properties`, `deleted`, `macro <name>`. None for a row of `in_chain`.
    pub reasons: Vec<String>,
    /// Project-relative: the node's file, or the properties file of a source.
    pub file: String,
    /// False for a source, a deleted file and a node that is turned off.
    pub buildable: bool,
    /// What the lens of the model's file says about its last run (`built in 0.2 s ·
    /// 14:02`, `failed · 14:02 · changed since`), from the same record of runs; absent
    /// for a node that never ran in this project, and for any row but a model's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_run: Option<String>,
}

/// A file with something to say besides rows, such as `dbt_project.yml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedNote.ts")]
pub struct ModifiedNote {
    pub file: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedNodesResult.ts")]
pub struct ModifiedNodesResult {
    /// Upstream first; singular tests, then deleted files, last.
    pub rows: Vec<ModifiedRow>,
    /// What `state:modified+,+state:modified` selects besides the rows: downstream of
    /// one modified node and upstream of another. Upstream first.
    pub in_chain: Vec<ModifiedRow>,
    pub notes: Vec<ModifiedNote>,
    /// Project-relative: changed files that touch no node.
    pub other_files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedScope.ts")]
pub enum ModifiedScope {
    /// Every name of `selection`.
    All,
    /// The one name of `selection`.
    One,
    /// `state:modified+,+state:modified`; `selection` is not used.
    Chain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedStateMode.ts")]
pub enum ModifiedStateMode {
    None,
    /// `--defer --state`.
    Defer,
    /// A `dbt clone` of what the nodes read, then the run.
    Clone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedVerb.ts")]
pub enum ModifiedVerb {
    Build,
    Run,
    Test,
    Seed,
    Snapshot,
    Compile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedCommandParams.ts")]
pub struct ModifiedCommandParams {
    pub scope: ModifiedScope,
    pub mode: ModifiedStateMode,
    pub verb: ModifiedVerb,
    /// The names of `ModifiedRow::name`, for `all` and `one`, and for a `chain` that clones.
    #[serde(default)]
    pub selection: Vec<String>,
    /// The folder of the state's `manifest.json`, as dbt is given it: project-relative
    /// or absolute. Needed for `chain`, `defer` and `clone`.
    #[serde(default)]
    #[ts(optional)]
    pub state_path: Option<String>,
    /// `dbtS2.dbt.buildArgs`.
    #[serde(default)]
    pub build_args: Vec<String>,
}

/// One run of dbt of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedStepLine.ts")]
pub struct ModifiedStepLine {
    pub command: DbtCommandKind,
    /// `Build Modified`.
    pub title: String,
    /// After the program, each one argument of the task.
    pub arguments: Vec<String>,
    /// As the user reads it, the program shown as `dbt`.
    pub command_line: String,
    /// What the list of runs keeps, without the state flags; give it back in
    /// `DbtRunEndedParams::selection`.
    pub selection: String,
    /// Where dbt writes `run_results.json`: absolute.
    pub target_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ModifiedCommandResult.ts")]
pub struct ModifiedCommandResult {
    /// The clone first, when there is one, then the run.
    pub steps: Vec<ModifiedStepLine>,
    /// The project's name.
    pub project: String,
}

/// Writes one `.ts` file per payload type, plus `methods.ts` with the method names.
pub fn export_typescript(out_dir: &Path) -> Result<(), ts_rs::ExportError> {
    let config = ts_rs::Config::new().with_out_dir(out_dir);
    InitializationOptions::export_all(&config)?;
    StatusParams::export_all(&config)?;
    DocumentPosition::export_all(&config)?;
    ColumnAt::export_all(&config)?;
    TraceLevelParams::export_all(&config)?;
    TraceLevel::export_all(&config)?;
    NeighbourhoodParams::export_all(&config)?;
    GraphPayload::export_all(&config)?;
    ImpactReportParams::export_all(&config)?;
    ImpactReport::export_all(&config)?;
    CompiledSqlParams::export_all(&config)?;
    CompiledSql::export_all(&config)?;
    MapRangeParams::export_all(&config)?;
    MappedRanges::export_all(&config)?;
    CoverageSummary::export_all(&config)?;
    NoLineage::export_all(&config)?;
    ConnectionTarget::export_all(&config)?;
    GoLiveParams::export_all(&config)?;
    GoLiveResult::export_all(&config)?;
    SyncCatalogResult::export_all(&config)?;
    PreviewParams::export_all(&config)?;
    PreviewResult::export_all(&config)?;
    CheckParams::export_all(&config)?;
    ScratchRunParams::export_all(&config)?;
    ScratchFileRunParams::export_all(&config)?;
    ScratchRunProgress::export_all(&config)?;
    ScratchRunEnd::export_all(&config)?;
    RunTargetParams::export_all(&config)?;
    PlanParams::export_all(&config)?;
    PlanResult::export_all(&config)?;
    CheckResult::export_all(&config)?;
    CellTextParams::export_all(&config)?;
    CellText::export_all(&config)?;
    StatementLog::export_all(&config)?;
    RulesOptions::export_all(&config)?;
    ShowRulesResult::export_all(&config)?;
    ProjectFileStarter::export_all(&config)?;
    SettingChangesNothing::export_all(&config)?;
    TurnOffRuleParams::export_all(&config)?;
    TurnOffRuleResult::export_all(&config)?;
    TextAnalysedParams::export_all(&config)?;
    ChunkPlanParams::export_all(&config)?;
    MissingSources::export_all(&config)?;
    PlanSourcesParams::export_all(&config)?;
    PlannedChange::export_all(&config)?;
    ConvertToModelParams::export_all(&config)?;
    ConvertToModelResult::export_all(&config)?;
    ModelDocsParams::export_all(&config)?;
    ModelDocs::export_all(&config)?;
    DescribeParams::export_all(&config)?;
    NodeOfFileParams::export_all(&config)?;
    ProjectTaskParams::export_all(&config)?;
    ProjectTaskLine::export_all(&config)?;
    NodeOfFile::export_all(&config)?;
    ChunkPlanView::export_all(&config)?;
    ExplainRuleParams::export_all(&config)?;
    RuleExplanation::export_all(&config)?;
    RefactorFileParams::export_all(&config)?;
    RefactorFileResult::export_all(&config)?;
    StyleEditorOptions::export_all(&config)?;
    EditorOptions::export_all(&config)?;
    FormatDocumentParams::export_all(&config)?;
    FormatDocumentResult::export_all(&config)?;
    TextEditView::export_all(&config)?;
    ChangePlacesParams::export_all(&config)?;
    DbtCommandParams::export_all(&config)?;
    DbtCommandLine::export_all(&config)?;
    DbtRunEndedParams::export_all(&config)?;
    DbtRunEnded::export_all(&config)?;
    DbtRuns::export_all(&config)?;
    ModifiedNodesParams::export_all(&config)?;
    ModifiedNodesResult::export_all(&config)?;
    ModifiedCommandParams::export_all(&config)?;
    ModifiedCommandResult::export_all(&config)?;
    std::fs::write(out_dir.join("methods.ts"), render_method_names())?;
    Ok(())
}

fn render_method_names() -> String {
    let names = [
        ("STATUS", method::STATUS),
        ("TEXT_ANALYSED", method::TEXT_ANALYSED),
        ("COLUMN_AT", method::COLUMN_AT),
        ("TRACE_LEVEL", method::TRACE_LEVEL),
        ("NEIGHBOURHOOD", method::NEIGHBOURHOOD),
        ("IMPACT_REPORT", method::IMPACT_REPORT),
        ("COMPILED_SQL", method::COMPILED_SQL),
        ("MAP_RANGE", method::MAP_RANGE),
        ("COVERAGE", method::COVERAGE),
        ("REINDEX", method::REINDEX),
        ("INSTALL_PACKAGES", method::INSTALL_PACKAGES),
        ("CONNECTION_TARGET", method::CONNECTION_TARGET),
        ("GO_LIVE", method::GO_LIVE),
        ("GO_OFFLINE", method::GO_OFFLINE),
        ("SYNC_CATALOG", method::SYNC_CATALOG),
        ("PREVIEW_ROWS", method::PREVIEW_ROWS),
        ("CHECK_MODEL", method::CHECK_MODEL),
        ("RUN_SCRATCH", method::RUN_SCRATCH),
        ("RUN_SCRATCH_FILE", method::RUN_SCRATCH_FILE),
        ("SCRATCH_RUN_PROGRESS", method::SCRATCH_RUN_PROGRESS),
        ("RUN_TARGET", method::RUN_TARGET),
        ("EXPLAIN_QUERY", method::EXPLAIN_QUERY),
        ("PROFILE_QUERY", method::PROFILE_QUERY),
        ("CELL_TEXT", method::CELL_TEXT),
        ("STATEMENT_LOG", method::STATEMENT_LOG),
        ("FORGET_WAREHOUSE_COLUMNS", method::FORGET_WAREHOUSE_COLUMNS),
        ("CHUNK_PLAN", method::CHUNK_PLAN),
        ("EXPLAIN_RULE", method::EXPLAIN_RULE),
        ("REFACTOR_FILE", method::REFACTOR_FILE),
        ("SETTING_CHANGES_NOTHING", method::SETTING_CHANGES_NOTHING),
        ("TURN_OFF_RULE", method::TURN_OFF_RULE),
        ("RULES_OPTIONS", method::RULES_OPTIONS),
        ("SHOW_RULES", method::SHOW_RULES),
        ("PROJECT_FILE_STARTER", method::PROJECT_FILE_STARTER),
        ("EDITOR_OPTIONS", method::EDITOR_OPTIONS),
        ("FORMAT_DOCUMENT", method::FORMAT_DOCUMENT),
        ("CHANGE_PLACES", method::CHANGE_PLACES),
        ("DBT_COMMAND", method::DBT_COMMAND),
        ("DBT_RUN_ENDED", method::DBT_RUN_ENDED),
        ("DBT_RUNS", method::DBT_RUNS),
        ("MODIFIED_NODES", method::MODIFIED_NODES),
        ("MODIFIED_COMMAND", method::MODIFIED_COMMAND),
        ("MISSING_SOURCES", method::MISSING_SOURCES),
        ("PLAN_SOURCES", method::PLAN_SOURCES),
        ("CONVERT_TO_MODEL", method::CONVERT_TO_MODEL),
        ("MODEL_DOCS", method::MODEL_DOCS),
        ("DESCRIBE", method::DESCRIBE),
        ("NODE_OF_FILE", method::NODE_OF_FILE),
        ("PROJECT_TASK", method::PROJECT_TASK),
        ("PREVIEW_MODEL_COMMAND", command::PREVIEW_MODEL),
        ("PREVIEW_CTE_COMMAND", command::PREVIEW_CTE),
        ("RUN_SCRATCH_COMMAND", command::RUN_SCRATCH),
        ("EXPLAIN_COMMAND", command::EXPLAIN),
        ("SHOW_CHUNK_PLAN_COMMAND", command::SHOW_CHUNK_PLAN),
        ("EXPLAIN_RULE_COMMAND", command::EXPLAIN_RULE),
        ("REFACTOR_FILE_COMMAND", command::REFACTOR_FILE),
        ("TURN_OFF_RULE_COMMAND", command::TURN_OFF_RULE),
        ("SHOW_RULES_COMMAND", command::SHOW_RULES),
        ("CREATE_PROJECT_FILE_COMMAND", command::CREATE_PROJECT_FILE),
        ("BUILD_MODEL_COMMAND", command::BUILD_MODEL),
        ("SHOW_RUNS_COMMAND", command::SHOW_RUNS),
        ("ADD_SOURCE_COMMAND", command::ADD_SOURCE),
    ];
    let mut text = String::from(
        "// Generated by `cargo run -p s2-lsp --example export_typescript`. Do not edit.\n\n",
    );
    for (name, value) in names {
        text.push_str(&format!("export const {name} = \"{value}\";\n"));
    }
    let _ = write!(
        text,
        "\n/** The error code of a request about a file without lineage; `data` is a \
         `NoLineage`. */\nexport const NO_LINEAGE_ERROR = {};\n",
        method::NO_LINEAGE_ERROR
    );
    text
}
