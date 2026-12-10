//! Moving a block of the file's own text by lines: every line by the same amount, a
//! line inside a quoted text as it is. The layout of the block is not laid out again.

use std::collections::BTreeSet;

use super::candidates::Rewrite;

/// The offsets of the lines of `text` that start inside a quoted text or an identifier
/// in backticks, whose spaces are part of the value.
pub(crate) fn find_lines_inside_quotes(text: &str) -> BTreeSet<usize> {
    #[derive(Clone, Copy, PartialEq)]
    enum Reading {
        Code,
        Quoted(u8),
        LineComment,
        BlockComment,
        JinjaComment,
    }
    let bytes = text.as_bytes();
    let mut inside = BTreeSet::new();
    let mut reading = Reading::Code;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let next = bytes.get(at + 1).copied();
        match reading {
            Reading::Code => match (byte, next) {
                (b'-', Some(b'-')) | (b'#', _) => reading = Reading::LineComment,
                (b'/', Some(b'*')) => {
                    reading = Reading::BlockComment;
                    at += 1;
                }
                (b'{', Some(b'#')) => {
                    reading = Reading::JinjaComment;
                    at += 1;
                }
                (b'\'' | b'"' | b'`', _) => reading = Reading::Quoted(byte),
                _ => {}
            },
            Reading::Quoted(quote) => match byte {
                b'\\' if quote != b'`' => at += 1,
                _ if byte == quote => reading = Reading::Code,
                b'\n' => {
                    inside.insert(at + 1);
                }
                _ => {}
            },
            Reading::LineComment => {
                if byte == b'\n' {
                    reading = Reading::Code;
                }
            }
            Reading::BlockComment => {
                if (byte, next) == (b'*', Some(b'/')) {
                    reading = Reading::Code;
                    at += 1;
                }
            }
            Reading::JinjaComment => {
                if (byte, next) == (b'#', Some(b'}')) {
                    reading = Reading::Code;
                    at += 1;
                }
            }
        }
        at += 1;
    }
    inside
}

/// The white space at the start of the line `offset` is on.
pub(crate) fn find_indent(text: &str, offset: usize) -> &str {
    let start = text[..offset].rfind('\n').map_or(0, |found| found + 1);
    let line = &text[start..];
    let length = line.len() - line.trim_start_matches([' ', '\t']).len();
    &line[..length]
}

/// The offsets where a line starts after the one `from` is on, up to `to`: lines of
/// text, not blank, not inside a quoted text.
fn find_lines_after(
    text: &str,
    from: usize,
    to: usize,
    quoted: &BTreeSet<usize>,
) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut at = from;
    while let Some(found) = text[at..to].find('\n') {
        let start = at + found + 1;
        at = start;
        let line_end = text[start..]
            .find('\n')
            .map_or(text.len(), |end| start + end);
        let blank = text[start..line_end].trim().is_empty();
        if start < to && !blank && !quoted.contains(&start) {
            starts.push(start);
        }
    }
    starts
}

/// Every line of `text[from..to]` after the first, written `unit` further in.
pub(crate) fn push_in_lines(
    text: &str,
    from: usize,
    to: usize,
    unit: &str,
    quoted: &BTreeSet<usize>,
) -> Vec<Rewrite> {
    find_lines_after(text, from, to, quoted)
        .into_iter()
        .map(|start| Rewrite::insert(start, unit))
        .collect()
}

/// The text of `block` for another place: its first line starts at `indent`, and the
/// lines after it move by what separates `base` (where the block was) from `indent`.
/// `block` has no white space at either end.
pub(crate) fn move_block(
    block: &str,
    block_start: usize,
    quoted: &BTreeSet<usize>,
    base: &str,
    indent: &str,
) -> String {
    let mut written = String::new();
    written.push_str(indent);
    for (number, line) in block.split_inclusive('\n').enumerate() {
        if number == 0 {
            written.push_str(line);
            continue;
        }
        let line_start = block_start + block[..offset_of_line(block, number)].len();
        let blank = line.trim().is_empty();
        if blank || quoted.contains(&line_start) {
            written.push_str(line);
            continue;
        }
        match line.strip_prefix(base) {
            Some(rest) => {
                written.push_str(indent);
                written.push_str(rest);
            }
            None => {
                written.push_str(indent);
                written.push_str(line.trim_start_matches([' ', '\t']));
            }
        }
    }
    written
}

/// The offset in `text` where line number `number` (0-based) starts.
fn offset_of_line(text: &str, number: usize) -> usize {
    text.split_inclusive('\n').take(number).map(str::len).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_inside_a_text_is_not_a_line_to_move() {
        let text = "select 'a\n  b' as x, -- it's\n  y from t /* it's\n  two */\n  z";
        let inside = find_lines_inside_quotes(text);
        assert_eq!(inside.len(), 1);
        assert!(inside.contains(&text.find("  b'").unwrap()));
    }

    #[test]
    fn lines_move_by_the_same_amount_and_blank_lines_stay_blank() {
        let block = "select a,\n       b\n\nfrom t";
        let moved = move_block(block, 0, &BTreeSet::new(), "", "    ");
        assert_eq!(moved, "    select a,\n           b\n\n    from t");
    }

    #[test]
    fn a_block_moves_out_by_the_amount_it_was_in() {
        let block = "select a\n        from t";
        let moved = move_block(block, 0, &BTreeSet::new(), "        ", "    ");
        assert_eq!(moved, "    select a\n    from t");
    }
}
