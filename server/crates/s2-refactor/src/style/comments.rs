//! `comment-remove`: the comments the project asks to remove, in the SQL and in Jinja.

use s2_draft::{Closing, TagKind, scan_jinja};
use s2_project::CompiledRender;
use s2_sourcemap::TemplateLocation;
use s2_sql::TextSpan;
use s2_sql::sqlparser::tokenizer::Whitespace;

use super::StyleRule;
use super::candidates::Rewrite;
use super::messages::plain_line;
use super::place::{Finding, Place, PlacedFix};
use super::project_file::StyleSettings;
use super::sql::Sql;

/// The text the project asks to remove comments for, when the comment starts with it.
fn find_prefix<'s>(settings: &'s StyleSettings, comment: &str) -> Option<&'s str> {
    let comment = comment.trim_start();
    settings
        .remove_comments_starting_with
        .iter()
        .map(|prefix| prefix.trim())
        .find(|prefix| !prefix.is_empty() && comment.starts_with(prefix))
}

/// The text a comment says, without its marks.
fn read_comment(comment: &Whitespace) -> &str {
    match comment {
        Whitespace::SingleLineComment { comment, .. } => comment,
        Whitespace::MultiLineComment(comment) => comment,
        _ => "",
    }
}

fn describe(prefix: &str) -> String {
    format!(
        "The project asks to remove comments that start with `{}`",
        plain_line(prefix)
    )
}

fn removal(template: &str, at: TextSpan, prefix: &str, line: u64) -> Place {
    let removed = expand_removal(template, at);
    Place {
        finding: Finding::Hint,
        rule: StyleRule::CommentRemove.into(),
        shown_at: Some(at),
        line,
        what: describe(prefix),
        fixes: vec![PlacedFix {
            title: "remove the comment".to_string(),
            edits: vec![Rewrite::delete(removed)],
            introduced: Vec::new(),
        }],
        blocked: None,
        change: None,
        needs_engine: None,
    }
}

/// The places of the comments to remove: those in Jinja, and those the render shows.
pub(crate) fn find_comment_places(
    template: &str,
    renders: &[CompiledRender],
    settings: &StyleSettings,
) -> Vec<Place> {
    if settings.remove_comments_starting_with.is_empty() {
        return Vec::new();
    }
    let lines = s2_sql::SqlText::new(template);
    let mut places = Vec::new();
    for tag in scan_jinja(template).tags {
        if tag.kind != TagKind::Comment || tag.closing != Closing::Closed {
            continue;
        }
        let text = template
            .get(tag.inner.start..tag.inner.end)
            .unwrap_or_default();
        if let Some(prefix) = find_prefix(settings, text) {
            let line = lines.line_column(tag.span.start).line;
            places.push(removal(template, tag.span, prefix, line));
        }
    }
    for render in renders {
        let Some(sql) = Sql::read(&render.sql) else {
            continue;
        };
        for (span, comment) in sql.find_comments() {
            let Some(prefix) = find_prefix(settings, read_comment(comment)) else {
                continue;
            };
            let span = TextSpan::new(
                span.start,
                span.start + sql.slice(span).trim_end().len(),
            );
            let Some(found) = locate_exact(render, span) else {
                continue;
            };
            let line = lines.line_column(found.start).line;
            let place = removal(template, found, prefix, line);
            if !places.contains(&place) {
                places.push(place);
            }
        }
    }
    places.sort_by_key(|place| place.shown_at.map(|at| at.start));
    places
}

fn locate_exact(render: &CompiledRender, span: TextSpan) -> Option<TextSpan> {
    match render.source_map.as_ref()?.locate_in_template(span) {
        TemplateLocation::Exact(at) => Some(at),
        _ => None,
    }
}

/// What goes with a comment that is removed: its line when nothing else is on it,
/// otherwise the comment and the white space before it.
fn expand_removal(template: &str, at: TextSpan) -> TextSpan {
    let line_start = template[..at.start]
        .rfind('\n')
        .map_or(0, |found| found + 1);
    let line_end = template[at.end..]
        .find('\n')
        .map_or(template.len(), |found| at.end + found);
    let before = &template[line_start..at.start];
    let after = &template[at.end..line_end];
    match (before.trim().is_empty(), after.trim().is_empty()) {
        (true, true) => {
            let end = (line_end + 1).min(template.len());
            TextSpan::new(line_start, end)
        }
        (true, false) => {
            let spaces = after.len() - after.trim_start_matches([' ', '\t']).len();
            TextSpan::new(at.start, at.end + spaces)
        }
        (false, _) => {
            let spaces = before.len() - before.trim_end_matches([' ', '\t']).len();
            TextSpan::new(at.start - spaces, at.end)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_alone_on_its_line_goes_with_its_line() {
        let template = "{# a #}\nselect 1\n";
        assert_eq!(
            expand_removal(template, TextSpan::new(0, 7)),
            TextSpan::new(0, 8)
        );
    }

    #[test]
    fn a_comment_after_text_goes_with_the_space_before_it() {
        let template = "select 1 -- gone\nfrom t\n";
        assert_eq!(
            expand_removal(template, TextSpan::new(9, 16)),
            TextSpan::new(8, 16)
        );
    }

    #[test]
    fn a_comment_before_text_goes_with_the_space_after_it() {
        let template = "/* gone */ select 1";
        assert_eq!(
            expand_removal(template, TextSpan::new(0, 10)),
            TextSpan::new(0, 11)
        );
    }
}
