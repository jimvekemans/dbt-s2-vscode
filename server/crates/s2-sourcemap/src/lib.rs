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
            };
        }

        let mut macro_calls: Vec<SpanPair> = spans
            .macro_calls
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

        let literal_runs = anchor::anchor_literal_runs(
            &spans.literal_runs,
            &macro_calls,
            template,
            compiled,
        );
        let argument_links =
            anchor::link_macro_arguments(&macro_calls, template, compiled);
        SourceMap {
            exact: merge_contiguous(literal_runs, argument_links),
            macro_calls,
        }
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

    /// Every compiled copy of the template text; inside a macro call where no argument
    /// matches, the whole output of each evaluation of that call.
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
        self.macro_calls
            .iter()
            .filter(|call| covers(call.template, template))
            .map(|call| call.rendered)
            .collect()
    }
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
