use sqlparser::tokenizer::Span;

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
    line_starts: Vec<usize>,
}

impl SqlText {
    pub fn new(sql: &str) -> SqlText {
        SqlText {
            text: sql.to_string(),
            line_starts: vec![0], // dummy
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn slice(&self, span: TextSpan) -> &str {
        let _ = span;
        "" // dummy
    }

    pub fn byte_offset(&self, at: LineColumn) -> Option<usize> {
        let _ = at;
        None // dummy
    }

    pub fn line_column(&self, byte_offset: usize) -> LineColumn {
        let _ = byte_offset;
        LineColumn { line: 1, column: 1 } // dummy
    }

    pub fn utf16_position(&self, byte_offset: usize) -> Utf16Position {
        let _ = byte_offset;
        Utf16Position {
            line: 0,
            character: 0,
        } // dummy
    }

    pub fn byte_offset_of_utf16(&self, at: Utf16Position) -> Option<usize> {
        let _ = at;
        None // dummy
    }
}

/// `None` for the parser's empty span (line 0), which many AST nodes carry.
pub fn locate_span(text: &SqlText, span: Span) -> Option<TextSpan> {
    let _ = (text, span);
    None // dummy
}

/// Reads " at Line: L, Column: C" from a parser or tokenizer error message.
pub fn extract_error_location(message: &str) -> Option<LineColumn> {
    let _ = message;
    None // dummy
}
