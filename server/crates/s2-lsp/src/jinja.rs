//! What the cursor is on inside a `{{ ... }}` or `{% ... %}` of a template.

use s2_sourcemap::TextSpan;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JinjaSpot {
    pub expression: TextSpan,
    /// The first call of the expression, e.g. `generate_hub` in
    /// `{{ generate_hub('x') }}`.
    pub outer_call: Option<String>,
    /// The innermost call whose parentheses hold the cursor.
    pub call: Option<String>,
    /// The string arguments of `call`, in order.
    pub arguments: Vec<String>,
    /// The string literal under the cursor, without quotes.
    pub string: Option<String>,
    /// The name under the cursor, outside strings.
    pub identifier: Option<String>,
}

/// `None` outside Jinja.
pub fn find_jinja_spot(template: &str, offset: usize) -> Option<JinjaSpot> {
    let expression = find_jinja_expression(template, offset)?;
    let text = &template[expression.start..expression.end];
    let cursor = offset - expression.start;
    let scan = scan_expression(text, cursor);
    Some(JinjaSpot {
        expression,
        outer_call: scan.outer_call,
        arguments: scan
            .call_open
            .map(|open| gather_string_arguments(text, open))
            .unwrap_or_default(),
        call: scan.call,
        string: scan.string,
        identifier: find_identifier(text, cursor),
    })
}

fn find_jinja_expression(template: &str, offset: usize) -> Option<TextSpan> {
    let before = template.get(..offset)?;
    let open = before
        .rfind("{{")
        .into_iter()
        .chain(before.rfind("{%"))
        .max()?;
    let closed_before = before[open..].contains("}}") || before[open..].contains("%}");
    if closed_before {
        return None;
    }
    let after = &template[open + 2..];
    let close = [after.find("}}"), after.find("%}")]
        .into_iter()
        .flatten()
        .min()?;
    let end = open + 2 + close;
    (offset <= end).then(|| TextSpan::new(open + 2, end))
}

#[derive(Default)]
struct Scan {
    outer_call: Option<String>,
    call: Option<String>,
    /// Offset of the `(` of `call`.
    call_open: Option<usize>,
    string: Option<String>,
}

fn scan_expression(text: &str, cursor: usize) -> Scan {
    let bytes = text.as_bytes();
    let mut scan = Scan::default();
    let mut calls: Vec<(Option<String>, usize)> = Vec::new();
    let mut index = 0;
    let mut cursor_passed = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if index >= cursor && !cursor_passed {
            cursor_passed = true;
            record_call(&mut scan, &calls);
        }
        match byte {
            b'\'' | b'"' => {
                let end = text[index + 1..]
                    .find(byte as char)
                    .map_or(text.len(), |found| index + 1 + found);
                if index < cursor && cursor <= end {
                    cursor_passed = true;
                    scan.string = Some(text[index + 1..end].to_string());
                    record_call(&mut scan, &calls);
                }
                index = end + 1;
                continue;
            }
            b'(' => {
                let name = find_name_before(text, index);
                if scan.outer_call.is_none() {
                    scan.outer_call.clone_from(&name);
                }
                calls.push((name, index));
            }
            b')' => {
                calls.pop();
            }
            _ => {}
        }
        index += 1;
    }
    if !cursor_passed {
        record_call(&mut scan, &calls);
    }
    scan
}

fn record_call(scan: &mut Scan, calls: &[(Option<String>, usize)]) {
    if scan.call.is_some() {
        return;
    }
    if let Some((name, open)) = calls.last() {
        scan.call.clone_from(name);
        scan.call_open = Some(*open);
    }
}

fn find_name_before(text: &str, open: usize) -> Option<String> {
    let before = text[..open].trim_end();
    let name: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    (!name.is_empty()).then_some(name)
}

/// The string literals directly inside the parentheses opened at `open`.
fn gather_string_arguments(text: &str, open: usize) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut arguments = Vec::new();
    let mut depth = 0;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            quote @ (b'\'' | b'"') => {
                let end = text[index + 1..]
                    .find(quote as char)
                    .map_or(text.len(), |found| index + 1 + found);
                if depth <= 2 {
                    arguments.push(text[index + 1..end].to_string());
                }
                index = end;
            }
            _ => {}
        }
        index += 1;
    }
    arguments
}

fn find_identifier(text: &str, cursor: usize) -> Option<String> {
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    let start = text[..cursor]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_name(*c))
        .last()
        .map_or(cursor, |(index, _)| index);
    let end = text[cursor..]
        .char_indices()
        .find(|(_, c)| !is_name(*c))
        .map_or(text.len(), |(index, _)| cursor + index);
    let name = &text[start..end];
    let in_string = text[..start].matches(['\'', '"']).count() % 2 == 1;
    (!name.is_empty() && !in_string).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(template: &str, marker: &str) -> JinjaSpot {
        let offset = template.find(marker).unwrap() + 1;
        find_jinja_spot(template, offset).unwrap()
    }

    #[test]
    fn ref_argument_is_found_with_its_call() {
        let found = spot("select * from {{ ref('orders') }}", "orders");
        assert_eq!(found.call.as_deref(), Some("ref"));
        assert_eq!(found.arguments, ["orders"]);
        assert_eq!(found.string.as_deref(), Some("orders"));
    }

    #[test]
    fn source_has_both_arguments() {
        let found = spot("from {{ source('raw', 'orders') }}", "orders");
        assert_eq!(found.call.as_deref(), Some("source"));
        assert_eq!(found.arguments, ["raw", "orders"]);
    }

    #[test]
    fn strings_in_a_list_argument_belong_to_the_macro_call() {
        let found = spot("{{ import_dependencies(['a', 'raw.b']) }}", "raw.b");
        assert_eq!(found.call.as_deref(), Some("import_dependencies"));
        assert_eq!(found.string.as_deref(), Some("raw.b"));
    }

    #[test]
    fn macro_name_is_an_identifier_outside_strings() {
        let found = spot("{{ row_rank('a', 'b') }} as rn", "row_rank");
        assert_eq!(found.identifier.as_deref(), Some("row_rank"));
        assert_eq!(found.outer_call.as_deref(), Some("row_rank"));
        assert_eq!(found.string, None);
    }

    #[test]
    fn plain_sql_is_not_jinja() {
        let template = "select a from {{ ref('x') }} where b = 1";
        let offset = template.find("where").unwrap();
        assert_eq!(find_jinja_spot(template, offset), None);
    }
}
