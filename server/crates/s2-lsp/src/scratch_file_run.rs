//! A selection or a whole scratch file as the statements of one run: which they are, where
//! they sit in the file, why a run is refused before the first is sent, and the run itself.

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::Sender;
use s2_draft::ProjectNames;
use s2_sql::{SqlText, Utf16Position};
use s2_warehouse::QueryLimits;
use thiserror::Error;

use crate::errors::LiveError;
use crate::kept_rows::KeptSlot;
use crate::locks::lock;
use crate::preview::{
    ConnectionSlot, Keeping, LiveConnection, RunOn, ScratchRunJob, SizeLimit,
    StatementStep, refuse_scratch_statement, run_scratch,
};
use crate::protocol::{
    PlannedStatement, PreviewOutcome, PreviewResult, ScratchRunEnd, ScratchRunEnded,
    ScratchRunProgress, ScratchRunStep, TextPosition, TextRange,
};
use crate::run_target::RunTargets;
use crate::scratch_run::{
    NoStatement, ScratchStatement, find_named_statement, read_scratch_statements,
};
use crate::worker::WorkerEvent;

/// One run takes at most this many statements.
pub const MAX_STATEMENTS: usize = 100;
/// One run keeps at most this many bytes of results.
pub const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;
const EXCERPT_CHARS: usize = 80;

/// What a run runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    File,
    Selection,
}

/// A part of the file that is cut into statements on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    /// Where the part starts in the file.
    pub origin: Utf16Position,
}

impl Segment {
    pub fn locate_in_file(&self, at: Utf16Position) -> Utf16Position {
        match at.line {
            0 => Utf16Position {
                line: self.origin.line,
                character: self.origin.character + at.character,
            },
            line => Utf16Position {
                line: self.origin.line + line,
                character: at.character,
            },
        }
    }

    pub fn locate_in_part(&self, at: Utf16Position) -> Utf16Position {
        match at.line == self.origin.line {
            true => Utf16Position {
                line: 0,
                character: at.character - self.origin.character,
            },
            false => Utf16Position {
                line: at.line - self.origin.line,
                character: at.character,
            },
        }
    }
}

/// A statement of the run, in the file's positions, and the part it was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStatement {
    pub statement: ScratchStatement,
    pub segment: usize,
}

impl RunStatement {
    /// `source` is the text of the part the statement was read from.
    pub fn describe_plan(&self, part: &Segment, source: &SqlText) -> PlannedStatement {
        let start = part.locate_in_part(self.statement.position);
        let end = part.locate_in_part(self.statement.end);
        let written = match (
            source.byte_offset_of_utf16(start),
            source.byte_offset_of_utf16(end),
        ) {
            (Some(start), Some(end)) => source.as_str().get(start..end).unwrap_or(""),
            _ => "",
        };
        PlannedStatement {
            range: TextRange {
                start: describe_position(self.statement.position),
                end: describe_position(self.statement.end),
            },
            excerpt: cut_excerpt(written),
        }
    }
}

fn describe_position(at: Utf16Position) -> TextPosition {
    TextPosition {
        line: at.line,
        character: at.character,
    }
}

/// The first line, cut at 80 characters; `…` when it is cut or the statement goes on.
fn cut_excerpt(statement: &str) -> String {
    let (first, more) = match statement.split_once('\n') {
        Some((first, rest)) => (first.trim_end(), !rest.trim().is_empty()),
        None => (statement.trim_end(), false),
    };
    let kept: String = first.chars().take(EXCERPT_CHARS).collect();
    let cut = first.chars().count() > EXCERPT_CHARS;
    match cut || more {
        true => format!("{kept}…"),
        false => kept,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPlan {
    pub scope: Scope,
    pub segments: Vec<Segment>,
    pub statements: Vec<RunStatement>,
}

/// Why nothing runs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RunRefusal {
    #[error("There is no SQL statement in this file.")]
    NoneInFile,
    #[error("There is no SQL statement in the selection.")]
    NoneInSelection,
    #[error("The selection could not be read. Select again and press Shift+Enter.")]
    SelectionUnreadable,
    #[error(
        "Not run: a Jinja tag in this file is not closed. Close it, then run the \
         statement."
    )]
    TagOpenInFile,
    #[error(
        "Not run: a Jinja tag in the selection is not closed. Close it, then run the \
         statements."
    )]
    TagOpenInSelection,
    #[error(
        "{subject} has {count} statements; one run takes at most {MAX_STATEMENTS}. \
         Select the part to run."
    )]
    TooMany { subject: String, count: usize },
}

/// The statements of the selections, each cut on its own, in file order; with nothing
/// selected, those of the whole file.
pub fn plan_run(
    text: &str,
    file: &str,
    selections: &[TextRange],
    names: &ProjectNames,
) -> Result<RunPlan, RunRefusal> {
    let (scope, segments) = cut_segments(text, selections)?;
    let mut statements = Vec::new();
    for (index, part) in segments.iter().enumerate() {
        let read = read_scratch_statements(&part.text, names);
        let found = read.map_err(|reason| refuse_to_read(scope, reason))?;
        statements.extend(found.into_iter().map(|mut statement| {
            statement.position = part.locate_in_file(statement.position);
            statement.end = part.locate_in_file(statement.end);
            RunStatement {
                statement,
                segment: index,
            }
        }));
    }
    if statements.len() > MAX_STATEMENTS {
        let subject = match scope {
            Scope::File => file.to_string(),
            Scope::Selection => "The selection".to_string(),
        };
        return Err(RunRefusal::TooMany {
            subject,
            count: statements.len(),
        });
    }
    if statements.is_empty() {
        return Err(match scope {
            Scope::File => RunRefusal::NoneInFile,
            Scope::Selection => RunRefusal::NoneInSelection,
        });
    }
    Ok(RunPlan {
        scope,
        segments,
        statements,
    })
}

fn refuse_to_read(scope: Scope, reason: NoStatement) -> RunRefusal {
    match (scope, reason) {
        (Scope::File, NoStatement::JinjaOpen) => RunRefusal::TagOpenInFile,
        (Scope::Selection, NoStatement::JinjaOpen) => RunRefusal::TagOpenInSelection,
        (Scope::File, NoStatement::Empty) => RunRefusal::NoneInFile,
        (Scope::Selection, NoStatement::Empty) => RunRefusal::NoneInSelection,
    }
}

/// Each selection with more than white space in it, in file order, overlaps merged; the
/// file as one part when nothing is selected.
fn cut_segments(
    text: &str,
    selections: &[TextRange],
) -> Result<(Scope, Vec<Segment>), RunRefusal> {
    let source = SqlText::new(text);
    let spans = read_selected_spans(&source, selections)?;
    if spans.is_empty() {
        let whole = Segment {
            text: text.to_string(),
            origin: Utf16Position {
                line: 0,
                character: 0,
            },
        };
        return Ok((Scope::File, vec![whole]));
    }
    let segments: Vec<Segment> = merge_overlaps(spans)
        .into_iter()
        .filter(|(start, end)| !text[*start..*end].trim().is_empty())
        .map(|(start, end)| Segment {
            text: text[start..end].to_string(),
            origin: source.utf16_position(start),
        })
        .collect();
    match segments.is_empty() {
        true => Err(RunRefusal::NoneInSelection),
        false => Ok((Scope::Selection, segments)),
    }
}

/// The byte spans of the selections that select something; a caret selects nothing. A
/// selection the text does not hold refuses the run, so that it never falls back to the
/// whole file.
fn read_selected_spans(
    source: &SqlText,
    selections: &[TextRange],
) -> Result<Vec<(usize, usize)>, RunRefusal> {
    let offset_of = |at: TextPosition| {
        source.byte_offset_of_utf16(Utf16Position {
            line: at.line,
            character: at.character,
        })
    };
    let mut spans = Vec::new();
    for range in selections {
        let (Some(start), Some(end)) = (offset_of(range.start), offset_of(range.end))
        else {
            return Err(RunRefusal::SelectionUnreadable);
        };
        match start.cmp(&end) {
            Ordering::Less => spans.push((start, end)),
            Ordering::Equal => {}
            Ordering::Greater => return Err(RunRefusal::SelectionUnreadable),
        }
    }
    Ok(spans)
}

fn merge_overlaps(mut spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// What a run reaches out to: the connections, the rows it keeps, the client.
pub(crate) struct RunContext<'a> {
    pub connection: &'a ConnectionSlot,
    pub kept: &'a KeptSlot,
    pub run_targets: &'a RunTargets,
    pub events: &'a Sender<WorkerEvent>,
}

/// Why the statements after one do not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Halt {
    Cancelled,
    ConnectionLost,
    SizeLimit,
}

impl Halt {
    fn ends(self) -> ScratchRunEnded {
        match self {
            Halt::Cancelled => ScratchRunEnded::Cancelled,
            Halt::ConnectionLost => ScratchRunEnded::ConnectionLost,
            Halt::SizeLimit => ScratchRunEnded::SizeLimit,
        }
    }

    /// `number` is the 1-based number of the statement the run stopped at.
    fn describe(self, number: usize) -> String {
        match self {
            Halt::Cancelled => {
                format!("Not run: the run was cancelled at statement {number}.")
            }
            Halt::ConnectionLost => {
                format!("Not run: the connection was lost at statement {number}.")
            }
            Halt::SizeLimit => {
                "Not run: this run already holds 64 MiB of results.".to_string()
            }
        }
    }
}

/// The connection every statement of the run is sent on, and the names of another
/// target's models when it is not the editor's.
struct Route {
    live: Arc<LiveConnection>,
    names: Option<ProjectNames>,
}

fn find_route(job: &ScratchRunJob, cx: &RunContext) -> Result<Route, LiveError> {
    let editor = lock(cx.connection).clone().ok_or(LiveError::Offline)?;
    match &job.run_on {
        RunOn::Editor { .. } => Ok(Route {
            live: editor,
            names: None,
        }),
        RunOn::Elsewhere(other) => {
            let (live, names) = cx.run_targets.prepare_connection(&job.token, other)?;
            Ok(Route {
                live,
                names: Some(names),
            })
        }
    }
}

/// Sends the statements one after another, telling each as it starts and ends. The
/// answer says how the run ended; a failure before the first statement is an error.
pub(crate) fn run_statements(
    job: &ScratchRunJob,
    cx: &RunContext,
) -> Result<ScratchRunEnd, LiveError> {
    let started = Instant::now();
    tell_plan(job, cx);
    lock(cx.kept).forget_query(&job.seat.token);
    let ended = match find_route(job, cx) {
        Ok(route) => run_along(job, cx, &route),
        Err(_) if job.token.is_cancelled() => {
            tell_not_run(job, cx, 0, Halt::Cancelled, 1);
            ScratchRunEnded::Cancelled
        }
        Err(error) => return Err(error),
    };
    let elapsed = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    Ok(ScratchRunEnd {
        ended,
        elapsed_ms: elapsed,
    })
}

/// Until a statement ends the run: cancelled, the connection lost, or the results the
/// run keeps at their size.
fn run_along(job: &ScratchRunJob, cx: &RunContext, route: &Route) -> ScratchRunEnded {
    for index in 0..job.plan.statements.len() {
        let held = lock(cx.kept).held_bytes(&job.seat.token);
        let halt = match job.token.is_cancelled() {
            true => Some(Halt::Cancelled),
            false if held >= MAX_KEPT_BYTES => Some(Halt::SizeLimit),
            false => None,
        };
        if let Some(halt) = halt {
            tell_not_run(job, cx, index, halt, index + 1);
            return halt.ends();
        }
        tell(
            job,
            cx,
            ScratchRunStep::Running {
                index: index as u32,
            },
        );
        let result = send_one(job, cx, route, index, held);
        let halt = match result.outcome {
            PreviewOutcome::Cancelled => Some(Halt::Cancelled),
            PreviewOutcome::ConnectionLost => Some(Halt::ConnectionLost),
            _ => None,
        };
        tell(
            job,
            cx,
            ScratchRunStep::Done {
                index: index as u32,
                result: Box::new(result),
            },
        );
        if let Some(halt) = halt {
            tell_not_run(job, cx, index + 1, halt, index + 1);
            return halt.ends();
        }
    }
    ScratchRunEnded::Finished
}

fn tell(job: &ScratchRunJob, cx: &RunContext, step: ScratchRunStep) {
    let progress = ScratchRunProgress {
        progress_token: job.progress_token.clone(),
        step,
    };
    let _ = cx.events.send(WorkerEvent::ScratchProgress(progress));
}

fn tell_plan(job: &ScratchRunJob, cx: &RunContext) {
    let segments = &job.plan.segments;
    let sources: Vec<SqlText> = segments
        .iter()
        .map(|part| SqlText::new(&part.text))
        .collect();
    let statements = job
        .plan
        .statements
        .iter()
        .map(|run| run.describe_plan(&segments[run.segment], &sources[run.segment]))
        .collect();
    let plan = ScratchRunStep::Planned {
        file: job.name.clone(),
        target: job.run_on.target().to_string(),
        statements,
    };
    tell(job, cx, plan);
}

/// The step of the statement with this index, which reads rows up to `max_bytes`.
fn prepare_step<'a>(
    job: &'a ScratchRunJob,
    statement: &'a ScratchStatement,
    index: usize,
    max_bytes: usize,
) -> StatementStep<'a> {
    StatementStep {
        name: &job.name,
        target: job.run_on.target(),
        result_id: job.first_result_id + index as u32,
        statement,
        row_limit: job.row_limit,
        max_bytes,
        // Below a statement's own limit, what stops its rows is what is left of the run's.
        size_limit: match max_bytes < QueryLimits::preview().max_bytes {
            true => SizeLimit::Run,
            false => SizeLimit::Own,
        },
        keeping: Keeping::WithRun,
        token: &job.token,
        seat: &job.seat,
    }
}

/// The statements from index `from` on do not run, and say why; `stopped_at` is the
/// 1-based number of the statement the run stopped at.
fn tell_not_run(
    job: &ScratchRunJob,
    cx: &RunContext,
    from: usize,
    halt: Halt,
    stopped_at: usize,
) {
    for (index, run) in job.plan.statements.iter().enumerate().skip(from) {
        let step = prepare_step(job, &run.statement, index, 0);
        let mut result = step.describe_not_run(halt.describe(stopped_at));
        result.sql = None;
        tell(
            job,
            cx,
            ScratchRunStep::Done {
                index: index as u32,
                result: Box::new(result),
            },
        );
    }
}

/// One statement: refused by the guard, or sent. Never an error: what went wrong is
/// the statement's result.
fn send_one(
    job: &ScratchRunJob,
    cx: &RunContext,
    route: &Route,
    index: usize,
    held: usize,
) -> PreviewResult {
    let planned = &job.plan.statements[index];
    let as_asked = &planned.statement;
    let named = match &route.names {
        None => as_asked.clone(),
        Some(names) => {
            let part = &job.plan.segments[planned.segment];
            let at = part.locate_in_part(as_asked.position);
            match find_named_statement(&part.text, at, names) {
                Ok(statement) => ScratchStatement {
                    position: as_asked.position,
                    end: as_asked.end,
                    ..statement
                },
                Err(none) => {
                    let step = prepare_step(job, as_asked, index, 0);
                    return step.describe_not_sent(none.describe().to_string());
                }
            }
        }
    };
    let left = MAX_KEPT_BYTES.saturating_sub(held);
    let max_bytes = left.min(QueryLimits::preview().max_bytes);
    let step = prepare_step(job, &named, index, max_bytes);
    if let Some(refused) = refuse_scratch_statement(&step) {
        return refused;
    }
    run_scratch(&step, &route.live, cx.kept)
        .unwrap_or_else(|error| step.describe_not_sent(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(from: (u32, u32), to: (u32, u32)) -> TextRange {
        TextRange {
            start: TextPosition {
                line: from.0,
                character: from.1,
            },
            end: TextPosition {
                line: to.0,
                character: to.1,
            },
        }
    }

    fn plan(text: &str, selections: &[TextRange]) -> Result<RunPlan, RunRefusal> {
        plan_run(text, "checks.sql", selections, &ProjectNames::default())
    }

    fn sent(plan: &RunPlan) -> Vec<&str> {
        plan.statements
            .iter()
            .map(|run| run.statement.sql.as_str())
            .collect()
    }

    #[test]
    fn a_file_is_cut_where_the_cursor_run_cuts_it() {
        let text = "select 1;\n-- a comment\nselect 'a;b' as x;\n\n-- only a comment\n";
        let run = plan(text, &[]).unwrap();
        assert_eq!(run.scope, Scope::File);
        assert_eq!(sent(&run), ["select 1", "select 'a;b' as x"]);
        let at = |run: &RunStatement| (run.statement.position, run.statement.end);
        let at_utf16 = |line, character| Utf16Position { line, character };
        assert_eq!(
            at(&run.statements[1]),
            (at_utf16(2, 0), at_utf16(2, 17)),
            "from its first word to its last"
        );
    }

    #[test]
    fn a_selection_is_exactly_its_text() {
        let text = "select 1;\nselect 2;\nselect 3 from t where a = 1;\n";
        let second = plan(text, &[range((1, 0), (1, 9))]).unwrap();
        assert_eq!(second.scope, Scope::Selection);
        assert_eq!(sent(&second), ["select 2"]);
        assert_eq!(second.statements[0].statement.position.line, 1);
        let piece = plan(text, &[range((2, 0), (2, 15))]).unwrap();
        assert_eq!(sent(&piece), ["select 3 from t"], "not the whole statement");
        assert_eq!(
            piece.statements[0].statement.end,
            Utf16Position {
                line: 2,
                character: 15
            }
        );
    }

    #[test]
    fn several_selections_run_each_in_file_order_and_never_twice() {
        let text = "select 1;\nselect 2;\nselect 3;\n";
        let later_first = [range((2, 0), (2, 8)), range((0, 0), (0, 8))];
        assert_eq!(
            sent(&plan(text, &later_first).unwrap()),
            ["select 1", "select 3"]
        );
        let overlapping = [range((0, 0), (1, 5)), range((1, 0), (1, 8))];
        assert_eq!(
            sent(&plan(text, &overlapping).unwrap()),
            ["select 1", "select 2"]
        );
        // The gap between two selections is no text: they do not join into one.
        let apart = [range((0, 0), (0, 6)), range((1, 7), (1, 8))];
        assert_eq!(
            sent(
                &plan(
                    "select 1 + 2",
                    &[range((0, 0), (0, 6)), range((0, 9), (0, 12))]
                )
                .unwrap()
            ),
            ["select", "+ 2"]
        );
        assert_eq!(sent(&plan(text, &apart).unwrap()), ["select", "2"]);
    }

    #[test]
    fn a_selection_of_white_space_only_runs_nothing() {
        let text = "select 1;\n\n\nselect 2;\n";
        let blank = plan(text, &[range((1, 0), (2, 0))]);
        assert_eq!(blank.unwrap_err(), RunRefusal::NoneInSelection);
        // Only a caret, nothing selected: the whole file.
        let caret_only = plan(text, &[range((0, 3), (0, 3))]).unwrap();
        assert_eq!(caret_only.scope, Scope::File);
        assert_eq!(sent(&caret_only), ["select 1", "select 2"]);
        // A blank selection beside one that holds a statement: that statement.
        let beside = [range((1, 0), (2, 0)), range((3, 0), (3, 8))];
        assert_eq!(sent(&plan(text, &beside).unwrap()), ["select 2"]);
    }

    #[test]
    fn a_selection_that_cannot_be_read_does_not_run_the_file() {
        let text = "select 1;\nselect 2;\n";
        let run = plan(text, &[range((0, 0), (0, 400))]);
        assert_ne!(run.map(|r| r.scope), Ok(Scope::File));
        let past_the_line = plan(text, &[range((0, 0), (0, 400))]);
        assert_eq!(past_the_line.unwrap_err(), RunRefusal::SelectionUnreadable);
        // One that cannot be read among ones that can: nothing runs.
        let mixed = [range((0, 0), (0, 8)), range((7, 0), (7, 3))];
        assert_eq!(
            plan(text, &mixed).unwrap_err(),
            RunRefusal::SelectionUnreadable
        );
        assert_eq!(
            RunRefusal::SelectionUnreadable.to_string(),
            "The selection could not be read. Select again and press Shift+Enter."
        );
    }

    #[test]
    fn a_selection_in_the_middle_of_a_surrogate_pair_does_not_run_the_file() {
        let text = "select '😀';\nselect 2;\n";
        let run = plan(text, &[range((0, 9), (0, 10))]);
        assert_ne!(run.map(|r| r.scope), Ok(Scope::File));
        let inside = plan(text, &[range((0, 9), (0, 10))]);
        assert_eq!(inside.unwrap_err(), RunRefusal::SelectionUnreadable);
    }

    #[test]
    fn a_selection_without_a_statement_is_refused_in_its_words() {
        let text = "select 1;\n-- nothing to run\n";
        let refusal = plan(text, &[range((1, 0), (1, 16))]).unwrap_err();
        assert_eq!(refusal, RunRefusal::NoneInSelection);
        assert_eq!(
            refusal.to_string(),
            "There is no SQL statement in the selection."
        );
        let file = plan("-- nothing\n", &[]).unwrap_err();
        assert_eq!(file.to_string(), "There is no SQL statement in this file.");
    }

    #[test]
    fn a_tag_that_is_not_closed_stops_the_run() {
        let text = "select 1;\nselect {{ ref('a'\n";
        assert_eq!(plan(text, &[]).unwrap_err(), RunRefusal::TagOpenInFile);
        let selected = plan(text, &[range((1, 0), (1, 14))]).unwrap_err();
        assert_eq!(selected, RunRefusal::TagOpenInSelection);
    }

    #[test]
    fn more_than_a_hundred_statements_are_refused_before_the_first() {
        let many: String = (0..143).map(|n| format!("select {n};\n")).collect();
        let refusal = plan(&many, &[]).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "checks.sql has 143 statements; one run takes at most 100. Select the part to run."
        );
        let selected = plan(&many, &[range((0, 0), (142, 0))]).unwrap_err();
        assert_eq!(
            selected.to_string(),
            "The selection has 142 statements; one run takes at most 100. Select the part to run."
        );
        let hundred: String = (0..100).map(|n| format!("select {n};\n")).collect();
        assert_eq!(plan(&hundred, &[]).unwrap().statements.len(), 100);
        let one_more: String = (0..101).map(|n| format!("select {n};\n")).collect();
        assert_eq!(
            plan(&one_more, &[]).unwrap_err(),
            RunRefusal::TooMany {
                subject: "checks.sql".to_string(),
                count: 101
            }
        );
    }

    #[test]
    fn a_file_with_crlf_line_ends_is_cut_and_placed_as_with_lf() {
        let text = "select 1;\r\nselect 2;\r\n";
        let at_utf16 = |line, character| Utf16Position { line, character };
        let whole = plan(text, &[]).unwrap();
        assert_eq!(sent(&whole), ["select 1", "select 2"]);
        let second = &whole.statements[1].statement;
        assert_eq!(
            (second.position, second.end),
            (at_utf16(1, 0), at_utf16(1, 8))
        );
        let line_two = plan(text, &[range((1, 0), (1, 9))]).unwrap();
        assert_eq!(sent(&line_two), ["select 2"]);
        assert_eq!(line_two.statements[0].statement.position, at_utf16(1, 0));
    }

    #[test]
    fn empty_statements_between_semicolons_are_skipped() {
        let run = plan("select 1;;\n;\nselect 2", &[]).unwrap();
        assert_eq!(
            sent(&run),
            ["select 1", "select 2"],
            "the last needs no `;`"
        );
    }

    #[test]
    fn a_character_of_two_utf16_units_before_a_statement_keeps_its_place() {
        let text = "select '日本😀';select 2;";
        let run = plan(text, &[]).unwrap();
        assert_eq!(sent(&run), ["select '日本😀'", "select 2"]);
        let second = &run.statements[1].statement;
        assert_eq!(
            second.position,
            Utf16Position {
                line: 0,
                character: 14
            }
        );
        let source = SqlText::new(&run.segments[0].text);
        let excerpts: Vec<String> = run
            .statements
            .iter()
            .map(|statement| statement.describe_plan(&run.segments[0], &source).excerpt)
            .collect();
        assert_eq!(excerpts, ["select '日本😀'", "select 2"]);
    }

    #[test]
    fn the_excerpt_is_the_first_line_cut_at_eighty_characters() {
        let text =
            "select customer_id, count(*)\nfrom orders\ngroup by 1;\nselect 1;\n";
        let run = plan(text, &[]).unwrap();
        let source = SqlText::new(&run.segments[0].text);
        let excerpts: Vec<String> = run
            .statements
            .iter()
            .map(|statement| statement.describe_plan(&run.segments[0], &source).excerpt)
            .collect();
        assert_eq!(excerpts, ["select customer_id, count(*)…", "select 1"]);
        let long = format!("select {}", "x".repeat(100));
        let cut = cut_excerpt(&long);
        assert_eq!(cut.chars().count(), 81);
        assert!(cut.ends_with('…'));
        assert_eq!(cut_excerpt(&"y".repeat(80)), "y".repeat(80));
    }

    #[test]
    fn positions_of_a_selection_are_the_files() {
        let part = Segment {
            text: "abc\ndef".to_string(),
            origin: Utf16Position {
                line: 4,
                character: 6,
            },
        };
        let inside = |line, character| Utf16Position { line, character };
        assert_eq!(part.locate_in_file(inside(0, 2)), inside(4, 8));
        assert_eq!(part.locate_in_file(inside(1, 2)), inside(5, 2));
        assert_eq!(part.locate_in_part(inside(4, 8)), inside(0, 2));
        assert_eq!(part.locate_in_part(inside(5, 2)), inside(1, 2));
    }
}
