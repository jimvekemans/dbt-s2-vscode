//! The wire types of the project tasks: the commands of dbt that build nothing, and the
//! cleanup of the warehouse by a macro of the project.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The commands of dbt that build nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "ProjectTaskKind.ts")]
pub enum ProjectTaskKind {
    CleanProject,
    GenerateDocs,
    OpenDocs,
    CleanUpWarehouse,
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
    /// `dbtS2.cleanup.macro`; `cleanup_user_models` when left out.
    #[serde(default)]
    #[ts(optional)]
    pub cleanup_macro: Option<String>,
    /// `dbtS2.cleanup.graceDays`; 7 when left out.
    #[serde(default)]
    #[ts(optional)]
    pub grace_days: Option<u32>,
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
    /// Asked before the run, for `cleanProject` and `cleanUpWarehouse`.
    pub question: Option<String>,
    /// Under the question, for `cleanUpWarehouse`.
    pub detail: Option<String>,
    /// Said instead of running, for `cleanUpWarehouse`.
    pub refusal: Option<String>,
    /// Offered instead of running, for `cleanUpWarehouse` when the project has no
    /// such macro.
    pub new_macro: Option<NewMacroFile>,
    /// Where the docs site answers, for `openDocs`.
    pub url: Option<String>,
    /// Whether the target folder holds what `dbt docs serve` reads: a build, a run or
    /// `generateDocs` wrote it.
    pub docs_generated: bool,
}

/// The macro file *Clean Up Warehouse* offers to write when the project has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "NewMacroFile.ts")]
pub struct NewMacroFile {
    /// Absolute.
    pub path: String,
    /// From the project folder, as the question names it.
    pub shown: String,
    pub text: String,
    pub question: String,
    pub detail: String,
}
