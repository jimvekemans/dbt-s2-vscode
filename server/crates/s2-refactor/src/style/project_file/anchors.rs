//! A lexical scan of a project file, before it is parsed: it finds what the file must
//! not hold for it to be read at all.
//!
//! An anchor or an alias (`&name`, `*name`) is refused. The parser copies what an alias
//! names every time it is used, and bounds only how many aliases there are, not how big
//! the copies are: 40 000 aliases of an anchor of 60 000 values are a few hundred
//! kilobytes of text and gigabytes of values. A project file has no use for them.
//! Lists and mappings that nest deeper than the parser reads in good time are refused
//! too.
//!
//! The scan knows where a value may begin (after `:`, `-`, `?`, a flow `[`, `{` or `,`, at
//! the start of a line, after a tag), so that `a * b`, `count(*)` and `x&y` are text, and it
//! skips quoted values, comments and block scalars, which hold any text. It leans to
//! refusing: where it cannot tell what it reads (a quote that starts a line and does not
//! end on it) it stops skipping, so that a file is never read for being in a form the
//! scan did not follow.

/// What the scan found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stop {
    Alias,
    TooDeep,
}

/// What came before, on the line, that tells whether a value may begin here.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    LineStart,
    /// `:`, `-` or `?`.
    Indicator,
    /// `[`, `{` or `,` of a flow.
    FlowSeparator,
    Other,
}

/// The first anchor or alias, or the first place where flow collections nest more than
/// `deepest` levels, with the offset where it is.
pub(super) fn find_what_stops_the_reading(
    text: &str,
    deepest: usize,
) -> Option<(Stop, usize)> {
    let mut scan = Scan {
        flow: 0,
        quote: None,
        block_floor: None,
        strict: false,
    };
    let mut offset = 0;
    for line in text.split('\n') {
        if let Some(found) = scan.read_line(line.as_bytes(), deepest) {
            return Some((found.0, offset + found.1));
        }
        offset += line.len() + 1;
    }
    None
}

struct Scan {
    flow: usize,
    /// A quoted value that goes on over the lines.
    quote: Option<u8>,
    /// Lines indented more than this are the text of a block scalar.
    block_floor: Option<isize>,
    /// Quotes and comments are not skipped any more.
    strict: bool,
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r')
}

fn is_flow_indicator(byte: u8) -> bool {
    matches!(byte, b',' | b'[' | b']' | b'{' | b'}')
}

fn indent_of(line: &[u8]) -> usize {
    line.iter().take_while(|byte| **byte == b' ').count()
}

/// Just past the quote that closes the value, which begins before `from`.
fn find_closing(line: &[u8], from: usize, quote: u8) -> Option<usize> {
    let mut at = from;
    while at < line.len() {
        match (quote, line[at]) {
            (b'"', b'\\') => at += 1,
            (b'\'', b'\'') if line.get(at + 1) == Some(&b'\'') => at += 1,
            (_, found) if found == quote => return Some(at + 1),
            _ => {}
        }
        at += 1;
    }
    None
}

impl Scan {
    fn read_line(&mut self, line: &[u8], deepest: usize) -> Option<(Stop, usize)> {
        let mut at = 0;
        if let Some(floor) = self.block_floor {
            let is_empty = line.iter().all(|byte| is_blank(*byte));
            if is_empty || indent_of(line) as isize > floor {
                return None;
            }
            self.block_floor = None;
        }
        if let Some(quote) = self.quote {
            at = find_closing(line, 0, quote)?;
            self.quote = None;
        }
        let mut last = match at {
            0 => Last::LineStart,
            _ => Last::Other,
        };
        if at == 0 && (line.starts_with(b"---") || line.starts_with(b"...")) {
            let ends = line.get(3).is_none_or(|byte| is_blank(*byte));
            if ends {
                at = 3;
                last = Last::Indicator;
            }
        }
        while at < line.len() {
            let byte = line[at];
            let next = line.get(at + 1).copied();
            let ends_word = next.is_none_or(is_blank);
            if is_blank(byte) {
                at += 1;
                continue;
            }
            if byte == b'#' && !self.strict && (at == 0 || is_blank(line[at - 1])) {
                return None;
            }
            let may_begin = match last {
                Last::LineStart | Last::Indicator => true,
                Last::FlowSeparator => self.flow > 0,
                Last::Other => false,
            };
            let mut after = Last::Other;
            let mut step = 1;
            match byte {
                b'&' | b'*' if may_begin => {
                    if next
                        .is_some_and(|name| !is_blank(name) && !is_flow_indicator(name))
                    {
                        return Some((Stop::Alias, at));
                    }
                }
                b'!' if may_begin => {
                    step = skip_tag(line, at) - at;
                    after = last;
                }
                b'\'' | b'"' if may_begin && !self.strict => {
                    match find_closing(line, at + 1, byte) {
                        Some(end) => step = end - at,
                        None if last == Last::LineStart => self.strict = true,
                        None => {
                            self.quote = Some(byte);
                            return None;
                        }
                    }
                }
                b'|' | b'>' if may_begin && self.flow == 0 => {
                    if is_block_header(&line[at + 1..]) {
                        self.block_floor = Some(find_floor(line, at));
                        return None;
                    }
                }
                b'-' | b'?' if may_begin && self.flow == 0 && ends_word => {
                    after = Last::Indicator;
                }
                b'[' | b'{' if may_begin => {
                    self.flow += 1;
                    if self.flow > deepest {
                        return Some((Stop::TooDeep, at));
                    }
                    after = Last::FlowSeparator;
                }
                b']' | b'}' => self.flow = self.flow.saturating_sub(1),
                b',' if self.flow > 0 => after = Last::FlowSeparator,
                b':' if ends_word || self.flow > 0 => after = Last::Indicator,
                _ => {}
            }
            last = after;
            at += step;
        }
        None
    }
}

/// Just past the tag that begins at `at`.
fn skip_tag(line: &[u8], at: usize) -> usize {
    if line.get(at + 1) == Some(&b'<') {
        return line[at..]
            .iter()
            .position(|byte| *byte == b'>')
            .map_or(line.len(), |end| at + end + 1);
    }
    let length = line[at..]
        .iter()
        .take_while(|byte| !is_blank(**byte) && !is_flow_indicator(**byte))
        .count();
    at + length.max(1)
}

/// Whether what follows `|` or `>` is a header of a block scalar: indicators for the
/// indentation and the line breaks, and then nothing, or a comment.
fn is_block_header(rest: &[u8]) -> bool {
    let after = rest
        .iter()
        .position(|byte| !matches!(byte, b'+' | b'-' | b'0'..=b'9'))
        .unwrap_or(rest.len());
    let after_blanks = rest[after..]
        .iter()
        .position(|byte| !is_blank(*byte))
        .map_or(rest.len(), |at| after + at);
    after_blanks == rest.len()
        || (rest[after_blanks] == b'#' && (after_blanks > after || after == 0))
}

/// The indentation the lines of the block scalar that is begun at `header` must be
/// indented more than: the column of the entry the scalar is the value of.
fn find_floor(line: &[u8], header: usize) -> isize {
    let mut column = indent_of(line);
    let mut last_dash = None;
    while matches!(line.get(column), Some(b'-' | b'?'))
        && line.get(column + 1).is_none_or(|byte| is_blank(*byte))
    {
        last_dash = Some(column);
        column += 1;
        while line.get(column).is_some_and(|byte| is_blank(*byte)) {
            column += 1;
        }
    }
    match (header == column, last_dash) {
        (true, Some(dash)) => dash as isize,
        (true, None) => -1,
        (false, _) => column as isize,
    }
}
