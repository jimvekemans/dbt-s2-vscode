//! What the editor underlines, without an editor: the diagnostics of a saved file,
//! and of any text as if it were on screen in place of that file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lsp_types::Diagnostic;
use s2_cards::render_card;
use s2_engine::EngineProject;
use s2_graph::IndexedProject;
use s2_lint::Rule;

use lsp_types::Position;

use crate::analysis::{Analysis, EngineFacts, Staleness};
use crate::buffer::{
    BufferContext, BufferOutcome, analyse_buffer_safely, compose_buffer_diagnostics,
};
use crate::completion::{CompletionRequest, Trigger, describe_item, gather_completion};
use crate::diagnostics::gather_diagnostics;
use crate::documents::TextChange;
use crate::errors::NothingToComplete;
use crate::hover::{HoverInput, Problems, find_card};
use crate::lint::{merge_diagnostics, run_lint};
use crate::reading::{ModelView, OnScreen};
use crate::routines::RoutineIndex;
use crate::scratch::{
    FileRole, check_macro_text, check_scratch_text, check_turned_off_text,
    find_file_role,
};
use crate::style::StyleState;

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

/// What a hover needs of the machine it runs on.
#[derive(Debug, Clone, Default)]
pub struct HoverEnvironment {
    /// `--vars`, as the client gave it.
    pub vars: Option<String>,
    /// Environment variables that were made up so that models could render.
    pub placeholders: BTreeSet<String>,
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
    /// Where a name the engine refused stands in a model's template, as the problem
    /// of a run of dbt places it.
    pub fn locate_refused_name(
        &self,
        relative: &Path,
        name: &str,
    ) -> Option<s2_dbt::Place> {
        crate::dbt_runs::locate_name_in(&self.served, relative, name)
    }

    pub fn project(&self) -> &IndexedProject {
        &self.project
    }

    /// Lineage's output columns of the model, when it knows all of them: what a check
    /// compares SingleStore's columns with.
    pub fn traced_columns(&self, node: &s2_project::NodeId) -> Vec<String> {
        crate::check::gather_traced_columns(&self.served, node)
    }

    /// Where a check's problem stands in the model's template: a rejection as the
    /// editor places it, a difference of columns on the first line; and the problem's
    /// text when the editor says more than the engine.
    pub fn locate_check_problem(
        &self,
        node: &s2_project::NodeId,
        resolved: &s2_live::ResolvedStatement,
        outcome: &s2_live::CheckOutcome,
    ) -> Option<(PathBuf, lsp_types::Range, Option<String>)> {
        let file = self.served.file_index(node)?;
        let (range, upstream) = match outcome {
            s2_live::CheckOutcome::Rejected { code, message } => {
                crate::check::locate_rejection(
                    &self.served,
                    file,
                    resolved,
                    *code,
                    message,
                )
            }
            _ => (crate::check::first_line(file), None),
        };
        let problem = upstream.zip(outcome.describe()).map(|(model, described)| {
            crate::check::describe_upstream_problem(&described, &model)
        });
        Some((file.path.clone(), range, problem))
    }

    /// `root` is the project folder as the engine reports paths under it.
    pub fn new(
        engine: EngineProject,
        project: IndexedProject,
        root: PathBuf,
    ) -> Diagnoser {
        let macro_names = engine.gather_macro_names();
        let facts = EngineFacts {
            macro_names,
            macros: engine.gather_macro_facts(),
            folders: engine.gather_project_folders(),
            previous: None,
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

    /// The checks in `skipped_rules` are left out of every answer from here on, as the
    /// editor leaves out the checks a project turns off.
    pub fn skipping(mut self, skipped_rules: BTreeSet<Rule>) -> Diagnoser {
        let lint = run_lint(self.served.project_index(), &skipped_rules);
        self.served_lint = lint.diagnostics.clone();
        self.saved =
            merge_diagnostics(gather_diagnostics(&self.served), lint.diagnostics);
        self.skipped_rules = skipped_rules;
        self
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

    /// The card the editor shows at `at` of `text` as the text on screen of the file at
    /// `relative`, as markdown with its link targets. `at` is a line and a character
    /// in UTF-16 units, from 0.
    pub fn hover_text(
        &mut self,
        relative: &Path,
        text: &str,
        at: (u32, u32),
        environment: &HoverEnvironment,
    ) -> Option<String> {
        let path = self.served.root.join(relative);
        let served_lint = self
            .served_lint
            .get(&self.served.file_uri(relative))
            .cloned()
            .unwrap_or_default();
        // `dbt-s2 diagnose` reports problems; the house style is not one.
        let style = StyleState {
            enabled: false,
            ..StyleState::default()
        };
        let mut context = BufferContext {
            engine: &self.engine,
            project: &mut self.project,
            served: &self.served,
            skipped_rules: &self.skipped_rules,
            served_lint: &served_lint,
            style: &style,
        };
        let analysed = analyse_buffer_safely(&mut context, &path, text);
        let overlay = match analysed.outcome {
            BufferOutcome::Analysed { buffer, .. } => {
                Some((self.served.with_buffer(buffer.clone()), buffer))
            }
            _ => None,
        };
        let saved_text = self.served.indexed_template(relative);
        let same = TextChange::between(text, text);
        let saved_change = TextChange::between(saved_text.unwrap_or_default(), text);
        let model = match &overlay {
            Some((analysis, buffer)) => Some(ModelView {
                analysis,
                file: &buffer.file,
                change: &same,
            }),
            None => self.served.file_index_of_path(&path).map(|file| ModelView {
                analysis: &self.served,
                file,
                change: &saved_change,
            }),
        };
        let on_screen = OnScreen {
            text,
            model,
            project: Some(&self.served),
            macros_before_project: None,
        };
        let input = HoverInput {
            on_screen: &on_screen,
            position: Position::new(at.0, at.1),
            file: &path,
            root: &self.served.root,
            vars: environment.vars.as_deref(),
            placeholders: &environment.placeholders,
            problems: Problems {
                found: &[],
                shown: &[],
            },
            routines: &RoutineIndex::default(),
        };
        let card = find_card(&input)?;
        Some(render_card(&card.card))
    }

    /// The list the editor shows at `at` of `text`, as the text on screen of the file
    /// at `relative`, right after the key: the saved file's analysis stands for the
    /// last one. One line per item, `label | grey text | what is inserted`; the
    /// reason when the list is empty. `at` is a line and a character in UTF-16 units,
    /// from 0.
    pub fn complete_text(
        &self,
        relative: &Path,
        text: &str,
        at: (u32, u32),
    ) -> Result<Vec<String>, NothingToComplete> {
        let path = self.served.root.join(relative);
        let saved_text = self.served.indexed_template(relative);
        let change = TextChange::between(saved_text.unwrap_or_default(), text);
        let model = self.served.file_index_of_path(&path).map(|file| ModelView {
            analysis: &self.served,
            file,
            change: &change,
        });
        let on_screen = OnScreen {
            text,
            model,
            project: Some(&self.served),
            macros_before_project: None,
        };
        let completion = gather_completion(&CompletionRequest {
            on_screen: &on_screen,
            position: Position::new(at.0, at.1),
            file: &path,
            root: &self.served.root,
            trigger: Trigger::Invoked,
            models_as_ref: true,
            unread: &[],
        });
        match completion.items.is_empty() {
            true => Err(NothingToComplete {
                reason: completion
                    .empty_because
                    .filter(|reason| !reason.is_empty())
                    .unwrap_or_else(|| "Nothing can be written here.".to_string()),
            }),
            false => Ok(completion
                .items
                .iter()
                .map(|(item, _)| describe_item(item))
                .collect()),
        }
    }

    /// The diagnostics of `text` as the text on screen of the file at `relative`.
    pub fn diagnose_text(&mut self, relative: &Path, text: &str) -> Typed {
        let path = self.served.root.join(relative);
        let uri = self.served.file_uri(relative);
        let served_lint = self.served_lint.get(&uri).cloned().unwrap_or_default();
        // `dbt-s2 diagnose` reports problems; the house style is not one.
        let style = StyleState {
            enabled: false,
            ..StyleState::default()
        };
        let mut context = BufferContext {
            engine: &self.engine,
            project: &mut self.project,
            served: &self.served,
            skipped_rules: &self.skipped_rules,
            served_lint: &served_lint,
            style: &style,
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
                        FileRole::Yaml => Vec::new(),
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
