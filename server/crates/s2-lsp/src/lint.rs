//! The findings of `s2-lint` as diagnostics, the chunk plan of each model, and the
//! action that explains a rule.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Instant;

use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Command, Diagnostic,
    DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString,
    Position, Range,
};
use s2_graph::{CoverageReport, IndexedProject, NodeLineage};
use s2_lint::{
    ChunkPlan, ChunkSetup, FilePlace, LintOptions, Locator, NotChunkedReason, Rule,
    SETTING_ELSEWHERE, Severity, Written, check_allowed_rule_names, check_project,
    describe_chunk_lens, describe_chunk_pick, describe_chunk_pick_checked,
    describe_chunk_plan, describe_chunk_plan_text, describe_chunk_read,
    describe_explain_action,
};
use s2_project::{NodeId, NodeKind, ProjectNode, ProjectSnapshot};
use s2_refactor::{RulesInForce, StyleRule, StyleRuleRef};

use crate::analysis::ProjectIndex;
use crate::protocol::{ChunkPlanInputView, ChunkPlanView, command};

const SOURCE: &str = "dbt S2";

/// What a model's `allow` may name besides the lint rules.
fn style_rule_names() -> Vec<String> {
    StyleRule::ALL
        .iter()
        .map(|rule| rule.id().to_string())
        .collect()
}

/// One run of the lint over the whole project.
pub struct LintRun {
    /// By file URI.
    pub diagnostics: BTreeMap<String, Vec<Diagnostic>>,
    pub checked: usize,
    pub findings: usize,
    pub milliseconds: u128,
}

impl LintRun {
    pub fn describe(&self) -> String {
        format!(
            "lint: {} models checked, {} findings, {} ms",
            self.checked, self.findings, self.milliseconds
        )
    }
}

/// Templates as the index read them; every other file from disk.
fn prepare_locator(index: &ProjectIndex) -> Locator<'_> {
    let read = |relative: &Path| {
        index
            .indexed_template(relative)
            .map(str::to_string)
            .or_else(|| std::fs::read_to_string(index.root.join(relative)).ok())
    };
    Locator::new(&index.project.snapshot, Box::new(read))
}

/// As `prepare_locator`, over `snapshot`, with `text` for the file at `relative`.
fn prepare_buffer_locator<'a>(
    index: &'a ProjectIndex,
    snapshot: &'a ProjectSnapshot,
    relative: &'a Path,
    text: &'a str,
) -> Locator<'a> {
    let read = move |file: &Path| match file == relative {
        true => Some(text.to_string()),
        false => index
            .indexed_template(file)
            .map(str::to_string)
            .or_else(|| std::fs::read_to_string(index.root.join(file)).ok()),
    };
    Locator::new(snapshot, Box::new(read))
}

pub fn run_lint(index: &ProjectIndex, skipped: &BTreeSet<Rule>) -> LintRun {
    let started = Instant::now();
    let project = &index.project;
    let coverage = project.summarize_coverage();
    let options = LintOptions {
        skipped: skipped.clone(),
        models: None,
        other_rule_names: style_rule_names(),
    };
    let report =
        check_project(&project.snapshot, &project.lineage, &coverage, &options);
    let locator = prepare_locator(index);
    let file_uri = |file: &Path| index.file_uri(file);
    let mut diagnostics = describe_findings(&report.findings, &locator, &file_uri);
    for (uri, found) in describe_unknown_rules(&locator, &options, &file_uri) {
        diagnostics.entry(uri).or_default().extend(found);
    }
    LintRun {
        diagnostics,
        checked: report.checked,
        findings: report.findings.len(),
        milliseconds: started.elapsed().as_millis(),
    }
}

/// The lint of one model with the text on screen: `project` already holds that
/// model's renders and lineage. Its diagnostics in its own file, and its chunk plan.
pub fn lint_buffer(
    index: &ProjectIndex,
    project: &IndexedProject,
    node: &NodeId,
    text: &str,
    skipped: &BTreeSet<Rule>,
    served: &[Diagnostic],
) -> (Vec<Diagnostic>, Option<ChunkPlanView>) {
    let Some(project_node) = project.snapshot.nodes.get(node) else {
        return (Vec::new(), None);
    };
    let Some(relative) = project_node.file_path.as_deref() else {
        return (Vec::new(), None);
    };
    // Only this model's coverage; the shard-key pass reads the joins of the whole
    // project, and this file's text changes none of its findings here.
    let coverage = CoverageReport {
        nodes: project
            .lineage
            .summarize_node_coverage(node, &project.snapshot)
            .into_iter()
            .collect(),
        ..CoverageReport::default()
    };
    let mut buffer_skipped = skipped.clone();
    buffer_skipped.insert(Rule::ShardKey);
    let options = LintOptions {
        skipped: buffer_skipped,
        models: Some(BTreeSet::from([node.clone()])),
        other_rule_names: style_rule_names(),
    };
    let report =
        check_project(&project.snapshot, &project.lineage, &coverage, &options);
    let locator = prepare_buffer_locator(index, &project.snapshot, relative, text);
    let file_uri = |file: &Path| index.file_uri(file);
    let mut found = describe_findings(&report.findings, &locator, &file_uri);
    let own_uri = index.file_uri(relative);
    let shard_key = served
        .iter()
        .filter(|diagnostic| {
            diagnostic.code
                == Some(NumberOrString::String(Rule::ShardKey.id().to_string()))
        })
        .cloned();
    found.entry(own_uri.clone()).or_default().extend(shard_key);
    for (uri, unknown) in describe_unknown_rules(&locator, &options, &file_uri) {
        found.entry(uri).or_default().extend(unknown);
    }
    let diagnostics = found.remove(&own_uri).unwrap_or_default();
    let plan = (project_node.kind == NodeKind::Model).then(|| {
        let lineage = project.lineage.find_node(node);
        prepare_chunk_plan(
            lineage,
            &project.snapshot,
            &locator,
            &file_uri,
            project_node,
        )
    });
    (diagnostics, plan)
}

/// Names in a model's `allow` list that are no rule, at their YAML or `config()`
/// place, by file URI. No setting turns them off.
fn describe_unknown_rules(
    locator: &Locator,
    options: &LintOptions,
    file_uri: &dyn Fn(&Path) -> String,
) -> BTreeMap<String, Vec<Diagnostic>> {
    let snapshot = locator.snapshot();
    let mut diagnostics: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for unknown in check_allowed_rule_names(snapshot, options) {
        let Some(node) = snapshot.nodes.get(&unknown.node) else {
            continue;
        };
        let place = locator.locate(node, &unknown.at);
        let diagnostic = Diagnostic {
            range: range_of_place(locator, &place),
            severity: Some(DiagnosticSeverity::WARNING),
            code: Some(NumberOrString::String(UNKNOWN_RULE.to_string())),
            source: Some(SOURCE.to_string()),
            message: unknown.message,
            ..Diagnostic::default()
        };
        diagnostics
            .entry(file_uri(&place.file))
            .or_default()
            .push(diagnostic);
    }
    diagnostics
}

const UNKNOWN_RULE: &str = "unknown-rule";

/// By file URI.
fn describe_findings(
    findings: &[s2_lint::Finding],
    locator: &Locator,
    file_uri: &dyn Fn(&Path) -> String,
) -> BTreeMap<String, Vec<Diagnostic>> {
    let snapshot = locator.snapshot();
    let mut diagnostics: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for finding in findings {
        let Some(node) = snapshot.nodes.get(&finding.node) else {
            continue;
        };
        let located = locator.locate(node, &finding.at);
        let mut message = finding.message.clone();
        if located.written == Written::Elsewhere {
            message.push_str(SETTING_ELSEWHERE);
        }
        let related: Vec<DiagnosticRelatedInformation> = finding
            .related
            .iter()
            .filter_map(|related| {
                let holder = snapshot.nodes.get(&related.node)?;
                let place = locator.locate(holder, &related.place);
                Some(DiagnosticRelatedInformation {
                    location: Location {
                        uri: file_uri(&place.file).parse().ok()?,
                        range: range_of_place(locator, &place),
                    },
                    message: related.message.clone(),
                })
            })
            .collect();
        let diagnostic = Diagnostic {
            range: range_of_place(locator, &located),
            severity: Some(match finding.severity {
                Severity::Error => DiagnosticSeverity::ERROR,
                Severity::Warning => DiagnosticSeverity::WARNING,
                Severity::Hint => DiagnosticSeverity::INFORMATION,
            }),
            code: Some(NumberOrString::String(finding.rule.id().to_string())),
            source: Some(SOURCE.to_string()),
            message,
            related_information: (!related.is_empty()).then_some(related),
            ..Diagnostic::default()
        };
        diagnostics
            .entry(file_uri(&located.file))
            .or_default()
            .push(diagnostic);
    }
    diagnostics
}

/// The lint's diagnostics added to the others of each file.
pub fn merge_diagnostics(
    mut diagnostics: BTreeMap<String, Vec<Diagnostic>>,
    lint: BTreeMap<String, Vec<Diagnostic>>,
) -> BTreeMap<String, Vec<Diagnostic>> {
    for (uri, found) in lint {
        diagnostics.entry(uri).or_default().extend(found);
    }
    diagnostics
}

/// 1-based line and character column to LSP's UTF-16 range.
fn range_of_place(locator: &Locator, place: &FilePlace) -> Range {
    let fallback = |at: s2_sql::LineColumn| {
        Position::new(
            at.line.saturating_sub(1) as u32,
            at.column.saturating_sub(1) as u32,
        )
    };
    let Some(text) = locator.read(&place.file) else {
        return Range::new(fallback(place.start), fallback(place.end));
    };
    let convert = |at: s2_sql::LineColumn| match text.byte_offset(at) {
        Some(offset) => {
            let position = text.utf16_position(offset);
            Position::new(position.line, position.character)
        }
        None => fallback(at),
    };
    Range::new(convert(place.start), convert(place.end))
}

/// The chunk plan of every model, by node.
pub fn prepare_chunk_plans(index: &ProjectIndex) -> HashMap<NodeId, ChunkPlanView> {
    let locator = prepare_locator(index);
    let snapshot = &index.project.snapshot;
    let file_uri = |file: &Path| index.file_uri(file);
    snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Model)
        .map(|node| {
            let lineage = index.find_lineage(&node.id);
            let plan = prepare_chunk_plan(lineage, snapshot, &locator, &file_uri, node);
            (node.id.clone(), plan)
        })
        .collect()
}

fn prepare_chunk_plan(
    lineage: Option<&NodeLineage>,
    snapshot: &ProjectSnapshot,
    locator: &Locator,
    file_uri: &dyn Fn(&Path) -> String,
    node: &ProjectNode,
) -> ChunkPlanView {
    let plan = match lineage {
        Some(lineage) => describe_chunk_plan(node, lineage, snapshot),
        None => ChunkPlan {
            model: node.name.clone(),
            materialization: node.config.materialization,
            setup: ChunkSetup::NotChunked(match node.config.chunks {
                None => NotChunkedReason::ChunksNotSet,
                Some(_) => NotChunkedReason::NoFirstBuild,
            }),
        },
    };
    let line_of = |place: &s2_lint::Place| {
        usize::try_from(locator.locate(node, place).start.line).ok()
    };
    let text = describe_chunk_plan_text(&plan, &line_of);
    let summary = text.lines().next().unwrap_or_default().to_string();
    let inputs = match &plan.setup {
        ChunkSetup::FilteredInputs(inputs) => inputs
            .inputs
            .iter()
            .map(|input| {
                let place = locator.locate(node, &input.read_at);
                ChunkPlanInputView {
                    name: input.name.clone(),
                    detail: describe_chunk_read(input),
                    uri: file_uri(&place.file),
                    range: to_text_range(range_of_place(locator, &place)),
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    let checked = match &plan.setup {
        ChunkSetup::FilteredInputs(_) => {
            describe_chunk_pick_checked(&plan, &line_of).unwrap_or_default()
        }
        ChunkSetup::SplitResult { .. } => {
            text.lines().nth(2).unwrap_or_default().trim().to_string()
        }
        ChunkSetup::NotChunked(_) => String::new(),
    };
    ChunkPlanView {
        model: plan.model.clone(),
        not_chunked: matches!(plan.setup, ChunkSetup::NotChunked(_))
            .then(|| summary.clone()),
        summary,
        lens: describe_chunk_lens(&plan).unwrap_or_default(),
        pick_title: describe_chunk_pick(&plan)
            .map(|(title, _)| title)
            .unwrap_or_default(),
        checked,
        inputs,
    }
}

fn to_text_range(range: Range) -> crate::protocol::TextRange {
    let position = |at: Position| crate::protocol::TextPosition {
        line: at.line,
        character: at.character,
    };
    crate::protocol::TextRange {
        start: position(range.start),
        end: position(range.end),
    }
}

/// The lens on line 1 of a model rebuilt in chunks.
pub fn prepare_chunk_lens(
    plan: &ChunkPlanView,
    uri: &str,
) -> Option<lsp_types::CodeLens> {
    if plan.lens.is_empty() {
        return None;
    }
    Some(lsp_types::CodeLens {
        range: Range::new(Position::new(0, 0), Position::new(0, 0)),
        command: Some(Command {
            title: plan.lens.clone(),
            command: command::SHOW_CHUNK_PLAN.to_string(),
            arguments: Some(vec![serde_json::Value::String(uri.to_string())]),
        }),
        data: None,
    })
}

/// One action per finding among the diagnostics: open its rule's explanation.
pub fn prepare_explain_actions(
    diagnostics: &[Diagnostic],
    rules: Option<&RulesInForce>,
) -> Vec<CodeActionOrCommand> {
    find_rules_of(diagnostics, rules)
        .map(|(diagnostic, id, title)| {
            prepare_rule_action(diagnostic, title, command::EXPLAIN_RULE, vec![&id])
        })
        .collect()
}

/// Two actions per rule found, the last of the light bulb: turn the rule off for the
/// project (its file, `project_file` as it is read, `dbt_s2.yml` when there is none) or
/// in the workspace's settings. Findings of one rule give one pair. The command is
/// given the file that has the findings, so it is the project of that file that is
/// changed.
pub fn prepare_turn_off_actions(
    diagnostics: &[Diagnostic],
    uri: &str,
    project_file: &str,
    rules: Option<&RulesInForce>,
) -> Vec<CodeActionOrCommand> {
    let mut actions = Vec::new();
    let mut offered = BTreeSet::new();
    for (diagnostic, id, _) in find_rules_of(diagnostics, rules) {
        if !offered.insert(id.clone()) {
            continue;
        }
        let places = [
            (
                format!("Turn off {id} for this project ({project_file})"),
                "projectFile",
            ),
            (
                format!("Turn off {id} in this workspace's settings"),
                "workspace",
            ),
        ];
        for (title, place) in places {
            actions.push(prepare_rule_action(
                diagnostic,
                title,
                command::TURN_OFF_RULE,
                vec![&id, place, uri],
            ));
        }
    }
    actions
}

/// The findings of a rule among the diagnostics, with the rule's id and the title of its
/// explanation: a check, a built-in style rule, or a rule the project defines (a code
/// that is the name of no rule of the rules in force, like `style-file`, is none).
fn find_rules_of<'a>(
    diagnostics: &'a [Diagnostic],
    rules: Option<&'a RulesInForce>,
) -> impl Iterator<Item = (&'a Diagnostic, String, String)> {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.source.as_deref() == Some(SOURCE))
        .filter_map(move |diagnostic| {
            let NumberOrString::String(code) = diagnostic.code.as_ref()? else {
                return None;
            };
            match Rule::ALL.into_iter().find(|rule| rule.id() == code) {
                Some(rule) => Some((
                    diagnostic,
                    rule.id().to_string(),
                    describe_explain_action(rule),
                )),
                None => {
                    let rule = StyleRuleRef::parse(code)?;
                    if let StyleRuleRef::Custom(id) = &rule {
                        rules?.custom_rule(id)?;
                    }
                    Some((
                        diagnostic,
                        rule.id().to_string(),
                        rule.describe_explain_action(),
                    ))
                }
            }
        })
}

fn prepare_rule_action(
    diagnostic: &Diagnostic,
    title: String,
    command_name: &str,
    arguments: Vec<&str>,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title: title.clone(),
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic.clone()]),
        command: Some(Command {
            title,
            command: command_name.to_string(),
            arguments: Some(
                arguments
                    .into_iter()
                    .map(|argument| serde_json::Value::String(argument.to_string()))
                    .collect(),
            ),
        }),
        ..CodeAction::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding_of(rule: &str, line: u32) -> Diagnostic {
        Diagnostic {
            range: Range::new(Position::new(line, 0), Position::new(line, 3)),
            code: Some(NumberOrString::String(rule.to_string())),
            source: Some(SOURCE.to_string()),
            message: "found".to_string(),
            ..Diagnostic::default()
        }
    }

    fn titles_and_arguments(actions: &[CodeActionOrCommand]) -> Vec<(String, String)> {
        actions
            .iter()
            .map(|action| match action {
                CodeActionOrCommand::CodeAction(found) => {
                    let command = found.command.as_ref().unwrap();
                    (
                        found.title.clone(),
                        serde_json::to_string(&command.arguments).unwrap(),
                    )
                }
                CodeActionOrCommand::Command(found) => {
                    (found.title.clone(), String::new())
                }
            })
            .collect()
    }

    #[test]
    fn two_findings_of_one_rule_offer_turning_it_off_once_for_the_file_they_are_in() {
        let rule = Rule::ALL[0].id();
        let findings = [finding_of(rule, 1), finding_of(rule, 5)];
        let actions = prepare_turn_off_actions(
            &findings,
            "file:///shop/models/a.sql",
            "dbt_s2.yml",
            None,
        );
        assert_eq!(
            titles_and_arguments(&actions),
            [
                (
                    format!("Turn off {rule} for this project (dbt_s2.yml)"),
                    format!(r#"["{rule}","projectFile","file:///shop/models/a.sql"]"#)
                ),
                (
                    format!("Turn off {rule} in this workspace's settings"),
                    format!(r#"["{rule}","workspace","file:///shop/models/a.sql"]"#)
                ),
            ]
        );
    }
}
