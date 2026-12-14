//! The project tasks of dbt, the commands that build nothing: the command line each gets,
//! the question before a clean, and whether the docs site has anything to serve.

use std::path::Path;

use s2_dbt::{CleanTargets, DocsPort, ProjectTask, TaskRequest};

use super::DbtRunState;
use crate::analysis::Analysis;
use crate::protocol::{ProjectTaskKind, ProjectTaskLine, ProjectTaskParams};

/// Under the target folder: what `dbt docs serve` reads, and refuses to start without.
/// `dbt docs generate` writes it, and so does a build.
const DOCS_INDEX: &str = "info_schema/v1";

impl DbtRunState {
    /// The command line of a command of dbt that builds nothing, and the question
    /// before a clean.
    pub fn compose_task(
        &self,
        analysis: Option<&Analysis>,
        params: ProjectTaskParams,
    ) -> ProjectTaskLine {
        let task = convert_task(params.task);
        let docs_port = params.docs_port.map(DocsPort).unwrap_or_default();
        let arguments = s2_dbt::compose_task_arguments(&TaskRequest {
            task,
            settings: &self.read_settings(),
            docs_port,
        });
        let project = self.name_project(analysis);
        let docs_index = Path::new(&self.find_target_path(&arguments)).join(DOCS_INDEX);
        ProjectTaskLine {
            command_line: s2_dbt::show_command_line("dbt", &arguments),
            title: task.title().to_string(),
            question: (task == ProjectTask::Clean).then(|| self.ask_clean(&project)),
            url: (task == ProjectTask::DocsServe)
                .then(|| s2_dbt::write_docs_url(docs_port)),
            docs_generated: docs_index.is_dir(),
            arguments,
            project,
        }
    }

    fn ask_clean(&self, project: &str) -> String {
        let project_file =
            crate::paths::read_project_text(&self.root, Path::new("dbt_project.yml"));
        let targets = project_file
            .as_deref()
            .map_or(CleanTargets::Unread, s2_dbt::read_clean_targets);
        s2_dbt::write_clean_question(project, &targets)
    }
}

fn convert_task(kind: ProjectTaskKind) -> ProjectTask {
    match kind {
        ProjectTaskKind::CleanProject => ProjectTask::Clean,
        ProjectTaskKind::GenerateDocs => ProjectTask::DocsGenerate,
        ProjectTaskKind::OpenDocs => ProjectTask::DocsServe,
    }
}
