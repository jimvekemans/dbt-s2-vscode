//! Maps positions between compiled SQL and the template it was rendered from.

mod anchor;

pub use s2_sql::TextSpan;

/// A template span and the rendered text it produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpanPair {
    pub template: TextSpan,
    pub rendered: TextSpan,
}

/// Spans recorded while rendering one template, in byte offsets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenderSpans {
    /// One pair per top-level `{{ ... }}`; `rendered` is already in compiled-SQL
    /// coordinates.
    pub macro_calls: Vec<SpanPair>,
    /// Raw template text copied to the output; `rendered` is in raw-render coordinates,
    /// so later edits to the SQL (ephemeral CTE injection) can move it.
    pub literal_runs: Vec<SpanPair>,
    /// Recorded with the literal runs of the same render.
    pub environment: EnvironmentRead,
}

/// What a render read from the environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum EnvironmentRead {
    /// Not recorded: counts as read from the start.
    #[default]
    Unknown,
    Never,
    /// The first read.
    At {
        /// The length of the output so far, counted as `literal_runs` count it.
        offset: usize,
        /// How many of the `calls` macro calls had ended by then.
        calls_before: usize,
        calls: usize,
        /// The output written since the last of those calls ended.
        after_previous: usize,
        /// What it asked for, when it asked for one variable.
        variable: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateLocation {
    /// Template text identical to the compiled text.
    Exact(TextSpan),
    /// Produced by this `{{ ... }}` call; no finer location is known.
    InsideMacroCall { call: TextSpan },
    /// No verified template text produced this, e.g. an injected ephemeral CTE.
    Injected,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceMap {
    /// Verified pairs, `rendered` in compiled coordinates, sorted by it.
    exact: Vec<SpanPair>,
    macro_calls: Vec<SpanPair>,
    /// Literal text inside `if` and `for` blocks: where it did not render, it maps
    /// nowhere rather than to the whole block.
    block_literals: Vec<TextSpan>,
    /// Compiled spans copied from template text, sorted.
    copied: Vec<TextSpan>,
    /// From where Jinja's output is shown as the tags that wrote it; none when the
    /// render never read the environment.
    environment_from: Option<usize>,
    environment_variable: Option<String>,
    /// Compiled spans that hold the value of a variable the project names.
    held: Vec<TextSpan>,
}

impl SourceMap {
    /// Keeps only literal runs whose text verifies against `compiled`.
    pub fn from_render_spans(
        spans: &RenderSpans,
        template: &str,
        compiled: &str,
    ) -> SourceMap {
        let no_spans = spans.macro_calls.is_empty() && spans.literal_runs.is_empty();
        if no_spans && template == compiled {
            let whole = TextSpan::new(0, template.len());
            return SourceMap {
                exact: vec![SpanPair {
                    template: whole,
                    rendered: whole,
                }],
                macro_calls: Vec::new(),
                block_literals: Vec::new(),
                copied: vec![whole],
                environment_from: None,
                environment_variable: None,
                held: Vec::new(),
            };
        }

        let rebased = rebase_macro_calls(spans, template, compiled);
        let environment_from =
            locate_first_read(&spans.environment, &rebased, template, compiled);
        let environment_variable = match &spans.environment {
            EnvironmentRead::At { variable, .. } => variable.clone(),
            _ => None,
        };
        let mut macro_calls: Vec<SpanPair> = rebased
            .iter()
            .filter(|call| {
                template
                    .get(call.template.start..call.template.end)
                    .is_some()
                    && compiled
                        .get(call.rendered.start..call.rendered.end)
                        .is_some()
            })
            .copied()
            .collect();
        macro_calls.sort_by_key(|call| call.rendered.start);
        let (blocks, expressions): (Vec<SpanPair>, Vec<SpanPair>) = macro_calls
            .iter()
            .partition(|call| anchor::is_block_call(template, call.template));

        let literal_runs = anchor::anchor_literal_runs(
            &spans.literal_runs,
            &macro_calls,
            &blocks,
            template,
            compiled,
        );
        let argument_links =
            anchor::link_macro_arguments(&expressions, template, compiled);
        let mut copied: Vec<TextSpan> =
            literal_runs.iter().map(|run| run.rendered).collect();
        copied.sort_by_key(|span| span.start);
        let block_literals = blocks
            .iter()
            .flat_map(|block| anchor::gather_literal_segments(template, block.template))
            .collect();
        SourceMap {
            exact: merge_contiguous(literal_runs, argument_links),
            macro_calls,
            block_literals,
            copied,
            environment_from,
            environment_variable,
            held: Vec::new(),
        }
    }

    /// Whether the render read the environment at all.
    pub fn reads_environment(&self) -> bool {
        self.environment_from.is_some()
    }

    /// Whether `compiled` starts where the environment was read or after.
    pub fn is_read_before(&self, compiled: TextSpan) -> bool {
        self.environment_from
            .is_some_and(|from| compiled.start >= from)
    }

    /// What the first read of the environment asked for, when it asked for one variable.
    pub fn environment_variable(&self) -> Option<&str> {
        self.environment_variable.as_deref()
    }

    /// The compiled text at `span` as a card shows it: literal text as it is; what
    /// Jinja wrote before the first read of the environment as compiled; what it wrote
    /// from then on as the tags that wrote it, or `{{ … }}` where no tag is known.
    pub fn show_compiled(
        &self,
        template: &str,
        compiled: &str,
        span: TextSpan,
    ) -> String {
        let text_of =
            |span: TextSpan| compiled.get(span.start..span.end).unwrap_or_default();
        let Some(from) = self.environment_from else {
            return text_of(span).to_string();
        };
        let mut shown = String::new();
        let mut at = span.start;
        for produced in self.gather_produced_spans(compiled.len()) {
            let start = produced.start.max(from).max(span.start);
            let end = produced.end.min(span.end);
            if start >= end {
                continue;
            }
            shown.push_str(text_of(TextSpan::new(at, start)));
            shown.push_str(&self.describe_tags(template, TextSpan::new(start, end)));
            at = end;
        }
        shown.push_str(text_of(TextSpan::new(at, span.end)));
        shown
    }

    /// The tags whose output overlaps `produced`; `{{ … }}` for what no call of its own
    /// wrote (a block's body, injected text: the fork records that as a call with no
    /// template text).
    fn describe_tags(&self, template: &str, produced: TextSpan) -> String {
        let mut tags = String::new();
        let mut cursor = produced.start;
        let expressions = self.macro_calls.iter().filter(|call| {
            anchor::overlaps(call.rendered, produced)
                && !anchor::is_block_call(template, call.template)
        });
        for call in expressions {
            if call.rendered.start > cursor {
                tags.push_str(UNKNOWN_TAG);
            }
            let written = template
                .get(call.template.start..call.template.end)
                .filter(|written| !written.is_empty());
            tags.push_str(written.unwrap_or(UNKNOWN_TAG));
            cursor = cursor.max(call.rendered.end);
        }
        if cursor < produced.end {
            tags.push_str(UNKNOWN_TAG);
        }
        tags
    }

    /// Notes the compiled `spans` that hold the value of a variable the project names.
    pub fn hold_values(&mut self, spans: Vec<TextSpan>) {
        self.held = spans;
    }

    /// What Jinja wrote that a reader must not be told the words of, with the tags that
    /// wrote it as `show_compiled` names them: from the first read of the environment on,
    /// and wherever it holds a value that was noted with `hold_values`.
    pub fn gather_hidden(
        &self,
        template: &str,
        compiled_len: usize,
    ) -> Vec<(TextSpan, String)> {
        self.gather_produced_spans(compiled_len)
            .into_iter()
            .filter_map(|produced| {
                let read = self
                    .environment_from
                    .map(|from| TextSpan::new(produced.start.max(from), produced.end))
                    .filter(|read| read.start < read.end);
                let holds = self
                    .held
                    .iter()
                    .any(|held| anchor::overlaps(*held, produced));
                let hidden = match (read, holds) {
                    (_, true) => produced,
                    (Some(read), false) => read,
                    (None, false) => return None,
                };
                Some((hidden, self.describe_tags(template, hidden)))
            })
            .collect()
    }

    /// The parts of the compiled SQL of `compiled_len` bytes that are not template
    /// text copied as it is: what Jinja wrote.
    pub fn gather_produced_spans(&self, compiled_len: usize) -> Vec<TextSpan> {
        let mut produced = Vec::new();
        let mut at = 0;
        for span in self.copied.iter().copied() {
            if span.start > at {
                produced.push(TextSpan::new(at, span.start));
            }
            at = at.max(span.end);
        }
        if at < compiled_len {
            produced.push(TextSpan::new(at, compiled_len));
        }
        produced
    }

    pub fn locate_in_template(&self, compiled: TextSpan) -> TemplateLocation {
        let exact = self
            .exact
            .iter()
            .find(|pair| covers(pair.rendered, compiled));
        if let Some(pair) = exact {
            let start = pair.template.start + (compiled.start - pair.rendered.start);
            return TemplateLocation::Exact(TextSpan::new(
                start,
                start + compiled.len(),
            ));
        }
        let call = self.macro_calls.iter().find(|call| {
            covers(call.rendered, TextSpan::new(compiled.start, compiled.start))
        });
        match call {
            Some(call) => TemplateLocation::InsideMacroCall {
                call: call.template,
            },
            None => TemplateLocation::Injected,
        }
    }

    /// Every compiled copy of the template text, the first rendering first; inside a
    /// macro call where no argument matches, the whole output of each evaluation of
    /// that call; nothing for literal text of an `if` or `for` body that did not render.
    pub fn locate_in_compiled(&self, template: TextSpan) -> Vec<TextSpan> {
        let copies: Vec<TextSpan> = self
            .exact
            .iter()
            .filter(|pair| covers(pair.template, template))
            .map(|pair| {
                let start =
                    pair.rendered.start + (template.start - pair.template.start);
                TextSpan::new(start, start + template.len())
            })
            .collect();
        if !copies.is_empty() {
            return copies;
        }
        let in_block_literal = self
            .block_literals
            .iter()
            .any(|literal| covers(*literal, template));
        if in_block_literal {
            return Vec::new();
        }
        self.macro_calls
            .iter()
            .filter(|call| covers(call.template, template))
            .map(|call| call.rendered)
            .collect()
    }
}

/// What a card shows of text no tag can be named for.
pub const UNKNOWN_TAG: &str = "{{ … }}";

/// The compiled offset from which Jinja's output is shown as its tags: none when the
/// render never read the environment, 0 when it did not say where. The read is placed
/// from the call that ended before it, so what a block the fork does not record wrote
/// is after it; the start of the next call moves it earlier, never later.
fn locate_first_read(
    read: &EnvironmentRead,
    calls: &[SpanPair],
    template: &str,
    compiled: &str,
) -> Option<usize> {
    let EnvironmentRead::At {
        calls_before,
        calls: recorded,
        after_previous,
        ..
    } = read
    else {
        return match read {
            EnvironmentRead::Never => None,
            _ => Some(0),
        };
    };
    let is_found = |call: &SpanPair| {
        template
            .get(call.template.start..call.template.end)
            .is_some()
            && compiled
                .get(call.rendered.start..call.rendered.end)
                .is_some()
    };
    if *recorded != calls.len() {
        return Some(0);
    }
    let after_read = match calls_before.checked_sub(1).map(|previous| &calls[previous])
    {
        Some(previous) if !is_found(previous) => return Some(0),
        Some(previous) => previous.rendered.end + after_previous,
        None => *after_previous,
    };
    let before_next = match calls.get(*calls_before) {
        Some(next) if !is_found(next) => return Some(0),
        Some(next) => next.rendered.start,
        None => compiled.len(),
    };
    Some(after_read.min(before_next))
}

/// Where dbt pastes the model's own render when it puts ephemeral CTEs in front of a
/// query that does not start with `with`.
const SELECT_WRAPPER_START: &str =
    "-- EPHEMERAL-SELECT-WRAPPER-START\nselect * from (\n";

/// Behind dbt's ephemeral select wrapper the fork reports macro spans moved by the
/// wrong amount. Of the moves that put some call right next to the literal text
/// around it, keep the one that does so for the most calls.
fn rebase_macro_calls(
    spans: &RenderSpans,
    template: &str,
    compiled: &str,
) -> Vec<SpanPair> {
    if !compiled.contains(SELECT_WRAPPER_START) {
        return spans.macro_calls.clone();
    }
    let mut best = (
        0,
        count_verified_neighbours(&spans.macro_calls, spans, template, compiled),
    );
    for shift in gather_candidate_shifts(spans, template, compiled) {
        let moved = move_calls(&spans.macro_calls, shift);
        let verified = count_verified_neighbours(&moved, spans, template, compiled);
        if verified > best.1 {
            best = (shift, verified);
        }
    }
    move_calls(&spans.macro_calls, best.0)
}

/// Each occurrence of the literal text just before the first call that has some.
fn gather_candidate_shifts(
    spans: &RenderSpans,
    template: &str,
    compiled: &str,
) -> Vec<isize> {
    let neighbour = spans.macro_calls.iter().find_map(|call| {
        let run = spans.literal_runs.iter().find(|run| {
            run.template.end == call.template.start && !run.template.is_empty()
        })?;
        Some((call, template.get(run.template.start..run.template.end)?))
    });
    let Some((call, text)) = neighbour else {
        return Vec::new();
    };
    compiled
        .match_indices(text)
        .take(16)
        .map(|(start, _)| (start + text.len()) as isize - call.rendered.start as isize)
        .collect()
}

fn move_calls(macro_calls: &[SpanPair], shift: isize) -> Vec<SpanPair> {
    let moved = |offset: usize| offset.saturating_add_signed(shift);
    macro_calls
        .iter()
        .map(|call| SpanPair {
            template: call.template,
            rendered: TextSpan::new(
                moved(call.rendered.start),
                moved(call.rendered.end),
            ),
        })
        .collect()
}

/// Literal runs that touch a call in the template and sit right beside its output.
fn count_verified_neighbours(
    macro_calls: &[SpanPair],
    spans: &RenderSpans,
    template: &str,
    compiled: &str,
) -> usize {
    let mut verified = 0;
    for call in macro_calls {
        for run in &spans.literal_runs {
            let Some(text) = template.get(run.template.start..run.template.end) else {
                continue;
            };
            let beside = match (
                run.template.end == call.template.start,
                run.template.start == call.template.end,
            ) {
                (true, _) => call
                    .rendered
                    .start
                    .checked_sub(text.len())
                    .and_then(|start| compiled.get(start..call.rendered.start)),
                (_, true) => {
                    compiled.get(call.rendered.end..call.rendered.end + text.len())
                }
                _ => continue,
            };
            if beside == Some(text) {
                verified += 1;
            }
        }
    }
    verified
}

/// An empty span is covered where a non-empty one starting there would be.
fn covers(outer: TextSpan, inner: TextSpan) -> bool {
    match inner.is_empty() {
        true => outer.start <= inner.start && inner.start < outer.end,
        false => outer.contains(inner),
    }
}

/// Joins pairs that continue each other on both sides (one literal run per line).
fn merge_contiguous(
    literal_runs: Vec<SpanPair>,
    argument_links: Vec<SpanPair>,
) -> Vec<SpanPair> {
    let mut merged: Vec<SpanPair> = Vec::new();
    for pair in literal_runs {
        match merged.last_mut() {
            Some(last)
                if last.template.end == pair.template.start
                    && last.rendered.end == pair.rendered.start =>
            {
                last.template.end = pair.template.end;
                last.rendered.end = pair.rendered.end;
            }
            _ => merged.push(pair),
        }
    }
    merged.extend(argument_links);
    merged.sort_by_key(|pair| (pair.rendered.start, pair.rendered.len()));
    merged
}

#[cfg(test)]
mod tests;
