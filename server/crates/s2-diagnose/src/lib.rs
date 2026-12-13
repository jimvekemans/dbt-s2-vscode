//! The problems a user reads while typing: syntax, names of columns and tables, and
//! models and sources read without `ref()` and `source()` (pure: text and what the
//! project knows in, problems out).

mod forms;
mod functions;
mod messages;
mod names;

#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};

use s2_catalog::{DatabaseName, RelationKey, SchemaLookup};
use s2_draft::JinjaProblem;
use s2_lineage::{LineageContext, QueryLineage, trace_query};
use s2_sql::{SqlText, Statement, StatementOutcome, SyntaxProblem, TextSpan};

pub use s2_draft::Severity;
pub use s2_sql::TextFix as Fix;

pub use messages::SQL_WAITS_FOR_JINJA;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProblemCode {
    SqlSyntax,
    UnknownColumn,
    AmbiguousColumn,
    UnknownTable,
    NotARef,
    NotASource,
    Jinja,
    UnsupportedFunction,
    ArgumentCount,
    UnsupportedSyntax,
}

impl ProblemCode {
    pub const ALL: [ProblemCode; 10] = [
        ProblemCode::SqlSyntax,
        ProblemCode::UnknownColumn,
        ProblemCode::AmbiguousColumn,
        ProblemCode::UnknownTable,
        ProblemCode::NotARef,
        ProblemCode::NotASource,
        ProblemCode::Jinja,
        ProblemCode::UnsupportedFunction,
        ProblemCode::ArgumentCount,
        ProblemCode::UnsupportedSyntax,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ProblemCode::SqlSyntax => "sql-syntax",
            ProblemCode::UnknownColumn => "unknown-column",
            ProblemCode::AmbiguousColumn => "ambiguous-column",
            ProblemCode::UnknownTable => "unknown-table",
            ProblemCode::NotARef => "not-a-ref",
            ProblemCode::NotASource => "not-a-source",
            ProblemCode::Jinja => "jinja",
            ProblemCode::UnsupportedFunction => "unsupported-function",
            ProblemCode::ArgumentCount => "argument-count",
            ProblemCode::UnsupportedSyntax => "unsupported-syntax",
        }
    }

    /// The usual severity; an unknown table with nothing near is a hint.
    pub fn severity(self) -> Severity {
        match self {
            ProblemCode::SqlSyntax
            | ProblemCode::Jinja
            | ProblemCode::UnsupportedFunction
            | ProblemCode::ArgumentCount
            | ProblemCode::UnsupportedSyntax => Severity::Error,
            _ => Severity::Warning,
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            ProblemCode::SqlSyntax => "the statement cannot be read",
            ProblemCode::UnknownColumn => "a column none of the inputs has",
            ProblemCode::AmbiguousColumn => "a column more than one input has",
            ProblemCode::UnknownTable => {
                "a name after FROM or JOIN that is no CTE, model or source"
            }
            ProblemCode::NotARef => {
                "a model read by its table name instead of through ref()"
            }
            ProblemCode::NotASource => {
                "a source table read by its table name instead of through source()"
            }
            ProblemCode::Jinja => "a Jinja tag that is not complete or does not render",
            ProblemCode::UnsupportedFunction => {
                "a function SingleStore refuses in a query"
            }
            ProblemCode::ArgumentCount => {
                "a function called with a number of arguments it never takes"
            }
            ProblemCode::UnsupportedSyntax => "a form of SQL that SingleStore refuses",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedPlace {
    pub at: TextSpan,
    pub message: String,
}

/// Positions are spans of the text that was analysed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub code: ProblemCode,
    pub severity: Severity,
    pub message: String,
    pub at: TextSpan,
    pub related: Vec<RelatedPlace>,
    pub fixes: Vec<Fix>,
}

/// A model of the project, by its dbt name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownModel {
    pub name: String,
    pub relation: RelationKey,
}

/// A source table, by its dbt names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownSource {
    pub source: String,
    pub table: String,
    pub relation: RelationKey,
}

/// What the text is: a model is built by dbt, a scratch file is only run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextKind {
    Model { relation: RelationKey },
    Scratch,
}

/// What the project knows, and which parts of the text Jinja produced.
pub struct World<'w> {
    /// The catalog: which relations exist, and which have all their columns known.
    pub schemas: &'w dyn SchemaLookup,
    /// For one-part names: the model's database.
    pub default_database: DatabaseName,
    pub kind: TextKind,
    pub models: &'w [KnownModel],
    pub sources: &'w [KnownSource],
    /// Spans of the text that Jinja produced: a filled-in `ref()`, a macro's SQL.
    /// Every other name was written by hand.
    pub produced_by_jinja: &'w [TextSpan],
}

impl World<'_> {
    pub(crate) fn is_produced(&self, at: TextSpan) -> bool {
        self.produced_by_jinja
            .iter()
            .any(|produced| produced.start <= at.start && at.end <= produced.end)
    }

    pub(crate) fn model_relation(&self) -> Option<&RelationKey> {
        match &self.kind {
            TextKind::Model { relation } => Some(relation),
            TextKind::Scratch => None,
        }
    }
}

/// One problem per broken statement, then the name problems of every parsed query.
pub fn gather_problems(
    text: &SqlText,
    statements: &[StatementOutcome],
    world: &World,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    for outcome in statements {
        match outcome {
            StatementOutcome::Broken { problem, .. } => {
                problems.push(convert_syntax_problem(problem))
            }
            StatementOutcome::Parsed { statement, span } => {
                if let Statement::Query(query) = statement.as_ref()
                    && let Some(lineage) = trace_safely(text, query, world)
                {
                    problems.extend(names::check_names(text, &lineage, world));
                }
                if let Statement::Query(query) = statement.as_ref() {
                    problems.extend(functions::check_functions(text, query, world));
                }
                problems.extend(forms::check_forms(text, statement, *span, world));
            }
        }
    }
    problems.sort_by_key(|problem| (problem.at.start, problem.at.end));
    problems
}

/// A query the resolver cannot trace says nothing.
fn trace_safely(
    text: &SqlText,
    query: &s2_sql::Query,
    world: &World,
) -> Option<QueryLineage> {
    let context = LineageContext {
        schemas: world.schemas,
        default_database: world.default_database.clone(),
        model: world.model_relation().cloned(),
        injected_models: &[],
    };
    catch_unwind(AssertUnwindSafe(|| trace_query(query, text, &context))).ok()
}

/// The forms SingleStore refuses (`ilike`, `qualify`, …) in the text of a render that
/// Jinja wrote, which [`gather_problems`] leaves out: a macro's SQL, a tag's text. For
/// the SQL a model renders to; where Jinja is only a placeholder, nothing is known.
pub fn gather_forms_written_by_jinja(
    statements: &[StatementOutcome],
    text: &SqlText,
    world: &World,
) -> Vec<Problem> {
    let mut problems: Vec<Problem> = statements
        .iter()
        .filter_map(|outcome| match outcome {
            StatementOutcome::Parsed { statement, span } => Some(
                forms::check_forms_written_by_jinja(text, statement, *span, world),
            ),
            StatementOutcome::Broken { .. } => None,
        })
        .flatten()
        .collect();
    problems.sort_by_key(|problem| (problem.at.start, problem.at.end));
    problems
}

pub fn convert_syntax_problem(problem: &SyntaxProblem) -> Problem {
    Problem {
        code: ProblemCode::SqlSyntax,
        severity: Severity::Error,
        message: problem.message.clone(),
        at: problem.at,
        related: problem
            .related
            .iter()
            .map(|(at, message)| RelatedPlace {
                at: *at,
                message: message.clone(),
            })
            .collect(),
        fixes: problem.fix.iter().cloned().collect(),
    }
}

/// Positions stay those of the template the Jinja was read from.
pub fn convert_jinja_problems(problems: &[JinjaProblem]) -> Vec<Problem> {
    problems
        .iter()
        .map(|problem| Problem {
            code: ProblemCode::Jinja,
            severity: problem.severity,
            message: problem.message.clone(),
            at: problem.at,
            related: Vec::new(),
            fixes: problem.fix.iter().cloned().collect(),
        })
        .collect()
}
