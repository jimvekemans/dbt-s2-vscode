//! The requests of the editor's panels that the main thread answers: the command line of a
//! dbt command or of a project task, and which node a file defines.

use lsp_server::{ErrorCode, Request};

use super::{Answer, Refusal, State, parse, reply};
use crate::analysis::Analysis;
use crate::live::find_target;
use crate::paths::path_from_uri;
use crate::protocol::{
    DbtCommandParams, NodeOfFile, NodeOfFileParams, ProjectTaskParams, method,
};

/// What dbt is run with: a build, or a task that builds nothing.
pub(super) fn answer_command_line(state: &State, request: &Request) -> Answer {
    match request.method.as_str() {
        method::DBT_COMMAND => {
            let params: DbtCommandParams = parse(request)?;
            let profile_target = state.connection.as_ref().and_then(find_target);
            state
                .dbt
                .compose(state.analysis.as_ref(), profile_target, params)
                .map_err(|error| {
                    Refusal::Plain(ErrorCode::InvalidParams, error.to_string())
                })
                .and_then(reply)
        }
        method::PROJECT_TASK => {
            let params: ProjectTaskParams = parse(request)?;
            let profile_target = state.connection.as_ref().and_then(find_target);
            reply(state.dbt.compose_task(
                state.analysis.as_ref(),
                profile_target,
                params,
            ))
        }
        other => refuse_unknown_method(other),
    }
}

/// What a panel asks of the project once it is read. Any other method is no request of
/// this server.
pub(super) fn answer_lookup(analysis: &Analysis, request: &Request) -> Answer {
    match request.method.as_str() {
        method::NODE_OF_FILE => {
            let params: NodeOfFileParams = parse(request)?;
            let found = path_from_uri(&params.uri)
                .and_then(|path| analysis.node_of_any_file(&path))
                .and_then(|node| analysis.find_project_node(&node))
                .map(|node| NodeOfFile {
                    name: node.name.clone(),
                    kind: crate::describe::kind_label(node.kind).to_string(),
                    node: node.id.0.clone(),
                });
            reply(found)
        }
        other => refuse_unknown_method(other),
    }
}

fn refuse_unknown_method(method: &str) -> Answer {
    Err(Refusal::Plain(
        ErrorCode::MethodNotFound,
        format!("unknown method {method}"),
    ))
}
