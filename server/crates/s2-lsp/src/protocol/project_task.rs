//! The wire types of the project tasks: the commands of dbt that build nothing.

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
