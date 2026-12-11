use std::borrow::Cow;

use sqlparser::tokenizer::Span;

/// The text for the tokenizer: a leading byte-order mark reads as a space, so it is no
/// part of a word and every position stays where it was counted.
pub(crate) fn tokenizable(sql: &str) -> Cow<'_, str> {
    match sql.strip_prefix('\u{feff}') {
        Some(rest) => Cow::Owned(format!(" {rest}")),
        None => Cow::Borrowed(sql),
    }
}

/// Byte range in a text, end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
}

impl TextSpan {
    pub fn new(start: usize, end: usize) -> TextSpan {
        TextSpan { start, end }
    }

    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    pub fn contains(&self, inner: TextSpan) -> bool {
        self.start <= inner.start && inner.end <= self.end
    }
}

/// The parser's position convention: 1-based line, 1-based column counted in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineColumn {
    pub line: u64,
    pub column: u64,
}

/// The LSP position convention: 0-based line, 0-based column in UTF-16 code units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Utf16Position {
    pub line: u32,
    pub character: u32,
}

/// SQL text with a line index, for converting between position conventions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlText {
    text: String,
    /// Byte offset where each line starts; the parser counts lines at `\n` only.
    line_starts: Vec<usize>,
    /// A column is a byte offset in the line of a text of one-byte characters.
    is_ascii: bool,
}

impl SqlText {
    pub fn new(sql: &str) -> SqlText {
        let line_starts = std::iter::once(0)
            .chain(sql.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        SqlText {
            text: sql.to_string(),
            line_starts,
            is_ascii: sql.is_ascii(),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Empty when the span is out of range or not on char boundaries.
    pub fn slice(&self, span: TextSpan) -> &str {
        self.text.get(span.start..span.end).unwrap_or_default()
    }

    /// `None` when the line or column lies outside the text.
    pub fn byte_offset(&self, at: LineColumn) -> Option<usize> {
        let line_index = usize::try_from(at.line).ok()?.checked_sub(1)?;
        let chars_before = usize::try_from(at.column).ok()?.checked_sub(1)?;
        let line = self.line_text(line_index)?;
        if self.is_ascii {
            return (chars_before <= line.len())
                .then(|| self.line_starts[line_index] + chars_before);
        }
        let mut boundaries = line
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(line.len()));
        let offset_in_line = boundaries.nth(chars_before)?;
        Some(self.line_starts[line_index] + offset_in_line)
    }

    /// Offsets past the end, or inside a character, are clamped to the previous boundary.
    pub fn line_column(&self, byte_offset: usize) -> LineColumn {
        let (line_index, line_prefix) = self.line_prefix(byte_offset);
        LineColumn {
            line: line_index as u64 + 1,
            column: line_prefix.chars().count() as u64 + 1,
        }
    }

    pub fn utf16_position(&self, byte_offset: usize) -> Utf16Position {
        let (line_index, line_prefix) = self.line_prefix(byte_offset);
        Utf16Position {
            line: line_index as u32,
            character: line_prefix.encode_utf16().count() as u32,
        }
    }

    /// `None` outside the text or inside a surrogate pair.
    pub fn byte_offset_of_utf16(&self, at: Utf16Position) -> Option<usize> {
        let line_index = at.line as usize;
        let line = self.line_text(line_index)?;
        let mut units_seen = 0;
        for (offset, character) in line.char_indices() {
            if units_seen == at.character as usize {
                return Some(self.line_starts[line_index] + offset);
            }
            units_seen += character.len_utf16();
        }
        (units_seen == at.character as usize)
            .then(|| self.line_starts[line_index] + line.len())
    }

    /// The line without its `\n`.
    fn line_text(&self, line_index: usize) -> Option<&str> {
        let start = *self.line_starts.get(line_index)?;
        let end = match self.line_starts.get(line_index + 1) {
            Some(next_start) => next_start - 1,
            None => self.text.len(),
        };
        Some(&self.text[start..end])
    }

    fn line_prefix(&self, byte_offset: usize) -> (usize, &str) {
        let mut byte_offset = byte_offset.min(self.text.len());
        while !self.text.is_char_boundary(byte_offset) {
            byte_offset -= 1;
        }
        let line_index = self
            .line_starts
            .partition_point(|&start| start <= byte_offset)
            - 1;
        (
            line_index,
            &self.text[self.line_starts[line_index]..byte_offset],
        )
    }
}

/// `None` for the parser's empty span (line 0), which many AST nodes carry.
pub fn locate_span(text: &SqlText, span: Span) -> Option<TextSpan> {
    let start = text.byte_offset(LineColumn {
        line: span.start.line,
        column: span.start.column,
    })?;
    let end = text.byte_offset(LineColumn {
        line: span.end.line,
        column: span.end.column,
    })?;
    (start <= end).then_some(TextSpan { start, end })
}

/// Reads " at Line: L, Column: C" from a parser or tokenizer error message.
pub fn extract_error_location(message: &str) -> Option<LineColumn> {
    let (_, location) = message.rsplit_once(" at Line: ")?;
    let (line, rest) = location.split_once(", Column: ")?;
    let column: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some(LineColumn {
        line: line.parse().ok()?,
        column: column.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use sqlparser::tokenizer::Location;

    use super::*;

    fn span(start: (u64, u64), end: (u64, u64)) -> Span {
        Span::new(Location::new(start.0, start.1), Location::new(end.0, end.1))
    }

    #[test]
    fn locate_span_converts_character_columns_to_byte_offsets_with_multibyte_text() {
        let text = SqlText::new("select 'héllo😀' as a,\n  'ü', café from t");
        // `café` is preceded by 7 characters on line 2.
        let located = locate_span(&text, span((2, 8), (2, 12))).unwrap();
        assert_eq!(text.slice(located), "café");
        let located = locate_span(&text, span((1, 8), (1, 16))).unwrap();
        assert_eq!(text.slice(located), "'héllo😀'");
    }

    #[test]
    fn locate_span_returns_none_for_the_empty_span() {
        let text = SqlText::new("select 1");
        assert_eq!(locate_span(&text, Span::empty()), None);
    }

    #[test]
    fn locate_span_returns_none_past_the_end_of_a_line() {
        let text = SqlText::new("ab\ncd");
        assert_eq!(locate_span(&text, span((1, 1), (1, 5))), None);
        assert_eq!(locate_span(&text, span((3, 1), (3, 2))), None);
    }

    #[test]
    fn a_column_of_a_long_line_of_ascii_text_is_found_without_counting_the_line() {
        let text = SqlText::new(&format!("select {} 1", "1 + ".repeat(60_000)));
        let started = std::time::Instant::now();
        let mut found = 0;
        for column in (1..240_000u64).step_by(12) {
            let at = LineColumn { line: 1, column };
            assert_eq!(text.byte_offset(at), Some(column as usize - 1));
            found += 1;
        }
        assert_eq!(found, 20_000);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        let end = LineColumn {
            line: 1,
            column: text.as_str().len() as u64 + 2,
        };
        assert_eq!(text.byte_offset(end), None);
    }

    #[test]
    fn byte_offset_accepts_the_column_just_past_the_end_of_a_line() {
        let text = SqlText::new("ab\ncd");
        let end_of_first_line = LineColumn { line: 1, column: 3 };
        assert_eq!(text.byte_offset(end_of_first_line), Some(2));
        let end_of_text = LineColumn { line: 2, column: 3 };
        assert_eq!(text.byte_offset(end_of_text), Some(5));
    }

    #[test]
    fn line_column_round_trips_with_byte_offset_on_every_char_boundary() {
        let text = SqlText::new("a€\r\n😀b\n\nc");
        for (offset, _) in text.as_str().char_indices() {
            let position = text.line_column(offset);
            assert_eq!(text.byte_offset(position), Some(offset), "{position:?}");
        }
        assert_eq!(text.line_column(4), LineColumn { line: 1, column: 3 });
    }

    #[test]
    fn utf16_position_counts_astral_characters_as_two_units() {
        let text = SqlText::new("a😀b\nc");
        let b_offset = text.as_str().find('b').unwrap();
        let c_offset = text.as_str().find('c').unwrap();
        assert_eq!(
            text.utf16_position(b_offset),
            Utf16Position {
                line: 0,
                character: 3
            }
        );
        assert_eq!(
            text.utf16_position(c_offset),
            Utf16Position {
                line: 1,
                character: 0
            }
        );
    }

    #[test]
    fn utf16_position_round_trips_with_byte_offset_on_every_char_boundary() {
        let text = SqlText::new("é😀x\nyz€\n");
        let mut offsets: Vec<usize> =
            text.as_str().char_indices().map(|(i, _)| i).collect();
        offsets.push(text.as_str().len());
        for offset in offsets {
            let position = text.utf16_position(offset);
            assert_eq!(
                text.byte_offset_of_utf16(position),
                Some(offset),
                "{position:?}"
            );
        }
    }

    #[test]
    fn byte_offset_of_utf16_rejects_the_middle_of_a_surrogate_pair() {
        let text = SqlText::new("😀");
        let middle = Utf16Position {
            line: 0,
            character: 1,
        };
        assert_eq!(text.byte_offset_of_utf16(middle), None);
    }

    #[test]
    fn extract_error_location_reads_line_and_column_from_parser_message() {
        let message = "Expected: an expression, found: FROM at Line: 2, Column: 8";
        assert_eq!(
            extract_error_location(message),
            Some(LineColumn { line: 2, column: 8 })
        );
    }

    #[test]
    fn extract_error_location_is_none_without_a_location() {
        assert_eq!(extract_error_location("Expected: an expression"), None);
        assert_eq!(extract_error_location("at Line: x, Column: 1"), None);
    }
}
