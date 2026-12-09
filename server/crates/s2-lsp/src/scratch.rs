//! Open files that are no model of the project: a macro file gets the check of its
//! Jinja text; anything else is scratch SQL, where only `ref` and `source` are
//! filled in.

use std::path::{Path, PathBuf};

use lsp_types::Diagnostic;
use s2_diagnose::{
    KnownModel, KnownSource, Problem, Severity, TextKind, World,
    convert_jinja_problems, convert_syntax_problem, gather_problems,
};
use s2_draft::{
    BlockRole, ProjectNames, ScratchModel, ScratchSource, SqlReadiness, TextSpan,
    check_jinja, prepare_scratch_text, scan_jinja,
};
use s2_sql::{
    SecretClause, SqlText, StatementOutcome, find_pipeline_secrets,
    find_unclosed_delimiter, parse_statements_tolerantly,
};

use s2_live::SharedBuild;
use s2_project::NodeKind;

use crate::analysis::Analysis;
use crate::diagnostics::{
    prepare_jinja_problem_diagnostic, prepare_text_diagnostic,
    prepare_turned_off_diagnostic,
};
use crate::no_lineage::find_no_lineage;

/// Where an open file belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRole {
    Model,
    /// Defines macros, tests or the like, wherever it lies: its Jinja is checked.
    Definitions,
    /// A node of the project that is turned off.
    TurnedOff,
    /// Under the project's model, test, snapshot or analysis folders, yet not known.
    UnknownProjectFile,
    Scratch,
    /// A YAML file: no analysis and no problems of its own are published for it.
    Yaml,
}

/// Used while no project has been read.
const DEFAULT_FOLDERS: [&str; 4] = ["models", "tests", "macros", "snapshots"];
const DEFINING_BLOCKS: [&str; 5] =
    ["macro", "test", "materialization", "docs", "snapshot"];

/// From the file's text, then from the project, then from its path.
pub fn find_file_role(
    path: &Path,
    text: &str,
    root: &Path,
    served: Option<&Analysis>,
) -> FileRole {
    if is_yaml_file(path) {
        return FileRole::Yaml;
    }
    if defines_things(text) {
        return FileRole::Definitions;
    }
    if let Some(analysis) = served {
        if analysis.node_of_file(path).is_some() {
            return FileRole::Model;
        }
        if analysis.is_orphan(path) || analysis.is_turned_off_node(path) {
            return FileRole::TurnedOff;
        }
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return FileRole::Scratch;
    };
    let folders = served.and_then(|analysis| analysis.project_folders());
    // The engine may give a folder absolute or relative; an empty one names nothing.
    let under = |folders: &[PathBuf]| {
        folders.iter().any(|folder| {
            let folder = folder.strip_prefix(root).unwrap_or(folder);
            !folder.as_os_str().is_empty() && relative.starts_with(folder)
        })
    };
    match folders {
        Some(folders) => {
            if under(&folders.macros) || under(std::slice::from_ref(&folders.packages))
            {
                return FileRole::Definitions;
            }
            let project_files = [
                &folders.models,
                &folders.tests,
                &folders.snapshots,
                &folders.analyses,
            ];
            match project_files.iter().any(|found| under(found)) {
                true => FileRole::UnknownProjectFile,
                false => FileRole::Scratch,
            }
        }
        None => {
            let first = relative
                .components()
                .next()
                .map(|part| part.as_os_str().to_string_lossy().to_string());
            match first.as_deref() {
                Some("macros") => FileRole::Definitions,
                Some(folder) if DEFAULT_FOLDERS.contains(&folder) => {
                    FileRole::UnknownProjectFile
                }
                _ => FileRole::Scratch,
            }
        }
    }
}

pub fn is_yaml_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "yml" || extension == "yaml")
}

/// A `{% macro %}`, `{% test %}`, `{% materialization %}`, `{% docs %}` or
/// `{% snapshot %}` block at the top level.
fn defines_things(text: &str) -> bool {
    let scan = scan_jinja(text);
    let mut depth = 0usize;
    for tag in &scan.tags {
        match tag.block_role {
            BlockRole::Opens => {
                let word = tag.block_word.as_deref().unwrap_or_default();
                if depth == 0 && DEFINING_BLOCKS.contains(&word) {
                    return true;
                }
                depth += 1;
            }
            BlockRole::Closes => depth = depth.saturating_sub(1),
            BlockRole::None => {}
        }
    }
    false
}

/// A turned-off model: what the saved file says, and the check of its Jinja.
pub fn check_turned_off_text(
    text: &str,
    path: &Path,
    served: &Analysis,
) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = find_no_lineage(served, path)
        .map(|no_lineage| prepare_turned_off_diagnostic(no_lineage.message))
        .into_iter()
        .collect();
    diagnostics.extend(check_macro_text(text));
    diagnostics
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
    let statements =
        drop_problems_at_placeholders(&scratch.sql, statements, &scratch.placeholders);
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
    let mut problems = problems;
    if let Some(unclosed) = find_unclosed_delimiter(&scratch.sql) {
        problems.push(Problem {
            severity: Severity::Warning,
            ..convert_syntax_problem(&unclosed)
        });
    }
    let secrets = find_pipeline_secrets(&scratch.sql);
    for mut problem in problems {
        hide_secret_text(&mut problem, &secrets);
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

/// A problem that starts in a `CONFIG` or `CREDENTIALS` clause shows none of its text.
fn hide_secret_text(problem: &mut Problem, secrets: &[SecretClause]) {
    let Some(clause) = secrets.iter().find(|clause| {
        (clause.span.start..clause.span.end).contains(&problem.at.start)
    }) else {
        return;
    };
    problem.message = format!(
        "`{}` does not read as written. Its text is not shown here, because it may hold a secret.",
        clause.word
    );
    problem.related.clear();
    problem.fixes.clear();
}

/// Nobody can know what a placeholder renders to: a statement whose problem sits at
/// one, right before one or right after one says nothing.
fn drop_problems_at_placeholders(
    sql: &str,
    statements: Vec<StatementOutcome>,
    placeholders: &[TextSpan],
) -> Vec<StatementOutcome> {
    let only_space = |from: usize, to: usize| {
        sql.get(from.min(to)..from.max(to))
            .is_some_and(|between| between.trim().is_empty())
    };
    let at_placeholder = |at: TextSpan| {
        placeholders.iter().any(|placeholder| {
            let overlaps = placeholder.start < at.end.max(at.start + 1)
                && at.start < placeholder.end.max(placeholder.start + 1);
            overlaps
                || only_space(placeholder.end, at.start)
                || only_space(at.end, placeholder.start)
        })
    };
    statements
        .into_iter()
        .filter(|outcome| match outcome {
            StatementOutcome::Broken { problem, .. } => !at_placeholder(problem.at),
            StatementOutcome::Parsed { .. } => true,
        })
        .collect()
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
pub(crate) fn prepare_project_names(analysis: &Analysis) -> ProjectNames {
    describe_project_names(analysis.known_models(), analysis.known_sources())
}

/// As `prepare_project_names`, with each model where it lives under another target. A
/// model that target does not list (an ephemeral one) and every source keep the names
/// of the editor's target.
pub(crate) fn prepare_target_names(
    analysis: &Analysis,
    build: &SharedBuild,
) -> ProjectNames {
    let models: Vec<KnownModel> = analysis
        .project
        .snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Model)
        .map(|node| KnownModel {
            name: node.name.clone(),
            relation: build
                .relations
                .get(&node.id)
                .unwrap_or(&node.relation)
                .clone(),
        })
        .collect();
    describe_project_names(&models, analysis.known_sources())
}

fn describe_project_names(
    models: &[KnownModel],
    sources: &[KnownSource],
) -> ProjectNames {
    ProjectNames {
        models: models
            .iter()
            .map(|model| ScratchModel {
                name: model.name.clone(),
                relation: quote_relation(&model.relation),
            })
            .collect(),
        sources: sources
            .iter()
            .map(|source| ScratchSource {
                source: source.source.clone(),
                table: source.table.clone(),
                relation: quote_relation(&source.relation),
            })
            .collect(),
    }
}

/// `` `database`.`table` ``, a backtick in a name doubled.
fn quote_relation(key: &s2_catalog::RelationKey) -> String {
    let quote = |name: &str| format!("`{}`", name.replace('`', "``"));
    format!("{}.{}", quote(&key.database), quote(&key.table))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn names_are_quoted_with_their_backticks_doubled() {
        let key = s2_catalog::RelationKey::new("shop`db", "odd`name");
        assert_eq!(quote_relation(&key), "`shop``db`.`odd``name`");
        let names = describe_project_names(
            &[KnownModel {
                name: "odd".to_string(),
                relation: key.clone(),
            }],
            &[KnownSource {
                source: "shop".to_string(),
                table: "odd".to_string(),
                relation: key,
            }],
        );
        assert_eq!(names.models[0].relation, "`shop``db`.`odd``name`");
        assert_eq!(names.sources[0].relation, "`shop``db`.`odd``name`");
    }

    const ROOT: &str = "/p";

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    /// The last two blocks of `also said`: one tag, and one tag with 3 more.
    fn placeholder_sentences() -> (String, String) {
        let text =
            std::fs::read_to_string(fixtures().join("edit/goldens/errors.md")).unwrap();
        let section = text.split("\n## also said\n").nth(1).unwrap();
        let blocks: Vec<String> = section
            .split("```\n")
            .skip(1)
            .step_by(2)
            .map(|block| block.trim_end().to_string())
            .collect();
        let count = blocks.len();
        (blocks[count - 2].clone(), blocks[count - 1].clone())
    }

    fn scratch(text: &str) -> Vec<Diagnostic> {
        check_scratch_text(text, "untitled:Untitled-1", None)
    }

    fn messages(diagnostics: &[Diagnostic]) -> Vec<&str> {
        diagnostics
            .iter()
            .map(|found| found.message.as_str())
            .collect()
    }

    const A_MACRO: &str = "{#- a comment -#}\n{% macro m(x) -%}\n{{ x }} as (\n    select * from {{ ref(x) }}\n)\n{%- endmacro %}\n";

    #[test]
    fn a_file_that_defines_a_macro_is_no_scratch_sql_wherever_it_lies() {
        for path in [
            "/p/analyses/m.sql",
            "/p/dbt_packages/pkg/macros/m.sql",
            "/elsewhere/m.sql",
        ] {
            let role = find_file_role(Path::new(path), A_MACRO, Path::new(ROOT), None);
            assert_eq!(role, FileRole::Definitions, "{path}");
        }
        assert!(check_macro_text(A_MACRO).is_empty());
        let nested = "{% if x %}{% macro m() %}{% endmacro %}{% endif %}";
        let role = find_file_role(Path::new("/p/a.sql"), nested, Path::new(ROOT), None);
        assert_eq!(role, FileRole::Scratch, "only at the top level");
    }

    #[test]
    fn a_macro_file_in_a_package_gets_only_the_jinja_check() {
        let path = Path::new("/p/dbt_packages/pkg/macros/m.sql");
        let typed = format!("{A_MACRO}{{{{ x ");
        assert_eq!(
            find_file_role(path, &typed, Path::new(ROOT), None),
            FileRole::Definitions
        );
        let found = check_macro_text(&typed);
        assert_eq!(messages(&found), ["This `{{` is not closed."]);
    }

    #[test]
    fn config_and_set_stand_for_nothing_in_scratch_sql() {
        let text = "{{ config(materialized='table') }}\n{% set x = 1 %}\n{% set y %}abc def{% endset %}\n{% do x.append(1) %}\n{# note #}\nselect 1 as one";
        assert_eq!(messages(&scratch(text)), Vec::<&str>::new());
    }

    #[test]
    fn a_problem_at_a_placeholder_is_not_reported() {
        let (one, _) = placeholder_sentences();
        for text in [
            "select {{ var('a') }} {{ var('b') }} from t",
            "{{ my_macro() }}",
            "select a from t where {{ my_filter() }}",
            "select a from t {{ my_join() }} where b = 1",
        ] {
            let found = scratch(text);
            let codes: Vec<String> = found
                .iter()
                .map(|found| format!("{:?}", found.code))
                .filter(|code| code.contains("sql-syntax"))
                .collect();
            assert!(codes.is_empty(), "{text}: {:?}", messages(&found));
            assert!(
                messages(&found)
                    .iter()
                    .all(|message| message.starts_with(&one[..30]))
            );
        }
        let found = scratch("select 1; selct 2");
        assert_eq!(found.len(), 1, "a problem away from any tag still shows");
    }

    #[test]
    fn the_placeholder_hint_is_said_once_and_counts() {
        let (one, more) = placeholder_sentences();
        let found = scratch(
            "select {{ a() }}, {{ b() }} from t {% if x %} where 1 = 1 {% endif %}",
        );
        assert_eq!(messages(&found), [more.as_str()]);
        assert_eq!(found[0].range.start.character, 7, "on the first tag");
        let found = scratch("select {{ a() }} as one");
        assert_eq!(messages(&found), [one.as_str()]);
    }

    fn gather_sql_files(folder: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match path.is_dir() {
                true => gather_sql_files(&path, found),
                false
                    if path.extension().is_some_and(|extension| extension == "sql") =>
                {
                    found.push(path)
                }
                false => {}
            }
        }
    }

    #[test]
    fn no_message_names_the_placeholder() {
        let mut files = Vec::new();
        for fixture in ["mini_vault", "lint_vault", "live_shop"] {
            for folder in ["models", "macros", "tests"] {
                gather_sql_files(&fixtures().join(fixture).join(folder), &mut files);
            }
        }
        assert!(files.len() > 30, "{}", files.len());
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            for found in scratch(&text).iter().chain(&check_macro_text(&text)) {
                assert!(
                    !found.message.contains("s2_jinja"),
                    "{}: {}",
                    file.display(),
                    found.message
                );
            }
        }
    }
}
