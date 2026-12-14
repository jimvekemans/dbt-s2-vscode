//! New text for places of a file, by line, made into the edits that change it: places
//! that do not overlap, in the order of the file, with the line ends the file has.

use std::path::Path;

use s2_sql::{SqlText, TextSpan};

use crate::changes::Edit;
use crate::yaml::YamlText;

/// New text for a span of a file: lines before a line, a line made other lines, or a
/// value in place of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Splice {
    pub span: TextSpan,
    pub text: String,
}

/// A file's lines, which new lines go before or in place of.
pub(crate) struct FileLines<'a> {
    pub(crate) yaml: &'a YamlText<'a>,
    pub(crate) text: &'a str,
}

impl<'a> FileLines<'a> {
    pub(crate) fn new(yaml: &'a YamlText<'a>, text: &'a str) -> FileLines<'a> {
        FileLines { yaml, text }
    }

    /// `lines`, whole lines, before the line `line`; at the end of the file when the file
    /// has no such line.
    pub(crate) fn insert_before(&self, line: usize, lines: String) -> Splice {
        let at = match line < self.yaml.line_count() {
            true => self.yaml.line_start(line),
            false => self.text.len(),
        };
        Splice {
            span: TextSpan::new(at, at),
            text: lines,
        }
    }

    /// `lines` in place of the line `line`, its line break included.
    pub(crate) fn replace(&self, line: usize, lines: String) -> Splice {
        let from = self.yaml.line_start(line);
        let to = match line + 1 < self.yaml.line_count() {
            true => self.yaml.line_start(line + 1),
            false => self.text.len(),
        };
        Splice {
            span: TextSpan::new(from, to),
            text: lines,
        }
    }
}

/// Whether two of the splices share text, or one starts inside another.
pub(crate) fn has_overlap(splices: &[Splice]) -> bool {
    let mut ordered: Vec<&Splice> = splices.iter().collect();
    ordered.sort_by_key(|splice| (splice.span.start, splice.span.end));
    ordered
        .windows(2)
        .any(|pair| pair[1].span.start < pair[0].span.end)
}

/// The splices as edits, in the order of the file; several at one place are one edit, in
/// the order they were made; lines put after a last line that has no line end begin with
/// one, and a file with `\r\n` keeps them.
pub(crate) fn prepare_edits(
    file: &Path,
    text: &str,
    mut splices: Vec<Splice>,
) -> Vec<Edit> {
    splices.sort_by_key(|splice| splice.span.start);
    let mut merged: Vec<Splice> = Vec::new();
    for splice in splices {
        match merged.last_mut() {
            Some(last) if last.span.is_empty() && last.span == splice.span => {
                last.text.push_str(&splice.text);
            }
            _ => merged.push(splice),
        }
    }
    let windows = text.contains("\r\n");
    let unfinished = !text.is_empty() && !text.ends_with('\n');
    let sql = SqlText::new(text);
    merged
        .into_iter()
        .map(|mut splice| {
            if unfinished && splice.span.is_empty() && splice.span.start == text.len() {
                splice.text.insert(0, '\n');
            }
            let written = match windows {
                true => splice.text.replace('\n', "\r\n"),
                false => splice.text,
            };
            Edit::replace(file.to_path_buf(), &sql, splice.span, &written, None)
        })
        .collect()
}
