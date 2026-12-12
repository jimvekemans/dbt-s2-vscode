//! Why a request has no result. The text of each error is the message of the failed
//! response or status line, so it is written for the person in the editor.

use std::path::PathBuf;

use lsp_server::{ErrorCode, RequestId, Response};
use s2_live::CannotResolve;
use s2_project::ProjectError;
use s2_warehouse::{NotReadOnly, WarehouseError};

use crate::preview::PREVIEW_OFFLINE;
use crate::scratch_run::NoStatement;

/// A live request (preview, check, explain, profile, scratch run, sync) with no
/// result.
#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error("{}", PREVIEW_OFFLINE)]
    Offline,
    #[error("dbt S2 failed while answering this request; the log says why.")]
    Crashed,
    #[error("This is not a model of this project.")]
    NotAModel,
    #[error("This file is no model of the project any more.")]
    NoLongerAModel,
    #[error("Not sent: {0}")]
    NotReadOnly(NotReadOnly),
    #[error("{}", .0.message())]
    CannotResolve(CannotResolve),
    #[error(transparent)]
    Warehouse(#[from] WarehouseError),
    #[error(
        "Cannot write the statement log {}: {reason}. dbt S2 stays offline.",
        path.display()
    )]
    StatementLog {
        path: PathBuf,
        reason: std::io::Error,
    },
    #[error(
        "The project is not read yet, so the warehouse columns were kept for later."
    )]
    ProjectNotRead,
    #[error("The warehouse columns could not be applied: {0}")]
    NotApplied(ProjectError),
    /// The project could not be resolved under the target a statement was to run on.
    #[error("Not run: {0}")]
    TargetNotResolved(SharedBuildError),
    /// The target a statement was to run on cannot be connected to.
    #[error("Cannot run on target {target}: {reason}")]
    TargetRefused { target: String, reason: String },
    #[error("{}", .0.describe())]
    NoStatement(NoStatement),
    #[error(
        "Not run: target {target} now connects to {address} as {user}, not where you \
         said yes to. Run the statement again to be asked."
    )]
    TargetChanged {
        target: String,
        address: String,
        user: String,
    },
}

impl LiveError {
    pub(crate) fn into_response(self, id: RequestId) -> Response {
        Response::new_err(id, ErrorCode::RequestFailed as i32, self.to_string())
    }
}

/// Why the models of another target cannot be read. The look-up runs in another
/// process, `dbt-s2 relations`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SharedBuildError {
    #[error("the look-up was cancelled")]
    Cancelled,
    #[error("this server cannot read the shared build of target {target}")]
    Unsupported { target: String },
    #[error("cannot find the dbt-s2 program: {reason}")]
    NoProgram { reason: String },
    #[error("cannot start dbt-s2 relations: {reason}")]
    NotStarted { reason: String },
    #[error("cannot read what dbt-s2 relations writes: {reason}")]
    NotRead { reason: String },
    #[error("dbt-s2 relations gave no answer within {seconds} s and was stopped")]
    TimedOut { seconds: u64 },
    #[error("target {target} not found in profile {profile}")]
    NoSuchTarget { target: String, profile: String },
    /// `said` is the last line the child wrote on its standard error.
    #[error("cannot resolve the project under target {target}: {said}")]
    Failed { target: String, said: String },
    #[error(
        "cannot resolve the project under target {target}: dbt-s2 relations did not \
         say where to connect"
    )]
    NoConnection { target: String },
    #[error(
        "cannot resolve the project under target {target}: dbt-s2 relations wrote a \
         list it cannot read"
    )]
    UnreadableList { target: String },
}

/// A dbt command that cannot be composed, or a run whose end cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DbtRunError {
    #[error("{command} needs a model")]
    NeedsModel { command: &'static str },
    #[error("not a file: {uri}")]
    NotAFile { uri: String },
    #[error("dbt S2: open a model of the project first.")]
    NotAModel,
    /// The model name or build arguments, refused in s2-dbt's words.
    #[error("{0}")]
    Arguments(String),
    /// A plan of the modified nodes that reads the state of an earlier run.
    #[error(
        "dbt S2: there is no manifest.json in {path}, the folder to compare with. \
         Run dbt into it first, or choose another folder."
    )]
    NoState { path: String },
    #[error("not an RFC 3339 time: {text}: {reason}")]
    NotATime {
        text: String,
        reason: chrono::ParseError,
    },
}

/// An `initialize` request that names no project folder.
#[derive(Debug, thiserror::Error)]
pub enum InitializationError {
    #[error("set initializationOptions.projectDir or open a folder")]
    NoFolder,
    #[error("the workspace is not a local folder")]
    NotLocal,
    #[error("{0}")]
    Unreadable(serde_json::Error),
}

/// Why the editor shows no completion list at a place.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct NothingToComplete {
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offline_request_says_what_a_preview_offline_says() {
        assert_eq!(LiveError::Offline.to_string(), PREVIEW_OFFLINE);
    }

    #[test]
    fn an_unread_project_is_one_sentence_with_single_spaces() {
        let message = LiveError::ProjectNotRead.to_string();
        assert!(!message.contains("  "), "{message}");
        assert_eq!(
            message,
            "The project is not read yet, so the warehouse columns were kept for later."
        );
    }

    #[test]
    fn a_failed_live_request_answers_request_failed_with_its_message() {
        let response = LiveError::NotAModel.into_response(RequestId::from(7));
        let error = response.response_result.expect_err("a failed response");
        assert_eq!(error.code, ErrorCode::RequestFailed as i32);
        assert_eq!(error.message, "This is not a model of this project.");
    }
}
