//! Maps positions between compiled SQL and the template it was rendered from.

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
        let _ = (spans, template, compiled);
        SourceMap::default() // dummy
    }

    pub fn locate_in_template(&self, compiled: TextSpan) -> TemplateLocation {
        let _ = compiled;
        TemplateLocation::Injected // dummy
    }

    pub fn locate_in_compiled(&self, template: TextSpan) -> Vec<TextSpan> {
        let _ = template;
        Vec::new() // dummy
    }
}
