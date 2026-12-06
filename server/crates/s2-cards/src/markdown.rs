//! Markdown pieces and the limits every card shares.

use crate::facts::Linked;

/// A list of columns is complete up to this many, so it answers "does it have this
/// column?".
const LISTED_COLUMNS: usize = 12;
/// Every other list.
const LISTED_ITEMS: usize = 5;
const CODE_LINES: usize = 3;
const DESCRIPTION_CHARS: usize = 160;
pub(crate) const MAX_CARD_LINES: usize = 12;

/// `a, b, c, +2 more`: twelve, then how many more.
pub(crate) fn list_columns(entries: &[String]) -> String {
    let mut shown: Vec<String> = entries.iter().take(LISTED_COLUMNS).cloned().collect();
    if entries.len() > LISTED_COLUMNS {
        shown.push(format!("+{} more", entries.len() - LISTED_COLUMNS));
    }
    shown.join(", ")
}

/// The first five, and how many more there are.
pub(crate) fn limit_to_five<T>(items: &[T]) -> (&[T], usize) {
    let shown = items.len().min(LISTED_ITEMS);
    (&items[..shown], items.len() - shown)
}

/// `[a], [b], +2 more`
pub(crate) fn inline_list(items: &[String]) -> String {
    let (shown, more) = limit_to_five(items);
    let mut parts = shown.to_vec();
    if more > 0 {
        parts.push(format!("+{more} more"));
    }
    parts.join(", ")
}

/// `- a` lines, at most `room` of them counting the `- +N more` line.
pub(crate) fn bullet_list(items: &[String], room: usize) -> Vec<String> {
    let (five, _) = limit_to_five(items);
    let mut shown = five.len().min(room);
    if shown < items.len() {
        shown = shown.min(room.saturating_sub(1));
    }
    let mut lines: Vec<String> = items[..shown]
        .iter()
        .map(|item| format!("- {item}"))
        .collect();
    if shown < items.len() {
        lines.push(format!("- +{} more", items.len() - shown));
    }
    lines
}

/// At most three lines, then ` …`; indentation kept relative to the lines after the
/// first.
pub(crate) fn shorten_code(code: &str) -> String {
    let lines: Vec<&str> = code.trim_matches('\n').lines().collect();
    let indent = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut kept: Vec<String> = lines
        .iter()
        .take(CODE_LINES)
        .enumerate()
        .map(|(index, line)| match index {
            0 => line.trim().to_string(),
            _ => line
                .get(indent..)
                .unwrap_or(line.trim())
                .trim_end()
                .to_string(),
        })
        .collect();
    if lines.len() > CODE_LINES
        && let Some(last) = kept.last_mut()
    {
        last.push_str(" …");
    }
    kept.join("\n")
}

/// A fence longer than any run of backticks inside the code.
pub(crate) fn fence_sql(code: &str) -> String {
    let shortened = shorten_code(code);
    let longest = shortened
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}sql\n{shortened}\n{fence}")
}

/// The first paragraph on one line, at most 160 characters, cut at a word.
pub(crate) fn cut_description(text: &str) -> Option<String> {
    let first = text
        .trim()
        .split("\n\n")
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if first.is_empty() {
        return None;
    }
    if first.chars().count() <= DESCRIPTION_CHARS {
        return Some(escape_paragraph(&first));
    }
    let room = DESCRIPTION_CHARS - " …".chars().count();
    let mut kept = String::new();
    for word in first.split(' ') {
        let longer = match kept.is_empty() {
            true => word.chars().count(),
            false => kept.chars().count() + 1 + word.chars().count(),
        };
        if longer > room {
            break;
        }
        if !kept.is_empty() {
            kept.push(' ');
        }
        kept.push_str(word);
    }
    if kept.is_empty() {
        kept = first.chars().take(room).collect();
    }
    let kept = kept.trim_end_matches([',', ';', ':']);
    Some(format!("{} …", escape_paragraph(kept)))
}

/// Text from a repository can make no link, bold, code or HTML of its own.
pub(crate) fn escape(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut escaped = String::with_capacity(text.len());
    for (index, &c) in chars.iter().enumerate() {
        let special = match c {
            '\\' | '*' | '`' | '[' | ']' | '<' | '~' => true,
            '_' => !is_inside_word(&chars, index),
            _ => false,
        };
        if special {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// An underscore whose run has a letter or digit on both sides cannot emphasize.
fn is_inside_word(chars: &[char], index: usize) -> bool {
    let start = chars[..index].iter().rposition(|c| *c != '_');
    let end = chars[index..].iter().position(|c| *c != '_');
    let is_word = |c: char| c.is_alphanumeric();
    match (start, end) {
        (Some(start), Some(end)) => {
            is_word(chars[start]) && is_word(chars[index + end])
        }
        _ => false,
    }
}

/// As [`escape`], and a paragraph cannot start a heading, a quote or a list.
pub(crate) fn escape_paragraph(text: &str) -> String {
    let escaped = escape(text);
    let digits = escaped.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && escaped[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &escaped[..digits], &escaped[digits..]);
    }
    match escaped.starts_with(['#', '>', '-', '+', '=']) {
        true => format!("\\{escaped}"),
        false => escaped,
    }
}

/// A sentence of the server whose backticks quote names: a name stays code whatever
/// the repository wrote in it, and the words between the names make no markup.
pub(crate) fn escape_sentence(sentence: &str) -> String {
    let on_one_line = sentence.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut written = String::with_capacity(on_one_line.len());
    for (index, part) in on_one_line.split('`').enumerate() {
        match index {
            0 => written.push_str(&escape_paragraph(part)),
            _ if index % 2 == 1 => {
                written.push('`');
                written.push_str(part);
                written.push('`');
            }
            _ => written.push_str(&escape(part)),
        }
    }
    written
}

/// Shorter values would cut ordinary words.
const SHORTEST_HIDDEN_VALUE: usize = 4;

/// A value no card shows, and what stands in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenValue {
    pub value: String,
    pub shown_as: String,
}

/// `markdown` with each value replaced where it stands as written, on one line (a
/// description is cut to one) or escaped, as a whole token: a value that begins or ends
/// with a letter, a digit or `_` is not touched inside a longer word or name.
pub fn hide_values(markdown: &str, hidden: &[HiddenValue]) -> String {
    let mut forms: Vec<(String, &str)> = Vec::new();
    for entry in hidden {
        let value = entry.value.trim();
        if value.chars().count() < SHORTEST_HIDDEN_VALUE {
            continue;
        }
        let on_one_line = value.split_whitespace().collect::<Vec<_>>().join(" ");
        for form in [
            escape(value),
            escape(&on_one_line),
            on_one_line,
            value.to_string(),
        ] {
            forms.push((form, entry.shown_as.as_str()));
        }
    }
    forms.sort_by_key(|(form, _)| std::cmp::Reverse(form.len()));
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut shown = String::with_capacity(markdown.len());
    let mut rest = markdown;
    let mut before: Option<char> = None;
    while let Some(next) = rest.chars().next() {
        let found = forms.iter().find(|(form, _)| {
            let Some(after) = rest.strip_prefix(form.as_str()) else {
                return false;
            };
            let starts_in_a_word =
                form.starts_with(is_word) && before.is_some_and(is_word);
            let ends_in_a_word = form.ends_with(is_word) && after.starts_with(is_word);
            !starts_in_a_word && !ends_in_a_word
        });
        match found {
            Some((form, shown_as)) => {
                shown.push_str(shown_as);
                before = form.chars().next_back();
                rest = &rest[form.len()..];
            }
            None => {
                shown.push(next);
                before = Some(next);
                rest = &rest[next.len_utf8()..];
            }
        }
    }
    shown
}

/// `[text](target)`, or the text alone when there is nowhere to go.
pub(crate) fn link(linked: &Linked) -> String {
    let text = escape(&linked.text);
    match &linked.target {
        Some(target) => format!("[{text}]({})", encode_target(target)),
        None => text,
    }
}

fn encode_target(target: &str) -> String {
    let mut encoded = String::with_capacity(target.len());
    for c in target.chars() {
        match c {
            ' ' => encoded.push_str("%20"),
            '(' => encoded.push_str("%28"),
            ')' => encoded.push_str("%29"),
            '<' => encoded.push_str("%3C"),
            '>' => encoded.push_str("%3E"),
            _ => encoded.push(c),
        }
    }
    encoded
}

/// `[text](target)` becomes `[text]`; code blocks are left alone.
pub fn strip_link_targets(markdown: &str) -> String {
    let mut stripped = String::with_capacity(markdown.len());
    let mut in_code = false;
    for line in markdown.split_inclusive('\n') {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        match in_code || line.starts_with("```") {
            true => stripped.push_str(line),
            false => stripped.push_str(&strip_line(line)),
        }
    }
    stripped
}

fn strip_line(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut kept = String::with_capacity(line.len());
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        kept.push(c);
        index += 1;
        match c {
            '\\' if index < chars.len() => {
                kept.push(chars[index]);
                index += 1;
            }
            ']' if chars.get(index) == Some(&'(') => {
                let end = chars[index..].iter().position(|c| *c == ')');
                if let Some(end) = end {
                    index += end + 1;
                }
            }
            _ => {}
        }
    }
    kept
}

pub(crate) fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    match count {
        1 => one,
        _ => many,
    }
}

/// `1 column`, `3 columns`
pub(crate) fn count_of(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", plural(count, one, many))
}

/// `12,400`
pub(crate) fn group_digits(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

pub(crate) fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `a`, `a and b`, `a, b and c`
pub(crate) fn join_with_and(items: &[String]) -> String {
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// Paragraphs of lines; empty paragraphs are left out.
#[derive(Debug, Default)]
pub(crate) struct CardText {
    paragraphs: Vec<Vec<String>>,
}

impl CardText {
    pub(crate) fn new(first_line: String) -> CardText {
        CardText {
            paragraphs: vec![vec![first_line]],
        }
    }

    pub(crate) fn add_paragraph(&mut self, lines: Vec<String>) {
        if !lines.is_empty() {
            self.paragraphs.push(lines);
        }
    }

    pub(crate) fn add_line(&mut self, line: String) {
        self.add_paragraph(vec![line]);
    }

    /// Lines a person reads: no blank lines, no fences.
    pub(crate) fn count_lines(&self) -> usize {
        self.paragraphs
            .iter()
            .flatten()
            .flat_map(|lines| lines.lines())
            .filter(|line| !line.starts_with("```"))
            .count()
    }

    pub(crate) fn finish(self) -> String {
        let paragraphs: Vec<String> = self
            .paragraphs
            .into_iter()
            .map(|lines| lines.join("\n"))
            .collect();
        format!("{}\n", paragraphs.join("\n\n"))
    }
}

/// `**name** · fact · fact`, facts that are not known left out.
pub(crate) fn first_line(bold: &str, rest: &str, facts: Vec<String>) -> String {
    let mut parts = vec![format!("**{}**{rest}", escape(bold))];
    parts.extend(facts.into_iter().filter(|fact| !fact.is_empty()));
    parts.join(" · ")
}
