//! `dbt-s2 lint` and `dbt-s2 chunks`: findings and chunk plans at file positions.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use miette::miette;
use serde_json::{Value, json};

use s2_lint::{
    ChunkPlan, ChunkSetup, Finding, LintOptions, LintReport, NotChunkedReason, Place,
    ResultSplit, Rule, SETTING_ELSEWHERE, Severity, Swap, check_project,
    describe_chunk_plan, describe_chunk_plan_text, explain_rule,
    locate_config_call_setting, locate_yaml_column, locate_yaml_setting,
};
use s2_project::{NodeKind, ProjectNode, ProjectSnapshot};
use s2_sourcemap::TemplateLocation;
use s2_sql::{SqlText, TextSpan, locate_span};

use crate::cli::{ChunksArgs, Cli, FailOnArg, LintArgs, OutputFormat};
use crate::source::{engine_output_of, load_project};

/// A place in a file the user edits, 1-based.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    file: String,
    line: u64,
    column: u64,
}

/// Where a place is written; `elsewhere` when a setting is in neither the model's
/// `config()` nor its YAML entry.
struct Located {
    position: Position,
    elsewhere: bool,
}

/// Turns places into file positions, reading each file once.
struct Locator<'s> {
    snapshot: &'s ProjectSnapshot,
    root: PathBuf,
    files: RefCell<HashMap<PathBuf, Option<String>>>,
}

impl<'s> Locator<'s> {
    fn new(snapshot: &'s ProjectSnapshot) -> Locator<'s> {
        Locator {
            snapshot,
            root: snapshot.project_root.clone().unwrap_or_default(),
            files: RefCell::new(HashMap::new()),
        }
    }

    fn read(&self, relative: &Path) -> Option<String> {
        self.files
            .borrow_mut()
            .entry(relative.to_path_buf())
            .or_insert_with(|| std::fs::read_to_string(self.root.join(relative)).ok())
            .clone()
    }

    fn at_offset(file: &Path, text: &str, offset: usize) -> Position {
        let at = SqlText::new(text).line_column(offset);
        Position {
            file: file.display().to_string(),
            line: at.line,
            column: at.column,
        }
    }

    fn first_line(file: &Path) -> Position {
        Position {
            file: file.display().to_string(),
            line: 1,
            column: 1,
        }
    }

    fn model_file(node: &ProjectNode) -> PathBuf {
        node.file_path
            .clone()
            .or_else(|| node.yaml_path.clone())
            .unwrap_or_else(|| PathBuf::from(&node.name))
    }

    fn locate(&self, node: &ProjectNode, place: &Place) -> Located {
        let file = Self::model_file(node);
        let found = |position| Located {
            position,
            elsewhere: false,
        };
        match place {
            Place::Sql { variant, span } => found(
                self.locate_sql(node, *variant, *span)
                    .unwrap_or_else(|| Self::first_line(&file)),
            ),
            Place::Setting { key, item } => {
                let item = item.as_deref();
                let in_template = self.read(&file).and_then(|template| {
                    let span = locate_config_call_setting(&template, key, item)?;
                    Some(Self::at_offset(&file, &template, span.start))
                });
                let in_yaml = || {
                    let yaml_path = node.yaml_path.as_ref()?;
                    let yaml = self.read(yaml_path)?;
                    let span = locate_yaml_setting(&yaml, &node.name, key, item)?;
                    Some(Self::at_offset(yaml_path, &yaml, span.start))
                };
                match in_template.or_else(in_yaml) {
                    Some(position) => found(position),
                    None => Located {
                        position: Self::first_line(&file),
                        elsewhere: true,
                    },
                }
            }
            Place::DeclaredColumn { name } => {
                let in_yaml = node.yaml_path.as_ref().and_then(|yaml_path| {
                    let yaml = self.read(yaml_path)?;
                    let span = locate_yaml_column(&yaml, &node.name, name)?;
                    Some(Self::at_offset(yaml_path, &yaml, span.start))
                });
                let fallback = node.yaml_path.as_deref().unwrap_or(&file);
                found(in_yaml.unwrap_or_else(|| Self::first_line(fallback)))
            }
            Place::Model => found(Self::first_line(&file)),
        }
    }

    /// Through the render's source map; inside a macro call, the call.
    fn locate_sql(
        &self,
        node: &ProjectNode,
        variant: s2_project::RenderVariant,
        span: s2_sql::sqlparser::tokenizer::Span,
    ) -> Option<Position> {
        let render = node.find_render(variant)?;
        let compiled = locate_span(&SqlText::new(&render.sql), span)?;
        let file = Self::model_file(node);
        let template = self.read(&file);
        let start = TextSpan::new(compiled.start, compiled.start);
        let located = match (&render.source_map, &template) {
            (Some(map), Some(template)) => match map.locate_in_template(start) {
                TemplateLocation::Exact(at) => {
                    let start =
                        find_enclosing_call(template, at.start).unwrap_or(at.start);
                    Self::at_offset(&file, template, start)
                }
                TemplateLocation::InsideMacroCall { call } => {
                    Self::at_offset(&file, template, call.start)
                }
                TemplateLocation::Injected => Self::first_line(&file),
            },
            _ => Self::at_offset(&file, &render.sql, compiled.start),
        };
        Some(located)
    }
}

/// The `{{` of the macro call whose text holds `offset`: a finding in the SQL a
/// call renders sits on the call, also where it repeats an argument of the call.
fn find_enclosing_call(template: &str, offset: usize) -> Option<usize> {
    let before = template.get(..offset)?;
    let opened = before.rfind("{{")?;
    let closed_since = before[opened..].contains("}}");
    (!closed_since).then_some(opened)
}

/// A finding as the command prints it.
struct Shown {
    position: Position,
    severity: Severity,
    rule: Rule,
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
        (&left.position, left.rule).cmp(&(&right.position, right.rule))
    });
    shown
}

fn prepare_one(locator: &Locator, finding: &Finding) -> Option<Shown> {
    let node = locator.snapshot.nodes.get(&finding.node)?;
    let located = locator.locate(node, &finding.at);
    let mut message = finding.message.clone();
    if located.elsewhere {
        message.push_str(SETTING_ELSEWHERE);
    }
    let related = finding
        .related
        .iter()
        .filter_map(|related| {
            let holder = locator.snapshot.nodes.get(&related.node)?;
            let position = locator.locate(holder, &related.place).position;
            Some((position, related.message.clone()))
        })
        .collect();
    Some(Shown {
        position: located.position,
        severity: finding.severity,
        rule: finding.rule,
        model: node.name.clone(),
        message,
        related,
    })
}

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
) -> String {
    let mut text = String::new();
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
            finding.rule.id(),
            finding.message
        ));
        for (position, message) in &finding.related {
            text.push_str(&format!("      {}  {message}\n", render_position(position)));
        }
    }
    if !text.is_empty() {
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
                "rule": finding.rule.id(),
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

pub fn run_lint(cli: &Cli, args: &LintArgs) -> miette::Result<ExitCode> {
    if let Some(rule) = args.explain {
        println!("{}", explain_rule(rule));
        return Ok(ExitCode::SUCCESS);
    }
    if args.source.project.is_none() && args.source.artifacts.is_none() {
        let mut command = <Cli as clap::CommandFactory>::command();
        command.build();
        let lint = command
            .find_subcommand_mut("lint")
            .expect("lint is a subcommand");
        lint.error(
            clap::error::ErrorKind::MissingRequiredArgument,
            "give --project <dir> or --artifacts <dir>, or --explain <rule>",
        )
        .exit();
    }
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
    let mut skipped: BTreeSet<Rule> = args.skip.iter().copied().collect();
    if !args.only.is_empty() {
        skipped.extend(Rule::ALL.iter().filter(|rule| !args.only.contains(rule)));
    }
    let options = LintOptions { skipped, models };
    let coverage = indexed.summarize_coverage();
    let report = check_project(snapshot, &indexed.lineage, &coverage, &options);
    let locator = Locator::new(snapshot);
    let shown = prepare_shown(&locator, &report);
    match cli.format {
        OutputFormat::Text => print!("{}", render_lint(snapshot, &shown, &report)),
        OutputFormat::Json => println!("{:#}", lint_to_json(snapshot, &shown, &report)),
    }
    Ok(match fails(&shown, snapshot, args.fail_on) {
        true => ExitCode::from(1),
        false => ExitCode::SUCCESS,
    })
}

pub fn show_chunk_plan(cli: &Cli, args: &ChunksArgs) -> miette::Result<ExitCode> {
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
    let locator = Locator::new(snapshot);
    match cli.format {
        OutputFormat::Text => {
            let line_of = |place: &Place| {
                usize::try_from(locator.locate(node, place).position.line).ok()
            };
            print!("{}", describe_chunk_plan_text(&plan, &line_of));
        }
        OutputFormat::Json => println!("{:#}", plan_to_json(&locator, node, &plan)),
    }
    Ok(ExitCode::SUCCESS)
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
                    let mut entry = position_to_json(
                        &locator.locate(node, &input.read_at).position,
                    );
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
                    let mut entry =
                        position_to_json(&locator.locate(node, &note.at).position);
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

    fn shown(severity: Severity, model: &str) -> Shown {
        Shown {
            position: Position {
                file: format!("models/{model}.sql"),
                line: 1,
                column: 1,
            },
            severity,
            rule: Rule::ChunkJoin,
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
