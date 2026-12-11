//! `dbt-s2 lint` and `dbt-s2 chunks`: findings and chunk plans at file positions.

use crate::exit::Exit;
use std::collections::BTreeSet;
use std::path::Path;

use miette::miette;
use serde_json::{Value, json};

use s2_lint::{
    ChunkPlan, ChunkSetup, FilePlace, Finding, LintOptions, LintReport, Locator,
    NotChunkedReason, Place, ResultSplit, SETTING_ELSEWHERE, Severity, Swap, Written,
    check_allowed_rule_names, check_project, describe_chunk_plan,
    describe_chunk_plan_text, explain_rule,
};
use s2_project::{NodeKind, ProjectNode, ProjectSnapshot};

use crate::cli::{ChunksArgs, Cli, FailOnArg, LintArgs, OutputFormat};
use crate::rules::{RulesRead, name_checks_on_the_command_line, read_rules};
use crate::source::{engine_output_of, load_project};

/// A place in a file the user edits, 1-based.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    file: String,
    line: u64,
    column: u64,
}

impl Position {
    fn of(place: &FilePlace) -> Position {
        Position {
            file: place.file.display().to_string(),
            line: place.start.line,
            column: place.start.column,
        }
    }
}

/// Reads the project's files from disk.
fn prepare_locator(snapshot: &ProjectSnapshot) -> Locator<'_> {
    let root = snapshot.project_root.clone().unwrap_or_default();
    let read = move |relative: &Path| std::fs::read_to_string(root.join(relative)).ok();
    Locator::new(snapshot, Box::new(read))
}

/// A finding as the command prints it.
struct Shown {
    position: Position,
    severity: Severity,
    /// A rule's id, or `unknown-rule`.
    code: &'static str,
    model: String,
    message: String,
    related: Vec<(Position, String)>,
}

fn prepare_shown(locator: &Locator, report: &LintReport) -> Vec<Shown> {
    let mut shown: Vec<Shown> = report
        .findings
        .iter()
        .filter_map(|finding| prepare_one(locator, finding))
        .collect();
    shown.sort_by(|left, right| {
        (&left.position, left.code).cmp(&(&right.position, right.code))
    });
    shown
}

fn prepare_one(locator: &Locator, finding: &Finding) -> Option<Shown> {
    let node = locator.snapshot().nodes.get(&finding.node)?;
    let located = locator.locate(node, &finding.at);
    let mut message = finding.message.clone();
    if located.written == Written::Elsewhere {
        message.push_str(SETTING_ELSEWHERE);
    }
    let related = finding
        .related
        .iter()
        .filter_map(|related| {
            let holder = locator.snapshot().nodes.get(&related.node)?;
            let position = Position::of(&locator.locate(holder, &related.place));
            Some((position, related.message.clone()))
        })
        .collect();
    Some(Shown {
        position: Position::of(&located),
        severity: finding.severity,
        code: finding.rule.id(),
        model: node.name.clone(),
        message,
        related,
    })
}

/// Names in an `allow` list that are no rule: shown like findings, never allowed.
fn prepare_unknown_rules(locator: &Locator, options: &LintOptions) -> Vec<Shown> {
    check_allowed_rule_names(locator.snapshot(), options)
        .into_iter()
        .filter_map(|unknown| {
            let node = locator.snapshot().nodes.get(&unknown.node)?;
            Some(Shown {
                position: Position::of(&locator.locate(node, &unknown.at)),
                severity: Severity::Warning,
                code: UNKNOWN_RULE,
                model: node.name.clone(),
                message: unknown.message,
                related: Vec::new(),
            })
        })
        .collect()
}

const UNKNOWN_RULE: &str = "unknown-rule";

fn plural(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        _ => format!("{count} {many}"),
    }
}

fn count_severity(shown: &[Shown], severity: Severity) -> usize {
    shown
        .iter()
        .filter(|finding| finding.severity == severity)
        .count()
}

fn describe_summary(shown: &[Shown], report: &LintReport) -> String {
    let checked = plural(report.checked, "model", "models");
    let mut checked_text = format!("{checked} checked");
    if report.not_checked > 0 {
        let whose = match report.not_checked {
            1 => "its",
            _ => "their",
        };
        checked_text.push_str(&format!(
            ", {} not checked ({whose} SQL does not compile or parse)",
            report.not_checked
        ));
    }
    let allowed = match report.allowed {
        0 => String::new(),
        count => format!(" {count} allowed by a model's meta."),
    };
    if shown.is_empty() {
        return format!("No findings.{allowed} {checked_text}.");
    }
    let models: BTreeSet<&str> =
        shown.iter().map(|finding| finding.model.as_str()).collect();
    let counts: Vec<String> = [
        (Severity::Error, "error", "errors"),
        (Severity::Warning, "warning", "warnings"),
        (Severity::Hint, "hint", "hints"),
    ]
    .iter()
    .map(|(severity, one, many)| (count_severity(shown, *severity), one, many))
    .filter(|(count, _, _)| *count > 0)
    .map(|(count, one, many)| plural(count, one, many))
    .collect();
    format!(
        "{} in {}: {}.{allowed} {checked_text}.",
        plural(shown.len(), "finding", "findings"),
        plural(models.len(), "model", "models"),
        counts.join(", ")
    )
}

fn render_position(position: &Position) -> String {
    format!("{}:{}:{}", position.file, position.line, position.column)
}

fn render_lint(
    snapshot: &ProjectSnapshot,
    shown: &[Shown],
    report: &LintReport,
    rules: &RulesRead,
) -> String {
    let mut text = rules.describe_places_read();
    let problems = rules.describe_problems();
    if !problems.is_empty() {
        text.push_str(&problems);
        text.push('\n');
    }
    let findings_at = text.len();
    for problem in &snapshot.load_problems {
        text.push_str(&format!(
            "{}:{}:{}  error  load\n    {}\n",
            problem.file.display(),
            problem.line.max(1),
            problem.column.max(1),
            problem.message
        ));
    }
    for finding in shown {
        text.push_str(&format!(
            "{}  {}  {}\n    {}\n",
            render_position(&finding.position),
            finding.severity.id(),
            finding.code,
            finding.message
        ));
        for (position, message) in &finding.related {
            text.push_str(&format!("      {}  {message}\n", render_position(position)));
        }
    }
    if text.len() > findings_at {
        text.push('\n');
    }
    text.push_str(&describe_summary(shown, report));
    text.push('\n');
    text
}

fn position_to_json(position: &Position) -> Value {
    json!({ "file": position.file, "line": position.line, "column": position.column })
}

fn lint_to_json(
    snapshot: &ProjectSnapshot,
    shown: &[Shown],
    report: &LintReport,
    rules: &RulesRead,
) -> Value {
    let findings: Vec<Value> = shown
        .iter()
        .map(|finding| {
            let related: Vec<Value> = finding
                .related
                .iter()
                .map(|(position, message)| {
                    let mut entry = position_to_json(position);
                    entry["message"] = json!(message);
                    entry
                })
                .collect();
            json!({
                "rule": finding.code,
                "severity": finding.severity.id(),
                "model": finding.model,
                "file": finding.position.file,
                "line": finding.position.line,
                "column": finding.position.column,
                "message": finding.message,
                "related": related,
            })
        })
        .collect();
    let models: BTreeSet<&str> =
        shown.iter().map(|finding| finding.model.as_str()).collect();
    let mut output = json!({
        "rules_from": rules.rules_from,
        "findings": findings,
        "summary": {
            "findings": shown.len(),
            "models": models.len(),
            "errors": count_severity(shown, Severity::Error),
            "warnings": count_severity(shown, Severity::Warning),
            "hints": count_severity(shown, Severity::Hint),
            "allowed": report.allowed,
            "checked": report.checked,
            "not_checked": report.not_checked,
        },
    });
    if !rules.problems.is_empty() {
        output["problems"] = Value::Array(rules.problems_to_json());
    }
    if !snapshot.load_problems.is_empty() {
        output["load_problems"] = snapshot
            .load_problems
            .iter()
            .map(|problem| {
                json!({
                    "file": problem.file.display().to_string(),
                    "line": problem.line,
                    "column": problem.column,
                    "message": problem.message,
                })
            })
            .collect();
    }
    output
}

/// Whether anything is at or above `--fail-on`; a load error counts as an error.
fn fails(shown: &[Shown], snapshot: &ProjectSnapshot, fail_on: FailOnArg) -> bool {
    let threshold = match fail_on {
        FailOnArg::Error => Severity::Error,
        FailOnArg::Warning => Severity::Warning,
        FailOnArg::Hint => Severity::Hint,
        FailOnArg::Never => return false,
    };
    !snapshot.load_problems.is_empty()
        || shown.iter().any(|finding| finding.severity <= threshold)
}

fn find_model<'s>(
    snapshot: &'s ProjectSnapshot,
    name: &str,
) -> miette::Result<&'s ProjectNode> {
    snapshot
        .find_node(name)
        .filter(|node| node.kind == NodeKind::Model)
        .ok_or_else(|| miette!("model {name:?} is not in the project (or is disabled)"))
}

pub fn run_lint(cli: &Cli, args: &LintArgs) -> miette::Result<Exit> {
    if let Some(rule) = args.explain {
        sayln!("{}", explain_rule(rule));
        return Ok(Exit::Done);
    }
    if args.source.project.is_none() && args.source.artifacts.is_none() {
        let mut command = <Cli as clap::CommandFactory>::command();
        command.build();
        let lint = command
            .find_subcommand_mut("lint")
            .expect("lint is a subcommand");
        return Ok(Exit::tell_usage(lint.error(
            clap::error::ErrorKind::MissingRequiredArgument,
            "give --project <dir> or --artifacts <dir>, or --explain <rule>",
        )));
    }
    let rules = read_rules(
        args.source
            .project
            .as_deref()
            .or_else(|| project_beside_artifacts(cli)),
        args.settings.settings.as_ref(),
        &name_checks_on_the_command_line(&args.skip, &args.only),
    )?;
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        engine_output_of(cli),
    )?;
    let indexed = &project.indexed;
    let snapshot = &indexed.snapshot;
    let models = match args.models.is_empty() {
        true => None,
        false => Some(
            args.models
                .iter()
                .map(|name| Ok(find_model(snapshot, name)?.id.clone()))
                .collect::<miette::Result<BTreeSet<_>>>()?,
        ),
    };
    // A model's `allow` may name a rule of the house style too.
    let other_rule_names = s2_refactor::StyleRule::ALL
        .iter()
        .map(|rule| rule.id().to_string())
        .collect();
    let options = LintOptions {
        skipped: rules.in_force.checks_off(),
        models,
        other_rule_names,
    };
    let coverage = indexed.summarize_coverage();
    let report = check_project(snapshot, &indexed.lineage, &coverage, &options);
    let locator = prepare_locator(snapshot);
    let mut shown = prepare_shown(&locator, &report);
    shown.extend(prepare_unknown_rules(&locator, &options));
    shown.sort_by(|left, right| {
        (&left.position, left.code).cmp(&(&right.position, right.code))
    });
    match cli.format {
        OutputFormat::Text => {
            say!("{}", render_lint(snapshot, &shown, &report, &rules))
        }
        OutputFormat::Json => {
            sayln!("{:#}", lint_to_json(snapshot, &shown, &report, &rules))
        }
    }
    Ok(match fails(&shown, snapshot, args.fail_on) {
        true => Exit::NotDone,
        false => Exit::Done,
    })
}

/// The project folder that goes with `--artifacts`, when `--project-dir` names one.
fn project_beside_artifacts(cli: &Cli) -> Option<&Path> {
    cli.project_dir
        .join("dbt_project.yml")
        .is_file()
        .then_some(cli.project_dir.as_path())
}

pub fn show_chunk_plan(cli: &Cli, args: &ChunksArgs) -> miette::Result<Exit> {
    let project = load_project(
        cli,
        &args.source,
        args.warehouse_columns,
        engine_output_of(cli),
    )?;
    let indexed = &project.indexed;
    let snapshot = &indexed.snapshot;
    let node = find_model(snapshot, &args.model)?;
    let lineage = indexed
        .lineage
        .find_node(&node.id)
        .ok_or_else(|| miette!("{} was not traced", node.name))?;
    let plan = describe_chunk_plan(node, lineage, snapshot);
    let locator = prepare_locator(snapshot);
    match cli.format {
        OutputFormat::Text => {
            let line_of = |place: &Place| {
                usize::try_from(locator.locate(node, place).start.line).ok()
            };
            say!("{}", describe_chunk_plan_text(&plan, &line_of));
        }
        OutputFormat::Json => sayln!("{:#}", plan_to_json(&locator, node, &plan)),
    }
    Ok(Exit::Done)
}

fn plan_to_json(locator: &Locator, node: &ProjectNode, plan: &ChunkPlan) -> Value {
    let rebuild_to_json = |rebuild: &s2_lint::Rebuild| {
        json!({
            "chunks": rebuild.chunks,
            "swap": matches!(rebuild.swap, Swap::SwappedIn),
        })
    };
    let mut output = json!({
        "model": plan.model,
        "materialization": format!("{:?}", plan.materialization).to_lowercase(),
    });
    match &plan.setup {
        ChunkSetup::NotChunked(reason) => {
            output["chunked"] = json!(false);
            output["reason"] = json!(match reason {
                NotChunkedReason::ChunksNotSet => "chunks_not_set",
                NotChunkedReason::OneChunk => "one_chunk",
                NotChunkedReason::NotATable => "not_a_table",
                NotChunkedReason::Microbatch => "microbatch",
                NotChunkedReason::NoFirstBuild => "no_first_build",
            });
        }
        ChunkSetup::SplitResult { rebuild, by } => {
            output["chunked"] = json!(true);
            output["rebuild"] = rebuild_to_json(rebuild);
            output["split_result_by"] = match by {
                ResultSplit::ChunkOutputBy(column) => {
                    json!({ "setting": "chunk_output_by", "column": column })
                }
                ResultSplit::UniqueKey(column) => {
                    json!({ "setting": "unique_key", "column": column })
                }
                ResultSplit::Nothing => Value::Null,
            };
        }
        ChunkSetup::FilteredInputs(inputs) => {
            output["chunked"] = json!(true);
            output["rebuild"] = rebuild_to_json(&inputs.rebuild);
            output["inputs"] = inputs
                .inputs
                .iter()
                .map(|input| {
                    let mut entry = position_to_json(&Position::of(
                        &locator.locate(node, &input.read_at),
                    ));
                    entry["name"] = json!(input.name);
                    entry["chunk_filter"] = json!(input.filter);
                    entry
                })
                .collect();
            output["checked"] = json!({
                "joins": inputs.joins,
                "group_bys": inputs.groupings,
                "windows": inputs.windows,
            });
            output["not_checked"] = inputs
                .not_checked
                .iter()
                .map(|note| {
                    let mut entry = position_to_json(&Position::of(
                        &locator.locate(node, &note.at),
                    ));
                    entry["kind"] = json!(format!("{:?}", note.kind));
                    entry
                })
                .collect();
            output["findings"] = json!(inputs.findings);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use s2_lint::Rule;

    fn shown(severity: Severity, model: &str) -> Shown {
        Shown {
            position: Position {
                file: format!("models/{model}.sql"),
                line: 1,
                column: 1,
            },
            severity,
            code: Rule::ChunkJoin.id(),
            model: model.to_string(),
            message: String::new(),
            related: Vec::new(),
        }
    }

    #[test]
    fn summary_says_how_many_models_were_not_checked() {
        let shown = [
            shown(Severity::Error, "a"),
            shown(Severity::Warning, "a"),
            shown(Severity::Warning, "b"),
        ];
        let report = LintReport {
            findings: Vec::new(),
            allowed: 0,
            checked: 18,
            not_checked: 1,
        };
        let golden = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/lint/goldens/messages.md"),
        )
        .unwrap();
        let expected = golden
            .split("\n## lint-summary-not-checked\n")
            .nth(1)
            .and_then(|section| section.split("```\n").nth(1))
            .unwrap()
            .trim_end();
        assert_eq!(describe_summary(&shown, &report), expected);
    }
}
