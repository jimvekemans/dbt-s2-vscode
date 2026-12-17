//! The TypeScript the extension reads: one file per payload type, and `methods.ts` with
//! the names of the methods and commands.

use std::fmt::Write;
use std::path::Path;

use ts_rs::{Config, ExportError};

use super::*;

/// Writes the file of one payload type, and of every type it holds.
type Export = fn(&Config) -> Result<(), ExportError>;

/// The payload types, each with the file it is written to.
const PAYLOAD_TYPES: &[Export] = &[
    InitializationOptions::export_all,
    StatusParams::export_all,
    DocumentPosition::export_all,
    ColumnAt::export_all,
    TraceLevelParams::export_all,
    TraceLevel::export_all,
    NeighbourhoodParams::export_all,
    GraphPayload::export_all,
    ImpactReportParams::export_all,
    ImpactReport::export_all,
    CompiledSqlParams::export_all,
    CompiledSql::export_all,
    MapRangeParams::export_all,
    MappedRanges::export_all,
    CoverageSummary::export_all,
    NoLineage::export_all,
    ConnectionTarget::export_all,
    GoLiveParams::export_all,
    GoLiveResult::export_all,
    SyncCatalogResult::export_all,
    PreviewParams::export_all,
    PreviewResult::export_all,
    CheckParams::export_all,
    ScratchRunParams::export_all,
    ScratchFileRunParams::export_all,
    ScratchRunProgress::export_all,
    ScratchRunEnd::export_all,
    KeepQueryAliveParams::export_all,
    CloseQueryParams::export_all,
    RunTargetParams::export_all,
    PlanParams::export_all,
    PlanResult::export_all,
    CheckResult::export_all,
    CellTextParams::export_all,
    CellText::export_all,
    StatementLog::export_all,
    RulesOptions::export_all,
    ShowRulesResult::export_all,
    ProjectFileStarter::export_all,
    SettingChangesNothing::export_all,
    TurnOffRuleParams::export_all,
    TurnOffRuleResult::export_all,
    TextAnalysedParams::export_all,
    ChunkPlanParams::export_all,
    MissingSources::export_all,
    PlanSourcesParams::export_all,
    PlannedChange::export_all,
    ConvertToModelParams::export_all,
    ConvertToModelResult::export_all,
    ModelDocsParams::export_all,
    ModelDocs::export_all,
    DescribeParams::export_all,
    NodeOfFileParams::export_all,
    ProjectTaskParams::export_all,
    ProjectTaskLine::export_all,
    NewMacroFile::export_all,
    NodeOfFile::export_all,
    ChunkPlanView::export_all,
    ExplainRuleParams::export_all,
    RuleExplanation::export_all,
    RefactorFileParams::export_all,
    RefactorFileResult::export_all,
    StyleEditorOptions::export_all,
    EditorOptions::export_all,
    FormatDocumentParams::export_all,
    FormatDocumentResult::export_all,
    TextEditView::export_all,
    ChangePlacesParams::export_all,
    DbtCommandParams::export_all,
    DbtCommandLine::export_all,
    DbtRunEndedParams::export_all,
    DbtRunEnded::export_all,
    DbtRuns::export_all,
    ModifiedNodesParams::export_all,
    ModifiedNodesResult::export_all,
    ModifiedCommandParams::export_all,
    ModifiedCommandResult::export_all,
];

/// The names `methods.ts` holds, in its order: constant and value.
const NAMES: &[(&str, &str)] = &[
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
    ("KEEP_QUERY_ALIVE", method::KEEP_QUERY_ALIVE),
    ("CLOSE_QUERY", method::CLOSE_QUERY),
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

/// Writes one `.ts` file per payload type, plus `methods.ts` with the method names.
pub fn export_typescript(out_dir: &Path) -> Result<(), ExportError> {
    let config = Config::new().with_out_dir(out_dir);
    for export in PAYLOAD_TYPES {
        export(&config)?;
    }
    std::fs::write(out_dir.join("methods.ts"), render_method_names())?;
    Ok(())
}

fn render_method_names() -> String {
    let mut text = String::from(
        "// Generated by `cargo run -p s2-lsp --example export_typescript`. Do not edit.\n\n",
    );
    for (name, value) in NAMES {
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
