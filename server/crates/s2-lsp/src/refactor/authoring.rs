//! The asks of the authoring panels, answered by the worker with `s2-refactor`: the
//! tables no YAML declares, the edit that declares them, a file written with `ref()` and
//! `source()`, and the documentation of a model.

use lsp_server::{ErrorCode, Request, RequestId, Response};
use s2_refactor::World;

use super::{EditorFiles, RefactorJob, RefactorKind, RefactorOutcome};
use crate::docs::{self, DocsRequest};
use crate::protocol::{
    ConvertToModelParams, DescribeParams, ModelDocsParams, PlanSourcesParams, method,
};
use crate::server::respond_with;
use crate::sources::{self, ConvertRequest, ConvertTarget};

/// What an authoring panel asks.
pub(crate) enum AuthoringAsk {
    /// The tables the project reads that no YAML declares.
    MissingSources,
    /// The edit of the sources files that declares these tables.
    PlanSources(PlanSourcesParams),
    /// The tables of a file written as `ref()` and `source()`.
    Convert(ConvertTarget),
    /// What the Documentation tab shows of a model.
    ModelDocs(ModelDocsParams),
    /// The edit that writes the descriptions a person typed in the tab.
    Describe(DescribeParams),
}

const AUTHORING_METHODS: [&str; 5] = [
    method::MISSING_SOURCES,
    method::PLAN_SOURCES,
    method::CONVERT_TO_MODEL,
    method::MODEL_DOCS,
    method::DESCRIBE,
];

pub(crate) fn is_authoring_request(method: &str) -> bool {
    AUTHORING_METHODS.contains(&method)
}

impl AuthoringAsk {
    /// The ask of a request, `None` when the request is of another kind. `find_target`
    /// says what a file to convert is: the model of a project, or scratch SQL.
    pub(crate) fn read(
        request: &Request,
        find_target: impl FnOnce(String) -> ConvertTarget,
    ) -> Option<Result<AuthoringAsk, serde_json::Error>> {
        let params = request.params.clone();
        let ask = match request.method.as_str() {
            method::MISSING_SOURCES => Ok(AuthoringAsk::MissingSources),
            method::PLAN_SOURCES => {
                serde_json::from_value(params).map(AuthoringAsk::PlanSources)
            }
            method::CONVERT_TO_MODEL => {
                serde_json::from_value(params).map(|asked: ConvertToModelParams| {
                    AuthoringAsk::Convert(find_target(asked.uri))
                })
            }
            method::MODEL_DOCS => {
                serde_json::from_value(params).map(AuthoringAsk::ModelDocs)
            }
            method::DESCRIBE => {
                serde_json::from_value(params).map(AuthoringAsk::Describe)
            }
            _ => return None,
        };
        Some(ask)
    }

    /// As the log names it.
    pub(crate) fn describe(&self) -> &'static str {
        match self {
            AuthoringAsk::MissingSources => "missingSources",
            AuthoringAsk::PlanSources(_) => "planSources",
            AuthoringAsk::Convert(_) => "convertToModel",
            AuthoringAsk::ModelDocs(_) => "modelDocs",
            AuthoringAsk::Describe(_) => "describe",
        }
    }

    pub(crate) fn kind(&self) -> RefactorKind {
        match self {
            AuthoringAsk::MissingSources | AuthoringAsk::PlanSources(_) => {
                RefactorKind::Sources
            }
            AuthoringAsk::Convert(_) => RefactorKind::Convert,
            AuthoringAsk::ModelDocs(_) | AuthoringAsk::Describe(_) => {
                RefactorKind::Docs
            }
        }
    }

    /// Whether the answer reads the files of the project as saved, which a save the
    /// worker has not read yet would make wrong.
    pub(super) fn reads_project(&self) -> bool {
        matches!(
            self,
            AuthoringAsk::MissingSources
                | AuthoringAsk::Convert(ConvertTarget::File { .. })
        )
    }

    /// The file the ask is about, when it has one in the project.
    pub(super) fn find_file(&self) -> Option<&str> {
        match self {
            AuthoringAsk::Convert(ConvertTarget::File { uri }) => Some(uri.as_str()),
            _ => None,
        }
    }

    /// The answer when there is none to give: the sentence says why.
    pub(crate) fn refuse(&self, id: RequestId, sentence: String) -> Response {
        match self {
            AuthoringAsk::MissingSources | AuthoringAsk::ModelDocs(_) => {
                Response::new_err(id, ErrorCode::RequestFailed as i32, sentence)
            }
            AuthoringAsk::PlanSources(_) | AuthoringAsk::Describe(_) => {
                respond_with(id, sources::refuse_plan(sentence))
            }
            AuthoringAsk::Convert(_) => {
                respond_with(id, sources::refuse_convert(sentence))
            }
        }
    }
}

pub(super) fn answer_authoring(
    job: &RefactorJob,
    ask: &AuthoringAsk,
    world: &World,
    files: &EditorFiles,
) -> RefactorOutcome {
    let id = job.id.clone();
    match ask {
        AuthoringAsk::MissingSources => {
            RefactorOutcome::answer(id, sources::answer_missing_sources(world, files))
        }
        AuthoringAsk::PlanSources(params) => RefactorOutcome::answer(
            id,
            sources::answer_plan_sources(world, files, params),
        ),
        AuthoringAsk::Convert(target) => {
            let request = ConvertRequest {
                world,
                files,
                index: job.analysis.project_index(),
                target,
            };
            RefactorOutcome::answer(id, sources::answer_convert(&request))
        }
        AuthoringAsk::ModelDocs(params) => RefactorOutcome::answer(
            id,
            docs::answer_model_docs(&DocsRequest::new(world, files, job), params),
        ),
        AuthoringAsk::Describe(params) => RefactorOutcome::answer(
            id,
            docs::answer_describe(&DocsRequest::new(world, files, job), params),
        ),
    }
}
