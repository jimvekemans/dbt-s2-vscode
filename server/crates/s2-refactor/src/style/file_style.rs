//! How the file writes: the case of its SQL words, its indent unit and where it puts
//! its commas. Text the refactor writes follows the file it is in.

use s2_draft::scan_jinja;

use super::options::{CommaPreference, IndentPreference};
use super::project_file::StyleSettings;

/// The case of the SQL words of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordCase {
    Lower,
    Upper,
}

impl WordCase {
    /// A SQL word, or several, as the file writes its words.
    pub fn write(self, words: &str) -> String {
        match self {
            WordCase::Lower => words.to_lowercase(),
            WordCase::Upper => words.to_uppercase(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommaPosition {
    /// `a,` at the end of the line.
    Trailing,
    /// `, a` at the start of the next.
    Leading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileStyle {
    pub words: WordCase,
    /// One level of indent: four spaces when the file has none.
    pub indent: String,
    pub comma: CommaPosition,
}

/// Words that every query has; the file's case is the case it writes them in.
const SQL_WORDS: [&str; 24] = [
    "select", "from", "where", "join", "inner", "left", "right", "on", "and", "or",
    "as", "group", "by", "order", "case", "when", "then", "else", "end", "with",
    "union", "having", "limit", "not",
];

impl FileStyle {
    /// How the file writes, where `style.sql_case.keywords` and `style.layout` do not
    /// say how it should: what they say wins over what the file has.
    pub fn resolve(template: &str, settings: &StyleSettings) -> FileStyle {
        let detected = FileStyle::detect(template);
        FileStyle {
            words: settings.sql_case.keywords.apply_to(detected.words),
            indent: match settings.layout.indent {
                IndentPreference::FollowFile => detected.indent,
                IndentPreference::Spaces(width) => " ".repeat(usize::from(width)),
                IndentPreference::Tab => "\t".to_string(),
            },
            comma: match settings.layout.commas {
                CommaPreference::FollowFile => detected.comma,
                CommaPreference::Trailing => CommaPosition::Trailing,
                CommaPreference::Leading => CommaPosition::Leading,
            },
        }
    }

    pub fn detect(template: &str) -> FileStyle {
        let sql = blank_jinja_and_strings(template, TagEnd::Blank);
        FileStyle {
            words: detect_word_case(&sql),
            indent: detect_indent(&sql),
            comma: detect_comma_position(&blank_jinja_and_strings(
                template,
                TagEnd::Marked,
            )),
        }
    }
}

/// What a blanked tag leaves of its last character.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TagEnd {
    Blank,
    /// A mark, so that the comma in `}},` ends a line instead of starting one.
    Marked,
}

/// The template with its tags and its text values replaced by spaces, so that what
/// is left is the SQL the file writes itself.
fn blank_jinja_and_strings(template: &str, tag_end: TagEnd) -> String {
    let mut bytes = template.as_bytes().to_vec();
    for tag in scan_jinja(template).tags {
        let end = tag.span.end.min(template.len());
        bytes[tag.span.start..end].fill(b' ');
        if tag_end == TagEnd::Marked && end > tag.span.start {
            bytes[end - 1] = b'x';
        }
    }
    let mut quote: Option<u8> = None;
    for byte in &mut bytes {
        match (quote, *byte) {
            (Some(open), found) if found == open => {
                quote = None;
                *byte = b' ';
            }
            (Some(_), b'\n') => quote = None,
            (Some(_), _) => *byte = b' ',
            (None, b'\'' | b'"') => {
                quote = Some(*byte);
                *byte = b' ';
            }
            _ => {}
        }
    }
    // Only ASCII was overwritten, with ASCII spaces: the text is still UTF-8.
    String::from_utf8_lossy(&bytes).into_owned()
}

fn detect_word_case(sql: &str) -> WordCase {
    let (mut lower, mut upper) = (0, 0);
    for word in
        sql.split(|character: char| !character.is_alphanumeric() && character != '_')
    {
        if !SQL_WORDS.contains(&word.to_lowercase().as_str()) {
            continue;
        }
        if word == word.to_lowercase() {
            lower += 1;
        } else if word == word.to_uppercase() {
            upper += 1;
        }
    }
    match upper > lower {
        true => WordCase::Upper,
        false => WordCase::Lower,
    }
}

/// The step by which the file indents most often, deeper than the line before.
fn detect_indent(sql: &str) -> String {
    let lines: Vec<&str> = sql.lines().filter(|line| !line.trim().is_empty()).collect();
    let tabs = lines.iter().filter(|line| line.starts_with('\t')).count();
    let spaces = lines.iter().filter(|line| line.starts_with(' ')).count();
    if tabs > spaces {
        return "\t".to_string();
    }
    let indent_of = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let mut steps: std::collections::BTreeMap<usize, usize> = Default::default();
    for pair in lines.windows(2) {
        let (before, after) = (indent_of(pair[0]), indent_of(pair[1]));
        if after > before {
            *steps.entry(after - before).or_default() += 1;
        }
    }
    let usual = steps
        .iter()
        .max_by_key(|(step, count)| (**count, std::cmp::Reverse(**step)))
        .map(|(step, _)| *step);
    " ".repeat(usual.unwrap_or(4))
}

fn detect_comma_position(sql: &str) -> CommaPosition {
    let (mut leading, mut trailing) = (0, 0);
    for line in sql.lines() {
        let line = line.split("--").next().unwrap_or_default().trim();
        if line.starts_with(',') {
            leading += 1;
        } else if line.ends_with(',') {
            trailing += 1;
        }
    }
    match leading > trailing {
        true => CommaPosition::Leading,
        false => CommaPosition::Trailing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::options::CasePreference;

    #[test]
    fn a_file_writes_its_sql_words_in_lower_case_unless_it_writes_them_in_upper_case() {
        assert_eq!(
            FileStyle::detect("select a from t where a = 1").words,
            WordCase::Lower
        );
        assert_eq!(
            FileStyle::detect("SELECT a FROM t WHERE a = 1").words,
            WordCase::Upper
        );
        assert_eq!(FileStyle::detect("").words, WordCase::Lower);
        // Words in a text value and in Jinja are not the file's words.
        let template =
            "select 'SELECT FROM WHERE', a from {{ ref('FROM') }} where a > 1";
        assert_eq!(FileStyle::detect(template).words, WordCase::Lower);
    }

    #[test]
    fn the_indent_is_the_step_the_file_makes_most_often_and_four_spaces_when_it_has_none()
     {
        assert_eq!(FileStyle::detect("select 1").indent, "    ");
        assert_eq!(
            FileStyle::detect("with a as (\n  select 1\n)\nselect 1").indent,
            "  "
        );
        let tabs = "with a as (\n\tselect 1\n)\nselect 1";
        assert_eq!(FileStyle::detect(tabs).indent, "\t");
        let aligned = "select a,\n       b\nfrom (\n    select 1\n) as t";
        assert_eq!(FileStyle::detect(aligned).indent, "    ");
    }

    #[test]
    fn commas_are_leading_when_the_file_leads_with_them() {
        let leading = "{{ imports([]) }}\n, orders as (\n    select 1\n)\n, final as (\n    select 2\n)";
        assert_eq!(FileStyle::detect(leading).comma, CommaPosition::Leading);
        let trailing = "with a as (\n    select 1\n),\nb as (\n    select 2\n),\nc as (\n    select 3\n)";
        assert_eq!(FileStyle::detect(trailing).comma, CommaPosition::Trailing);
        assert_eq!(FileStyle::detect("select 1").comma, CommaPosition::Trailing);
    }

    #[test]
    fn the_comma_right_after_a_call_is_a_trailing_comma() {
        let call = "{{\n    import_inputs(\n        [\n            {\"input\": \"a\"},\n        ]\n    )\n}},\n\npaid as (\n    select 1\n)\n\nselect * from paid";
        assert_eq!(FileStyle::detect(call).comma, CommaPosition::Trailing);
        let one_line = "{{ import_inputs([\"a\"]) }},\n\npaid as (\n    select 1\n)";
        assert_eq!(FileStyle::detect(one_line).comma, CommaPosition::Trailing);
    }

    #[test]
    fn what_the_project_sets_for_case_indent_and_commas_wins_over_what_the_file_has() {
        let upper = "SELECT a,\n    b\nFROM t";
        let mut settings = StyleSettings::default();
        assert_eq!(
            FileStyle::resolve(upper, &settings),
            FileStyle::detect(upper),
            "follow-file is what the file has"
        );
        settings.sql_case.keywords = CasePreference::Lower;
        settings.layout.indent = IndentPreference::Spaces(2);
        settings.layout.commas = CommaPreference::Leading;
        let style = FileStyle::resolve(upper, &settings);
        assert_eq!(style.words, WordCase::Lower);
        assert_eq!(style.indent, "  ");
        assert_eq!(style.comma, CommaPosition::Leading);
        settings.layout.indent = IndentPreference::Tab;
        assert_eq!(FileStyle::resolve(upper, &settings).indent, "\t");
    }

    #[test]
    fn words_are_written_in_the_files_case() {
        assert_eq!(WordCase::Upper.write("inner join"), "INNER JOIN");
        assert_eq!(WordCase::Lower.write("Inner Join"), "inner join");
    }
}
