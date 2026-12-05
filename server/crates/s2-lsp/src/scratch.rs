//! Open files that are no model of the project: a macro file gets the check of its
//! Jinja text; anything else is scratch SQL, where only `ref` and `source` are
//! filled in.

use std::path::Path;

use lsp_types::Diagnostic;
use s2_diagnose::{
    KnownModel, KnownSource, Problem, TextKind, World, convert_jinja_problems,
    convert_syntax_problem, gather_problems,
};
use s2_draft::{
    ProjectNames, ScratchModel, ScratchSource, SqlReadiness, TextSpan, check_jinja,
    prepare_scratch_text, scan_jinja,
};
use s2_sql::{SqlText, StatementOutcome, parse_statements_tolerantly};

use crate::analysis::Analysis;
use crate::diagnostics::{prepare_jinja_problem_diagnostic, prepare_text_diagnostic};

/// Where an open file belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRole {
    Model,
    Macro,
    /// Under the project's model, test or macro folders, yet not known to it.
    UnknownProjectFile,
    Scratch,
}

const PROJECT_FOLDERS: [&str; 4] = ["models", "tests", "macros", "snapshots"];

pub fn find_file_role(path: &Path, root: &Path, served: Option<&Analysis>) -> FileRole {
    if served.is_some_and(|analysis| analysis.node_of_file(path).is_some()) {
        return FileRole::Model;
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return FileRole::Scratch;
    };
    let first = relative
        .components()
        .next()
        .map(|part| part.as_os_str().to_string_lossy().to_string());
    match first.as_deref() {
        Some("macros") => FileRole::Macro,
        Some(folder) if PROJECT_FOLDERS.contains(&folder) => {
            FileRole::UnknownProjectFile
        }
        _ => FileRole::Scratch,
    }
}

/// The Jinja text check of a macro file: every tag that is not complete.
pub fn check_macro_text(text: &str) -> Vec<Diagnostic> {
    let template = SqlText::new(text);
    check_jinja(&scan_jinja(text))
        .iter()
        .map(|problem| prepare_jinja_problem_diagnostic(&template, problem))
        .collect()
}

/// The problems of scratch SQL. Without a project only its syntax and Jinja are
/// checked; with one, its names too.
pub fn check_scratch_text(
    text: &str,
    uri: &str,
    served: Option<&Analysis>,
) -> Vec<Diagnostic> {
    let names = served.map(prepare_project_names).unwrap_or_default();
    let scratch = prepare_scratch_text(text, &names);
    let template = SqlText::new(text);
    let mut diagnostics: Vec<Diagnostic> = convert_jinja_problems(&scratch.problems)
        .into_iter()
        .map(|problem| prepare_text_diagnostic(&template, uri, &problem))
        .collect();
    if scratch.readiness != SqlReadiness::Ready {
        return diagnostics;
    }
    let statements = parse_statements_tolerantly(&scratch.sql);
    let produced = scratch.map.produced_spans();
    let problems = match served {
        Some(analysis) => {
            let project = &analysis.project;
            let world = World {
                schemas: &project.catalog,
                default_database: project.snapshot.default_database.clone(),
                kind: TextKind::Scratch,
                models: analysis.known_models(),
                sources: analysis.known_sources(),
                produced_by_jinja: &produced,
            };
            gather_problems(&SqlText::new(&scratch.sql), &statements, &world)
        }
        None => gather_syntax_problems(&statements),
    };
    for mut problem in problems {
        let inside_tag = |at: TextSpan| {
            produced
                .iter()
                .any(|span| span.start < at.end && at.start < span.end)
        };
        problem.fixes.retain(|fix| !inside_tag(fix.replace));
        problem.at = scratch.map.locate_in_original(problem.at);
        for related in &mut problem.related {
            related.at = scratch.map.locate_in_original(related.at);
        }
        for fix in &mut problem.fixes {
            fix.replace = scratch.map.locate_in_original(fix.replace);
        }
        diagnostics.push(prepare_text_diagnostic(&template, uri, &problem));
    }
    diagnostics
}

fn gather_syntax_problems(statements: &[StatementOutcome]) -> Vec<Problem> {
    statements
        .iter()
        .filter_map(|outcome| match outcome {
            StatementOutcome::Broken { problem, .. } => {
                Some(convert_syntax_problem(problem))
            }
            StatementOutcome::Parsed { .. } => None,
        })
        .collect()
}

/// What `ref` and `source` name in this project, as SQL.
fn prepare_project_names(analysis: &Analysis) -> ProjectNames {
    let quoted =
        |key: &s2_catalog::RelationKey| format!("`{}`.`{}`", key.database, key.table);
    ProjectNames {
        models: analysis
            .known_models()
            .iter()
            .map(|model: &KnownModel| ScratchModel {
                name: model.name.clone(),
                relation: quoted(&model.relation),
            })
            .collect(),
        sources: analysis
            .known_sources()
            .iter()
            .map(|source: &KnownSource| ScratchSource {
                source: source.source.clone(),
                table: source.table.clone(),
                relation: quoted(&source.relation),
            })
            .collect(),
    }
}
