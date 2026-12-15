//! The project tasks of dbt, the commands that build nothing: the command line each gets,
//! the question before a clean, whether the docs site has anything to serve, and what the
//! cleanup of the warehouse asks, refuses or offers to write.

use std::path::{Path, PathBuf};

use s2_dbt::{
    CleanTargets, Cleanup, CleanupRefusal, DocsPort, ProjectTask, TaskRequest,
};

use super::DbtRunState;
use crate::analysis::Analysis;
use crate::protocol::{
    NewMacroFile, ProjectTaskKind, ProjectTaskLine, ProjectTaskParams,
};

/// Under the target folder: what `dbt docs serve` reads, and refuses to start without.
/// `dbt docs generate` writes it, and so does a build.
const DOCS_INDEX: &str = "info_schema/v1";

/// Where a new cleanup macro goes, under the first folder of `macro-paths`.
const CLEANUP_MACRO_FOLDER: &str = "utils";
const DEFAULT_MACRO_FOLDER: &str = "macros";

/// What the read project says of the cleanup macro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MacroLookup {
    /// As its header writes them; `None` when the project has no such macro.
    pub parameters: Option<Vec<String>>,
    /// The first folder of `macro-paths`, project-relative.
    pub folder: PathBuf,
}

/// What a cleanup is decided from.
pub(super) struct CleanupAsk {
    /// `None` while the project is not read.
    pub lookup: Option<MacroLookup>,
    pub profile_target: Option<String>,
    pub cleanup: Result<Cleanup, CleanupRefusal>,
}

impl DbtRunState {
    /// The command line of a command of dbt that builds nothing, and what is asked,
    /// refused or offered before it runs. `profile_target` is the default target live
    /// mode found, for the question of the cleanup.
    pub fn compose_task(
        &self,
        analysis: Option<&Analysis>,
        profile_target: Option<String>,
        params: ProjectTaskParams,
    ) -> ProjectTaskLine {
        let task = convert_task(params.task);
        let docs_port = params.docs_port.map(DocsPort).unwrap_or_default();
        let cleanup =
            s2_dbt::read_cleanup(params.cleanup_macro.as_deref(), params.grace_days);
        let arguments = s2_dbt::compose_task_arguments(&TaskRequest {
            task,
            settings: &self.read_settings(),
            docs_port,
            cleanup: cleanup.as_ref().unwrap_or(&Cleanup::default()),
        });
        let project = self.name_project(analysis);
        let docs_index = Path::new(&self.find_target_path(&arguments)).join(DOCS_INDEX);
        let mut line = ProjectTaskLine {
            command_line: s2_dbt::show_command_line("dbt", &arguments),
            title: task.title().to_string(),
            question: (task == ProjectTask::Clean).then(|| self.ask_clean(&project)),
            detail: None,
            refusal: None,
            new_macro: None,
            url: (task == ProjectTask::DocsServe)
                .then(|| s2_dbt::write_docs_url(docs_port)),
            docs_generated: docs_index.is_dir(),
            arguments,
            project,
        };
        if task == ProjectTask::CleanUpWarehouse {
            let lookup = match &cleanup {
                Ok(cleanup) => analysis.map(|found| look_up_macro(found, cleanup)),
                Err(_) => None,
            };
            let ask = CleanupAsk {
                lookup,
                profile_target,
                cleanup,
            };
            self.prepare_cleanup(&mut line, ask);
        }
        line
    }

    fn ask_clean(&self, project: &str) -> String {
        let project_file =
            crate::paths::read_project_text(&self.root, Path::new("dbt_project.yml"));
        let targets = project_file
            .as_deref()
            .map_or(CleanTargets::Unread, s2_dbt::read_clean_targets);
        s2_dbt::write_clean_question(project, &targets)
    }

    /// The question when the macro takes the grace period; the offer of a new macro
    /// file when the project has none; else why it does not run.
    pub(super) fn prepare_cleanup(&self, line: &mut ProjectTaskLine, ask: CleanupAsk) {
        let asked = ask.cleanup.clone().unwrap_or_default();
        let checked = ask.cleanup.and_then(|cleanup| {
            let lookup = ask.lookup.as_ref().ok_or(CleanupRefusal::NotRead)?;
            s2_dbt::check_cleanup_macro(lookup.parameters.as_deref())?;
            Ok(cleanup)
        });
        match checked {
            Ok(cleanup) => {
                let target = self.find_run_target(&line.arguments, ask.profile_target);
                let (question, detail) = s2_dbt::write_cleanup_question(
                    &line.project,
                    target.as_deref(),
                    &cleanup,
                );
                line.question = Some(question);
                line.detail = Some(detail);
            }
            Err(CleanupRefusal::NoSuchMacro) => {
                line.new_macro = ask.lookup.map(|lookup| {
                    self.offer_cleanup_macro(&line.project, &lookup, &asked)
                });
            }
            Err(refusal) => {
                let name = &asked.macro_name;
                let said = s2_dbt::write_cleanup_refusal(&line.project, name, &refusal);
                line.refusal = Some(said);
            }
        }
    }

    /// `<macros>/utils/<macro>.sql`, with the macro dbt S2 ships under the name asked.
    fn offer_cleanup_macro(
        &self,
        project: &str,
        lookup: &MacroLookup,
        cleanup: &Cleanup,
    ) -> NewMacroFile {
        let name = &cleanup.macro_name;
        let relative = lookup
            .folder
            .join(CLEANUP_MACRO_FOLDER)
            .join(format!("{name}.sql"));
        let shown = relative.to_string_lossy().replace('\\', "/");
        let (question, detail) = s2_dbt::write_cleanup_offer(project, cleanup, &shown);
        NewMacroFile {
            path: self.root.join(&relative).display().to_string(),
            text: s2_dbt::write_cleanup_macro(name),
            shown,
            question,
            detail,
        }
    }
}

/// The parameters of the macro by its name, any case, among every macro the project can
/// call; and where a new one would go.
fn look_up_macro(analysis: &Analysis, cleanup: &Cleanup) -> MacroLookup {
    let parameters = analysis
        .completion()
        .macros
        .iter()
        .find(|found| found.name.eq_ignore_ascii_case(&cleanup.macro_name))
        .map(|found| found.parameters.clone());
    let folder = analysis
        .macro_folder()
        .map_or_else(|| PathBuf::from(DEFAULT_MACRO_FOLDER), Path::to_path_buf);
    MacroLookup { parameters, folder }
}

fn convert_task(kind: ProjectTaskKind) -> ProjectTask {
    match kind {
        ProjectTaskKind::CleanProject => ProjectTask::Clean,
        ProjectTaskKind::GenerateDocs => ProjectTask::DocsGenerate,
        ProjectTaskKind::OpenDocs => ProjectTask::DocsServe,
        ProjectTaskKind::CleanUpWarehouse => ProjectTask::CleanUpWarehouse,
    }
}
