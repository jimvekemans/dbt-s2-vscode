//! Compiled SQL as the user sees it: without the comment lines dbt adds only for
//! itself, with offsets translated to and from the compiled SQL the index uses.

use s2_sourcemap::TextSpan;
use s2_sql::SqlText;

/// Whole lines `--<marker>` or `-- <marker>`.
const ENGINE_MARKERS: [&str; 2] = [
    "EPHEMERAL-SELECT-WRAPPER-START",
    "EPHEMERAL-SELECT-WRAPPER-END",
];

/// Which end of a span an offset is: at the edge of a hidden line, a start moves past
/// it and an end stays before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanEnd {
    Start,
    End,
}

pub struct ShownSql {
    pub text: SqlText,
    /// In compiled offsets, sorted; each a whole line with its newline.
    hidden: Vec<TextSpan>,
}

impl ShownSql {
    pub fn of(compiled: &str) -> ShownSql {
        let hidden = gather_marker_lines(compiled);
        let mut shown = String::with_capacity(compiled.len());
        let mut from = 0;
        for line in &hidden {
            shown.push_str(&compiled[from..line.start]);
            from = line.end;
        }
        shown.push_str(&compiled[from..]);
        ShownSql {
            text: SqlText::new(&shown),
            hidden,
        }
    }

    pub fn to_compiled(&self, shown: usize, end: SpanEnd) -> usize {
        let mut compiled = shown;
        for line in &self.hidden {
            let reached = match end {
                SpanEnd::Start => line.start <= compiled,
                SpanEnd::End => line.start < compiled,
            };
            if !reached {
                break;
            }
            compiled += line.len();
        }
        compiled
    }

    /// An offset inside a hidden line moves to where that line was.
    pub fn to_shown(&self, compiled: usize) -> usize {
        let mut removed = 0;
        for line in &self.hidden {
            if line.start >= compiled {
                break;
            }
            removed += compiled.min(line.end) - line.start;
        }
        compiled - removed
    }

    pub fn span_to_compiled(&self, shown: TextSpan) -> TextSpan {
        let start = self.to_compiled(shown.start, SpanEnd::Start);
        let end = self.to_compiled(shown.end, SpanEnd::End);
        TextSpan::new(start, end.max(start))
    }

    pub fn span_to_shown(&self, compiled: TextSpan) -> TextSpan {
        TextSpan::new(self.to_shown(compiled.start), self.to_shown(compiled.end))
    }
}

fn gather_marker_lines(compiled: &str) -> Vec<TextSpan> {
    let mut lines = Vec::new();
    let mut start = 0;
    for line in compiled.split_inclusive('\n') {
        if is_marker_line(line) {
            lines.push(TextSpan::new(start, start + line.len()));
        }
        start += line.len();
    }
    lines
}

fn is_marker_line(line: &str) -> bool {
    line.trim()
        .strip_prefix("--")
        .is_some_and(|rest| ENGINE_MARKERS.contains(&rest.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPILED: &str = "with n as (\nselect 1 as a\n)\n\
                            -- EPHEMERAL-SELECT-WRAPPER-START\nselect * from (\n\
                            select n.a from n\n\
                            --EPHEMERAL-SELECT-WRAPPER-END\n) as m";

    #[test]
    fn marker_lines_are_not_shown() {
        let shown = ShownSql::of(COMPILED);
        assert_eq!(
            shown.text.as_str(),
            "with n as (\nselect 1 as a\n)\nselect * from (\nselect n.a from n\n) as m"
        );
    }

    #[test]
    fn spans_map_both_ways_across_hidden_lines() {
        let shown = ShownSql::of(COMPILED);
        for word in ["n.a", "select * from", ") as m", "with n"] {
            let in_compiled = COMPILED.find(word).unwrap();
            let compiled = TextSpan::new(in_compiled, in_compiled + word.len());
            let on_screen = shown.span_to_shown(compiled);
            assert_eq!(shown.text.slice(on_screen), word);
            assert_eq!(shown.span_to_compiled(on_screen), compiled, "{word}");
        }
    }

    #[test]
    fn a_selection_ending_where_a_line_was_hidden_stays_before_it() {
        let shown = ShownSql::of(COMPILED);
        let text = shown.text.as_str();
        let start = text.find("select 1").unwrap();
        let end = text.find("select * from").unwrap();
        let compiled = shown.span_to_compiled(TextSpan::new(start, end));
        assert_eq!(
            &COMPILED[compiled.start..compiled.end],
            "select 1 as a\n)\n"
        );
    }

    #[test]
    fn an_offset_inside_a_hidden_line_moves_to_its_place() {
        let shown = ShownSql::of(COMPILED);
        let inside = COMPILED.find("WRAPPER-START").unwrap();
        let place = shown.text.as_str().find("select * from").unwrap();
        assert_eq!(shown.to_shown(inside), place);
    }

    #[test]
    fn sql_without_markers_is_unchanged() {
        let shown = ShownSql::of("select 1\n-- a comment\n");
        assert_eq!(shown.text.as_str(), "select 1\n-- a comment\n");
        assert_eq!(shown.to_compiled(5, SpanEnd::End), 5);
    }
}
