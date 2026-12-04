//! Why a file has no lineage, in a form the client can act on.

use std::path::Path;

use s2_graph::NodeStatus;

use crate::analysis::Analysis;
use crate::diagnostics::split_engine_message;
use crate::protocol::{NoLineage, NoLineageReason, StatusPhase};

/// `None` when the file is a model, seed or snapshot with lineage, even if partial.
pub fn find_no_lineage(analysis: &Analysis, path: &Path) -> Option<NoLineage> {
    let Some(relative) = analysis.relative_path(path) else {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let file = name.to_string_lossy().to_string();
        return Some(describe_file(file, FileProblem::Outside));
    };
    let file = relative.display().to_string();
    let load_problem = analysis
        .project
        .snapshot
        .load_problems
        .iter()
        .find(|problem| problem.file == relative);
    if let Some(problem) = load_problem {
        let (message, _) = split_engine_message(&problem.message);
        return Some(describe_file(file, FileProblem::LoadFailed(message)));
    }
    if analysis.is_orphan(path) {
        return Some(describe_file(file, FileProblem::Disabled));
    }
    let Some(node) = analysis.node_of_any_file(path) else {
        return Some(describe_file(file, FileProblem::NotInProject));
    };
    let lineage = analysis.find_lineage(&node)?;
    match lineage.status {
        NodeStatus::NotCompiled => {
            let error = lineage
                .problems
                .first()
                .map(|problem| split_engine_message(problem).0);
            Some(describe_file(file, FileProblem::NotCompiled(error)))
        }
        _ => None,
    }
}

/// Before any lineage is served: still reading, or the project could not be read.
pub fn describe_project_not_ready(
    phase: Option<StatusPhase>,
    status_message: &str,
) -> NoLineage {
    match phase {
        None | Some(StatusPhase::Indexing) => NoLineage {
            reason: NoLineageReason::Indexing,
            file: None,
            error: None,
            message: "dbt S2 is still reading the project. Lineage appears as soon as \
                      it is ready."
                .to_string(),
        },
        Some(_) => NoLineage {
            reason: NoLineageReason::ProjectNotRead,
            file: None,
            error: Some(status_message.to_string()),
            message: format!(
                "dbt S2 could not read the project, so there is no lineage yet. \
                 {status_message}"
            ),
        },
    }
}

enum FileProblem {
    Outside,
    NotInProject,
    Disabled,
    LoadFailed(String),
    NotCompiled(Option<String>),
}

fn describe_file(file: String, problem: FileProblem) -> NoLineage {
    let (reason, error, message) = match problem {
        FileProblem::Outside => (
            NoLineageReason::NotInProject,
            None,
            format!("No lineage for {file}: it is outside the project."),
        ),
        FileProblem::NotInProject => (
            NoLineageReason::NotInProject,
            None,
            format!(
                "No lineage for {file}: it is not a model, seed or snapshot of the \
                 project. Open one of those to see where its columns come from."
            ),
        ),
        FileProblem::Disabled => (
            NoLineageReason::Disabled,
            None,
            format!(
                "No lineage for {file}: it is turned off in the project configuration \
                 (`enabled: false`). Turn it on to trace it."
            ),
        ),
        FileProblem::LoadFailed(error) => {
            let message = format!(
                "No lineage for {file}: dbt could not read it. {}\n\nFix the problem \
                 and save the file to try again.",
                end_sentence(&error)
            );
            (NoLineageReason::LoadFailed, Some(error), message)
        }
        FileProblem::NotCompiled(error) => (
            NoLineageReason::NotCompiled,
            error,
            format!(
                "No lineage for {file}: it did not compile. Fix the error shown in \
                 Problems and save the file to try again."
            ),
        ),
    };
    NoLineage {
        reason,
        file: Some(file),
        error,
        message,
    }
}

fn end_sentence(text: &str) -> String {
    let text = text.trim();
    match text.ends_with(['.', '!', '?']) {
        true => text.to_string(),
        false => format!("{text}."),
    }
}
