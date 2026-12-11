//! The project's import macro as a model calls it: one `{{ import_inputs([…]) }}` with
//! a list written out. Found in the template, read for where its entries go, and written
//! when the model has none yet.

use s2_draft::{Closing, TagKind, scan_jinja};
use s2_sql::TextSpan;

use super::candidates::{Chain, Rewrite};
use super::project_file::{ENTRIES_PLACE, ImportSettings};

/// The list of a call, as the file writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListShape {
    /// The `[`.
    pub open: usize,
    /// Each entry, from its first to its last character.
    pub items: Vec<TextSpan>,
    /// The comma after the last entry, when the list has one.
    pub trailing_comma: Option<usize>,
    pub many_lines: bool,
}

/// What follows the call: the model's own CTEs, a `select`, or something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    Comma,
    Select,
    Other,
}

/// Why dbt S2 does not add to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotKnown {
    Trims,
    NotAList,
    SomethingBefore,
    NeitherCommaNorSelect,
    More,
}

impl NotKnown {
    /// The reason, as the report words it.
    pub fn describe(self, macro_name: &str) -> String {
        match self {
            NotKnown::NotAList => format!(
                "the call of {macro_name} is not a list written out: dbt S2 does not add to it"
            ),
            NotKnown::Trims => format!(
                "the call of {macro_name} trims white space with `-`: dbt S2 does not add to it"
            ),
            NotKnown::SomethingBefore => format!(
                "something stands before the call of {macro_name}: dbt S2 does not add to it"
            ),
            NotKnown::NeitherCommaNorSelect => format!(
                "the call of {macro_name} is followed by neither `,` nor `select`: dbt S2 does not add to it"
            ),
            NotKnown::More => format!(
                "the model calls {macro_name} more than once: dbt S2 does not add to it"
            ),
        }
    }
}

/// A call of the macro found in the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub tag: TextSpan,
    pub list: ListShape,
    pub after: After,
    /// The `,` after the call, when one follows it.
    pub comma: Option<usize>,
}

/// The `{{ … }}` tags of the template that call the macro.
pub(crate) fn find_call_tags(template: &str, macro_name: &str) -> Vec<TextSpan> {
    scan_jinja(template)
        .tags
        .into_iter()
        .filter(|tag| tag.kind == TagKind::Expression && tag.closing == Closing::Closed)
        .filter(|tag| {
            let inner = template[tag.inner.start..tag.inner.end].trim_start();
            inner
                .strip_prefix(macro_name)
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        })
        .map(|tag| tag.span)
        .collect()
}

/// The call at `tag`, when it is of the known shape: no `-` signs, one argument that is
/// a list written out, a `,` or a `select` after it.
pub(crate) fn read_call(
    template: &str,
    tag: TextSpan,
    macro_name: &str,
) -> Result<Call, NotKnown> {
    let written = &template[tag.start..tag.end];
    let marks = written.starts_with("{{-")
        || written.starts_with("{{+")
        || written.ends_with("-}}")
        || written.ends_with("+}}");
    if marks {
        return Err(NotKnown::Trims);
    }
    let inner_start = tag.start + 2;
    let inner_end = tag.end - 2;
    let inner = &template[inner_start..inner_end];
    let after_name =
        inner.find(macro_name).ok_or(NotKnown::NotAList)? + macro_name.len();
    let open_paren = inner_start
        + after_name
        + inner[after_name..].find('(').ok_or(NotKnown::NotAList)?;
    let list = read_list(template, open_paren + 1, inner_end)?;
    let (after, at) = read_after(template, tag.end);
    let comma = (after == After::Comma).then_some(at);
    Ok(Call {
        tag,
        list,
        after,
        comma,
    })
}

/// The list in `template[from..to]` that is the whole of what stands between the
/// parentheses of the call.
fn read_list(template: &str, from: usize, to: usize) -> Result<ListShape, NotKnown> {
    let text = &template[from..to];
    let open = from + (text.len() - text.trim_start().len());
    if !template[open..].starts_with('[') {
        return Err(NotKnown::NotAList);
    }
    let close = find_close(template, open, to).ok_or(NotKnown::NotAList)?;
    let rest = template[close + 1..to].trim();
    if rest != ")" {
        return Err(NotKnown::NotAList);
    }
    let mut items = Vec::new();
    let mut start = open + 1;
    let mut trailing_comma = None;
    for comma in find_commas(template, open + 1, close) {
        push_item(template, start, comma, &mut items);
        trailing_comma = Some(comma);
        start = comma + 1;
    }
    let before = items.len();
    push_item(template, start, close, &mut items);
    if items.len() == before {
        // Nothing after the last comma: that comma is a trailing one.
    } else {
        trailing_comma = None;
    }
    Ok(ListShape {
        open,
        items,
        trailing_comma,
        many_lines: template[open..close].contains('\n'),
    })
}

fn push_item(template: &str, from: usize, to: usize, items: &mut Vec<TextSpan>) {
    let text = &template[from..to];
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let start = from + (text.len() - text.trim_start().len());
    items.push(TextSpan::new(start, start + trimmed.len()));
}

/// The `]` that closes the `[` at `open`, outside quotes.
fn find_close(template: &str, open: usize, to: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (offset, character) in template[open..to].char_indices() {
        match (quote, character) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '[' | '{' | '(') => depth += 1,
            (None, ']' | '}' | ')') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// The commas of the first level inside `template[from..to]`, outside quotes.
fn find_commas(template: &str, from: usize, to: usize) -> Vec<usize> {
    let mut commas = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (offset, character) in template[from..to].char_indices() {
        match (quote, character) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '[' | '{' | '(') => depth += 1,
            (None, ']' | '}' | ')') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => commas.push(from + offset),
            _ => {}
        }
    }
    commas
}

/// What the file writes after the end of the tag, past white space and comments, and
/// where.
fn read_after(template: &str, from: usize) -> (After, usize) {
    let mut rest = &template[from..];
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, tail)| tail);
        } else if let Some(after) = rest.strip_prefix("{#") {
            rest = after.split_once("#}").map_or("", |(_, tail)| tail);
        } else {
            break;
        }
    }
    let at = template.len() - rest.len();
    let lower = rest.get(..6).unwrap_or(rest).to_ascii_lowercase();
    let after = if rest.starts_with(',') {
        After::Comma
    } else if lower.starts_with("select")
        && !rest[6..].starts_with(|character: char| {
            character.is_alphanumeric() || character == '_'
        })
    {
        After::Select
    } else {
        After::Other
    };
    (after, at)
}

/// How one input is written as an entry of the list.
pub(crate) fn write_entry(
    imports: &ImportSettings,
    input: &super::dbt_call::Input,
) -> String {
    use super::dbt_call::Input;
    match input {
        Input::Ref(model) => imports
            .entries
            .reference
            .as_deref()
            .unwrap_or(DEFAULT_REF_ENTRY)
            .replace("{model}", model),
        Input::Source { source, table } => imports
            .entries
            .source
            .as_deref()
            .unwrap_or(DEFAULT_SOURCE_ENTRY)
            .replace("{table}", table)
            .replace("{source}", source),
    }
}

pub(crate) const DEFAULT_REF_ENTRY: &str = r#"{"input": "{model}"}"#;
pub(crate) const DEFAULT_SOURCE_ENTRY: &str =
    r#"{"input": "{table}", "source": "{source}"}"#;

/// The edits that add the entries to the list of a call, each entry written once, in
/// the order of its number.
pub(crate) fn add_entries(
    template: &str,
    list: &ListShape,
    entries: &[(usize, String)],
    indent_of: impl Fn(usize) -> String,
) -> Vec<Rewrite> {
    let mut written = Vec::new();
    let Some(last) = list.items.last() else {
        let at = TextSpan::new(list.open + 1, list.open + 1);
        return entries
            .iter()
            .map(|(order, entry)| {
                let chain = Chain {
                    order: *order,
                    head: String::new(),
                    between: ", ".to_string(),
                    tail: String::new(),
                };
                Rewrite::chained(at, entry.clone(), chain)
            })
            .collect();
    };
    let _ = template;
    if list.many_lines {
        let indent = indent_of(last.start);
        match list.trailing_comma {
            Some(comma) => {
                let at = TextSpan::new(comma + 1, comma + 1);
                for (order, entry) in entries {
                    let chain = Chain {
                        order: *order,
                        head: format!("\n{indent}"),
                        between: format!("\n{indent}"),
                        tail: String::new(),
                    };
                    written.push(Rewrite::chained(at, format!("{entry},"), chain));
                }
            }
            None => {
                let at = TextSpan::new(last.end, last.end);
                written.push(Rewrite::replace(at, ","));
                for (order, entry) in entries {
                    let chain = Chain {
                        order: *order,
                        head: format!("\n{indent}"),
                        between: format!(",\n{indent}"),
                        tail: String::new(),
                    };
                    written.push(Rewrite::chained(at, entry.clone(), chain));
                }
            }
        }
        return written;
    }
    match list.trailing_comma {
        Some(comma) => {
            let at = TextSpan::new(comma + 1, comma + 1);
            for (order, entry) in entries {
                let chain = Chain {
                    order: *order,
                    head: " ".to_string(),
                    between: ", ".to_string(),
                    tail: ",".to_string(),
                };
                written.push(Rewrite::chained(at, entry.clone(), chain));
            }
        }
        None => {
            let at = TextSpan::new(last.end, last.end);
            for (order, entry) in entries {
                let chain = Chain {
                    order: *order,
                    head: ", ".to_string(),
                    between: ", ".to_string(),
                    tail: String::new(),
                };
                written.push(Rewrite::chained(at, entry.clone(), chain));
            }
        }
    }
    written
}

/// A call that is not there yet: the project's layout with an entry on each line of
/// `{entries}`, and what follows it.
pub(crate) struct NewCall {
    prefix: String,
    suffix: String,
    indent: String,
}

impl NewCall {
    pub fn plan(imports: &ImportSettings, macro_name: &str) -> NewCall {
        let default = format!("{{{{ {macro_name}([\n    {ENTRIES_PLACE}\n]) }}}}");
        let layout = imports.call.clone().unwrap_or(default);
        let layout = layout.trim_end_matches('\n');
        let lines: Vec<&str> = layout.split('\n').collect();
        let place = lines
            .iter()
            .position(|line| line.trim() == ENTRIES_PLACE)
            .unwrap_or(0);
        let indent_length = lines[place].len() - lines[place].trim_start().len();
        NewCall {
            prefix: lines[..place]
                .iter()
                .map(|line| format!("{line}\n"))
                .collect(),
            suffix: lines[place + 1..].join("\n"),
            indent: lines[place][..indent_length].to_string(),
        }
    }

    /// The chain that writes the call, its entries, and what comes after it.
    pub fn chain(&self, order: usize, then: &str) -> Chain {
        Chain {
            order,
            head: self.prefix.clone(),
            between: "\n".to_string(),
            tail: format!("\n{}{then}", self.suffix),
        }
    }

    pub fn write_entry_line(&self, entry: &str) -> String {
        format!("{}{entry},", self.indent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call_of(template: &str) -> Result<Call, NotKnown> {
        let tags = find_call_tags(template, "import_inputs");
        assert_eq!(tags.len(), 1, "{template}");
        read_call(template, tags[0], "import_inputs")
    }

    #[test]
    fn the_many_line_call_of_the_team_is_read_with_its_entries() {
        let template = "{{\n    import_inputs(\n        [\n            {\"input\": \"a\"},\n            {\"input\": \"b\", \"source\": \"s\"},\n        ]\n    )\n}},\n\no as (";
        let call = call_of(template).unwrap();
        assert_eq!(call.after, After::Comma);
        assert!(call.list.many_lines);
        assert_eq!(call.list.items.len(), 2);
        assert!(call.list.trailing_comma.is_some());
        assert_eq!(
            &template[call.list.items[1].start..call.list.items[1].end],
            "{\"input\": \"b\", \"source\": \"s\"}"
        );
    }

    #[test]
    fn a_one_line_call_with_bare_strings_is_read() {
        let call = call_of("{{ import_inputs([\"a\", \"b\"]) }}\n\nselect 1").unwrap();
        assert_eq!(call.after, After::Select);
        assert!(!call.list.many_lines);
        assert_eq!(call.list.items.len(), 2);
        assert_eq!(call.list.trailing_comma, None);
    }

    #[test]
    fn a_call_that_is_not_a_list_written_out_is_not_known() {
        assert_eq!(
            call_of("{{ import_inputs(inputs) }},\n\nx as (select 1)"),
            Err(NotKnown::NotAList)
        );
        assert_eq!(
            call_of("{{ import_inputs([\"a\"] + more) }},\n\nx as (select 1)"),
            Err(NotKnown::NotAList)
        );
        assert_eq!(
            call_of("{{- import_inputs([\"a\"]) }},\n\nx as (select 1)"),
            Err(NotKnown::Trims)
        );
    }

    #[test]
    fn what_follows_the_call_is_a_comma_a_select_or_something_else() {
        let after = |tail: &str| {
            call_of(&format!("{{{{ import_inputs([\"a\"]) }}}}{tail}"))
                .unwrap()
                .after
        };
        assert_eq!(after(",\nx as (select 1)"), After::Comma);
        assert_eq!(after("\n-- note\nselect 1"), After::Select);
        assert_eq!(after("\nselect_all as (select 1)"), After::Other);
        assert_eq!(after("\nfrom t"), After::Other);
    }
}
