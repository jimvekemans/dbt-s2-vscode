use crate::{SpanPair, TextSpan};

/// Places literal runs on the compiled SQL. Each run is tried, in order:
/// 1. where the running shift puts it,
/// 2. right before or after a macro call it touches in the template,
/// 3. at its only occurrence after the previous run.
///
/// A second, backward pass retries the runs before an anchored run with that run's
/// shift (text injected at the start moves everything after it by the same amount).
/// Every placement is verified by text equality and may not overlap a macro output,
/// except the output of an `if` or `for` block that holds the run.
pub(crate) fn anchor_literal_runs(
    literal_runs: &[SpanPair],
    macro_calls: &[SpanPair],
    blocks: &[SpanPair],
    template: &str,
    compiled: &str,
) -> Vec<SpanPair> {
    let mut runs: Vec<(SpanPair, &str)> = literal_runs
        .iter()
        .filter_map(|run| {
            Some((*run, template.get(run.template.start..run.template.end)?))
        })
        .filter(|(run, text)| {
            !text.is_empty() && !inside_an_expression(run.template, macro_calls, blocks)
        })
        .collect();
    runs.sort_by_key(|(run, _)| run.rendered.start);

    let placement = Placement {
        compiled,
        macro_calls,
        blocks,
    };
    let mut anchored: Vec<Option<usize>> = vec![None; runs.len()];
    let mut shift: isize = 0;
    let mut cursor = 0;
    for (index, (run, text)) in runs.iter().enumerate() {
        let expected = run.rendered.start as isize + shift;
        let found = placement
            .verify(expected, run.template, text, cursor)
            .or_else(|| placement.next_to_a_call(run.template, text, cursor))
            .or_else(|| placement.only_occurrence(run.template, text, cursor));
        if let Some(start) = found {
            anchored[index] = Some(start);
            shift = start as isize - run.rendered.start as isize;
            cursor = start + text.len();
        }
    }

    let mut next_anchor: Option<(isize, usize)> = None;
    for index in (0..runs.len()).rev() {
        let (run, text) = runs[index];
        match anchored[index] {
            Some(start) => {
                next_anchor =
                    Some((start as isize - run.rendered.start as isize, start));
            }
            None => {
                let Some((next_shift, next_start)) = next_anchor else {
                    continue;
                };
                let previous_end = anchored[..index]
                    .iter()
                    .zip(&runs[..index])
                    .rev()
                    .find_map(|(start, (_, text))| {
                        start.map(|start| start + text.len())
                    })
                    .unwrap_or(0);
                let expected = run.rendered.start as isize + next_shift;
                let found = placement
                    .verify(expected, run.template, text, previous_end)
                    .filter(|start| start + text.len() <= next_start);
                if let Some(start) = found {
                    anchored[index] = Some(start);
                    next_anchor = Some((next_shift, start));
                }
            }
        }
    }

    runs.iter()
        .zip(anchored)
        .filter_map(|((run, text), start)| {
            let start = start?;
            Some(SpanPair {
                template: run.template,
                rendered: TextSpan::new(start, start + text.len()),
            })
        })
        .collect()
}

/// Links each identifier-like string argument of a macro call to every whole-word
/// occurrence of it in that call's output.
pub(crate) fn link_macro_arguments(
    macro_calls: &[SpanPair],
    template: &str,
    compiled: &str,
) -> Vec<SpanPair> {
    let mut links = Vec::new();
    for call in macro_calls {
        let Some(call_text) = template.get(call.template.start..call.template.end)
        else {
            continue;
        };
        let Some(output) = compiled.get(call.rendered.start..call.rendered.end) else {
            continue;
        };
        for argument in gather_string_arguments(call_text) {
            let argument_text = &call_text[argument.start..argument.end];
            for (offset, _) in output.match_indices(argument_text) {
                if !is_whole_word(output, offset, argument_text.len()) {
                    continue;
                }
                let start = call.template.start + argument.start;
                let rendered_start = call.rendered.start + offset;
                links.push(SpanPair {
                    template: TextSpan::new(start, start + argument_text.len()),
                    rendered: TextSpan::new(
                        rendered_start,
                        rendered_start + argument_text.len(),
                    ),
                });
            }
        }
    }
    links
}

struct Placement<'a> {
    compiled: &'a str,
    macro_calls: &'a [SpanPair],
    blocks: &'a [SpanPair],
}

impl Placement<'_> {
    fn verify(
        &self,
        start: isize,
        run: TextSpan,
        text: &str,
        not_before: usize,
    ) -> Option<usize> {
        let start = usize::try_from(start).ok()?;
        let span = TextSpan::new(start, start + text.len());
        let same_text = self.compiled.get(span.start..span.end) == Some(text);
        let holds_run =
            |call: &SpanPair| self.blocks.contains(call) && call.template.contains(run);
        let free = !self
            .macro_calls
            .iter()
            .any(|call| overlaps(call.rendered, span) && !holds_run(call));
        (start >= not_before && same_text && free).then_some(start)
    }

    fn next_to_a_call(
        &self,
        run: TextSpan,
        text: &str,
        not_before: usize,
    ) -> Option<usize> {
        let mut candidates: Vec<usize> = Vec::new();
        for call in self.macro_calls {
            if call.template.end == run.start {
                candidates.push(call.rendered.end);
            }
            if call.template.start == run.end && call.rendered.start >= text.len() {
                candidates.push(call.rendered.start - text.len());
            }
        }
        candidates.sort_unstable();
        candidates
            .into_iter()
            .find_map(|start| self.verify(start as isize, run, text, not_before))
    }

    /// Whitespace-only text is never searched for: it matches anywhere.
    fn only_occurrence(
        &self,
        run: TextSpan,
        text: &str,
        not_before: usize,
    ) -> Option<usize> {
        if text.trim().is_empty() {
            return None;
        }
        let rest = self.compiled.get(not_before..)?;
        let mut free_occurrences = rest
            .match_indices(text)
            .map(|(offset, _)| not_before + offset)
            .filter(|&start| {
                self.verify(start as isize, run, text, not_before).is_some()
            });
        let first = free_occurrences.next()?;
        free_occurrences.next().is_none().then_some(first)
    }
}

pub(crate) fn overlaps(a: TextSpan, b: TextSpan) -> bool {
    a.start < b.end && b.start < a.end
}

/// Inside a `{{ ... }}` call, or a block that is not an `if` or `for` holding it.
fn inside_an_expression(
    span: TextSpan,
    macro_calls: &[SpanPair],
    blocks: &[SpanPair],
) -> bool {
    macro_calls.iter().any(|call| {
        let held = blocks.contains(call) && call.template.contains(span);
        overlaps(call.template, span) && !held
    })
}

/// The fork records an `if` or `for` block whose tag calls a function as one call
/// spanning the whole block.
pub(crate) fn is_block_call(template: &str, call: TextSpan) -> bool {
    let Some(text) = template.get(call.start..call.end) else {
        return false;
    };
    let Some(tag) = text.strip_prefix("{%") else {
        return false;
    };
    let tag = tag.trim_start_matches(['-', '+']).trim_start();
    let name: String = tag
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    name == "if" || name == "for"
}

/// Text outside `{{ }}`, `{% %}` and `{# #}` within `span`; quoted strings inside a
/// tag do not close it.
pub(crate) fn gather_literal_segments(template: &str, span: TextSpan) -> Vec<TextSpan> {
    let bytes = template.as_bytes();
    let end = span.end.min(bytes.len());
    let mut segments = Vec::new();
    let mut start = span.start;
    let mut at = span.start;
    while at + 1 < end {
        let closer: &[u8] = match (bytes[at], bytes[at + 1]) {
            (b'{', b'{') => b"}}",
            (b'{', b'%') => b"%}",
            (b'{', b'#') => b"#}",
            _ => {
                at += 1;
                continue;
            }
        };
        if at > start {
            segments.push(TextSpan::new(start, at));
        }
        let quoted = closer != b"#}";
        let Some(after) = find_closer(bytes, at + 2, end, closer, quoted) else {
            return segments;
        };
        start = after;
        at = after;
    }
    if start < end {
        segments.push(TextSpan::new(start, end));
    }
    segments
}

/// The offset just past `closer`.
fn find_closer(
    bytes: &[u8],
    from: usize,
    end: usize,
    closer: &[u8],
    quoted: bool,
) -> Option<usize> {
    let mut at = from;
    while at < end {
        match bytes[at] {
            quote @ (b'\'' | b'"') if quoted => {
                at += 1;
                while at < end && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            _ if bytes[at..end].starts_with(closer) => return Some(at + closer.len()),
            _ => at += 1,
        }
    }
    None
}

/// Content spans of `'...'` and `"..."` strings that look like identifiers.
fn gather_string_arguments(call_text: &str) -> Vec<TextSpan> {
    let mut arguments = Vec::new();
    let mut characters = call_text.char_indices();
    while let Some((_, character)) = characters.next() {
        if character != '\'' && character != '"' {
            continue;
        }
        let quote = character;
        let content_start = characters.offset();
        let mut escaped = false;
        for (offset, inner) in characters.by_ref() {
            if escaped {
                escaped = false;
            } else if inner == '\\' {
                escaped = true;
            } else if inner == quote {
                let content = &call_text[content_start..offset];
                if looks_like_identifier(content) {
                    arguments.push(TextSpan::new(content_start, offset));
                }
                break;
            }
        }
    }
    arguments
}

fn looks_like_identifier(text: &str) -> bool {
    let starts_well = text.starts_with(|c: char| c.is_alphabetic() || c == '_');
    starts_well && text.chars().all(|c| is_identifier_char(c) || c == '.')
}

fn is_identifier_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

fn is_whole_word(text: &str, start: usize, length: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[start + length..].chars().next();
    !before.is_some_and(is_identifier_char) && !after.is_some_and(is_identifier_char)
}
