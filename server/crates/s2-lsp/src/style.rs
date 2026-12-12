//! The house style in the editor: the rules in force, the findings of an open model as
//! diagnostics, and the lens.

use lsp_types::{
    CodeLens, Command, Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range,
};
use s2_catalog::ConversionLevel;
use s2_refactor::{
    Connectivity, ProjectFileProblem, RulesInForce, ShownAs, StyleFinding,
    StyleOptions, StyleRuleRef,
};
use s2_sql::SqlText;

use crate::analysis::range_of;
use crate::protocol::{TextRange, command};

const SOURCE: &str = "dbt S2";

/// The code of a problem in `dbt_s2.yml`.
pub const PROJECT_FILE_CODE: &str = "style-file";

/// What the style rules read: the rules in force, and whether this editor shows the
/// findings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleState {
    pub rules: RulesInForce,
    /// `dbtS2.style.enabled`: the findings and the lens.
    pub enabled: bool,
    /// How the warehouse converts values, as the kept warehouse columns say.
    pub conversion_level: Option<ConversionLevel>,
}

impl Default for StyleState {
    fn default() -> StyleState {
        StyleState {
            rules: RulesInForce::built_in(),
            enabled: true,
            conversion_level: None,
        }
    }
}

impl StyleState {
    pub fn options(&self, connectivity: Connectivity) -> StyleOptions<'_> {
        StyleOptions {
            rules: &self.rules,
            connectivity,
            conversion_level: self.conversion_level,
        }
    }
}

/// The rules the worker read last, for *Show Rules*, *Explain Rule* and *Create
/// dbt_s2.yml* on the main thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesShown {
    pub in_force: RulesInForce,
    /// What the texts call the project.
    pub project: String,
    /// What someone set that a more specific place overrules, since the rules were read
    /// before: told to the client once, and not kept.
    pub changes_nothing: Vec<String>,
}

fn to_lsp_range(range: TextRange) -> Range {
    Range::new(
        Position::new(range.start.line, range.start.character),
        Position::new(range.end.line, range.end.character),
    )
}

/// A finding as a diagnostic: a hint where the style changes, information where the
/// author decides.
pub fn describe_style_findings(
    findings: &[StyleFinding],
    text: &SqlText,
) -> Vec<Diagnostic> {
    findings
        .iter()
        .map(|finding| Diagnostic {
            range: to_lsp_range(range_of(text, finding.span)),
            severity: Some(match finding.shown_as {
                ShownAs::Information => DiagnosticSeverity::INFORMATION,
                ShownAs::Hint => DiagnosticSeverity::HINT,
            }),
            code: Some(NumberOrString::String(finding.rule.id().to_string())),
            source: Some(SOURCE.to_string()),
            message: finding.message.clone(),
            ..Diagnostic::default()
        })
        .collect()
}

/// The problems of `dbt_s2.yml` as diagnostics in that file.
pub fn describe_project_file_problems(
    problems: &[ProjectFileProblem],
    text: &SqlText,
) -> Vec<Diagnostic> {
    problems
        .iter()
        .map(|problem| Diagnostic {
            range: to_lsp_range(range_of(text, problem.span)),
            severity: Some(DiagnosticSeverity::WARNING),
            code: Some(NumberOrString::String(PROJECT_FILE_CODE.to_string())),
            source: Some(SOURCE.to_string()),
            message: problem.message.clone(),
            ..Diagnostic::default()
        })
        .collect()
}

/// The lens above the first line of a model with something to change in its style.
pub fn prepare_style_lens(changes: usize, uri: &str) -> Option<CodeLens> {
    if changes == 0 {
        return None;
    }
    Some(CodeLens {
        range: Range::new(Position::new(0, 0), Position::new(0, 0)),
        command: Some(Command {
            title: s2_refactor::describe_style_lens(changes),
            command: command::REFACTOR_FILE.to_string(),
            arguments: Some(vec![serde_json::Value::String(uri.to_string())]),
        }),
        data: None,
    })
}

/// The style rule a diagnostic of the style rules is about.
pub fn find_style_rule(diagnostic: &Diagnostic) -> Option<StyleRuleRef> {
    if diagnostic.source.as_deref() != Some(SOURCE) {
        return None;
    }
    match diagnostic.code.as_ref()? {
        NumberOrString::String(code) => StyleRuleRef::parse(code),
        NumberOrString::Number(_) => None,
    }
}
