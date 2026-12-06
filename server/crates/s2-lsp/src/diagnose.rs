//! What the editor underlines, without an editor: the diagnostics of a saved file,
//! and of any text as if it were on screen in place of that file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lsp_types::Diagnostic;
use s2_engine::EngineProject;
use s2_graph::IndexedProject;
use s2_lint::Rule;

use crate::analysis::{Analysis, EngineFacts, Staleness};
use crate::buffer::{
    BufferContext, BufferOutcome, analyse_buffer_safely, compose_buffer_diagnostics,
};
use crate::diagnostics::gather_diagnostics;
use crate::lint::{merge_diagnostics, run_lint};
use crate::scratch::{
    FileRole, check_macro_text, check_scratch_text, check_turned_off_text,
    find_file_role,
};

pub use crate::buffer::{Blocked, StepTimes};

/// A project read as the language server reads it, with the diagnostics it
/// publishes for the saved files.
pub struct Diagnoser {
    engine: EngineProject,
    project: IndexedProject,
    served: Analysis,
    saved: BTreeMap<String, Vec<Diagnostic>>,
    /// The lint's part of `saved`.
    served_lint: BTreeMap<String, Vec<Diagnostic>>,
    skipped_rules: BTreeSet<Rule>,
}

/// How the text was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedOutcome {
    Analysed,
    /// The engine could not render it: the diagnostics of the saved file, moved
    /// with the text, and the engine's error.
    NotAnalysed(Blocked),
    /// No model of the project is defined by this file.
    NotInProject,
}

pub struct Typed {
    pub diagnostics: Vec<Diagnostic>,
    pub outcome: TypedOutcome,
    pub times: StepTimes,
    /// Of the SQL of the text, parsed once more on its own: part of `times.trace`.
    pub parse: Duration,
}

impl Diagnoser {
    /// `root` is the project folder as the engine reports paths under it.
    pub fn new(
        engine: EngineProject,
        project: IndexedProject,
        root: PathBuf,
    ) -> Diagnoser {
        let macro_names = engine.gather_macro_names();
        let facts = EngineFacts {
            macro_names,
            folders: engine.gather_project_folders(),
        };
        let served =
            Analysis::build(project.clone(), root, Staleness::default(), facts);
        let skipped_rules = BTreeSet::new();
        let base = gather_diagnostics(&served);
        let lint = run_lint(served.project_index(), &skipped_rules);
        let served_lint = lint.diagnostics.clone();
        let saved = merge_diagnostics(base, lint.diagnostics);
        Diagnoser {
            engine,
            project,
            served,
            saved,
            served_lint,
            skipped_rules,
        }
    }

    /// Project-relative template paths of the models, sorted.
    pub fn model_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self
            .served
            .model_files()
            .filter(|(_, node)| {
                self.served
                    .find_project_node(node)
                    .is_some_and(|found| found.kind == s2_project::NodeKind::Model)
            })
            .map(|(path, _)| path.clone())
            .collect();
        files.sort();
        files
    }

    /// The text of the saved file as the project index read it.
    pub fn saved_text(&self, relative: &Path) -> Option<&str> {
        self.served.indexed_template(relative)
    }

    pub fn saved_diagnostics(&self, relative: &Path) -> Vec<Diagnostic> {
        let uri = self.served.file_uri(relative);
        self.saved.get(&uri).cloned().unwrap_or_default()
    }

    /// The diagnostics of `text` as the text on screen of the file at `relative`.
    pub fn diagnose_text(&mut self, relative: &Path, text: &str) -> Typed {
        let path = self.served.root.join(relative);
        let uri = self.served.file_uri(relative);
        let served_lint = self.served_lint.get(&uri).cloned().unwrap_or_default();
        let mut context = BufferContext {
            engine: &self.engine,
            project: &mut self.project,
            served: &self.served,
            skipped_rules: &self.skipped_rules,
            served_lint: &served_lint,
        };
        let analysis = analyse_buffer_safely(&mut context, &path, text);
        let mut typed = Typed {
            diagnostics: Vec::new(),
            outcome: TypedOutcome::Analysed,
            times: analysis.times,
            parse: Duration::ZERO,
        };
        match analysis.outcome {
            BufferOutcome::Analysed {
                buffer,
                diagnostics,
            } => {
                let started = Instant::now();
                for render in &buffer.node.renders {
                    let _ = s2_sql::parse_statements(&render.sql);
                }
                typed.parse = started.elapsed().min(typed.times.trace);
                typed.diagnostics = diagnostics;
            }
            BufferOutcome::Blocked(reason) => {
                let saved_text = self.saved_text(relative).unwrap_or_default();
                typed.diagnostics = compose_buffer_diagnostics(
                    saved_text,
                    &self.saved_diagnostics(relative),
                    Some((text, &reason)),
                    text,
                    relative,
                );
                typed.outcome = TypedOutcome::NotAnalysed(reason);
            }
            BufferOutcome::NotInProject | BufferOutcome::WaitingForProject => {
                let root = self.served.root.clone();
                typed.diagnostics =
                    match find_file_role(&path, text, &root, Some(&self.served)) {
                        FileRole::Definitions => check_macro_text(text),
                        FileRole::TurnedOff => {
                            check_turned_off_text(text, &path, &self.served)
                        }
                        _ => {
                            let uri = self.served.file_uri(relative);
                            check_scratch_text(text, &uri, Some(&self.served))
                        }
                    };
                typed.outcome = TypedOutcome::NotInProject;
            }
            BufferOutcome::TextOnly { diagnostics, .. } => {
                typed.diagnostics = diagnostics
            }
        }
        typed
    }
}
