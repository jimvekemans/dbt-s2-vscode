//! Comments that may move past the words of their statement. They keep their words and
//! their order among themselves and never cross a Jinja tag or a `;`. A comment that
//! something reads is pinned: it is compared in place, with the SQL.

use crate::Change;
use crate::compare::{Unit, Units, count_line, read_comment_words, show_unit};
use crate::tokens::TokenKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FreeComment {
    pub(crate) unit: Unit,
    /// How many Jinja tags and `;` come before it.
    pub(crate) segment: usize,
}

/// `/*! … */` (SingleStore runs it), `/*+ … */` (a hint) and a comment that holds a
/// Jinja tag (dbt renders it).
pub(crate) fn is_pinned(unit: &Unit) -> bool {
    unit.kind == TokenKind::Comment
        && (unit.text.starts_with("/*!")
            || unit.text.starts_with("/*+")
            || ["{{", "{%", "{#"]
                .iter()
                .any(|opening| unit.text.contains(opening)))
}

/// What a comment must not cross.
pub(crate) fn is_boundary(unit: &Unit) -> bool {
    matches!(unit.kind, TokenKind::Jinja | TokenKind::Glued)
        || (unit.kind == TokenKind::Symbol && unit.text == ";")
}

/// A word of a comment, and which comment it is in.
struct CommentWord {
    word: String,
    comment: usize,
}

fn gather_words(comments: &[FreeComment]) -> Vec<CommentWord> {
    comments
        .iter()
        .enumerate()
        .flat_map(|(comment, free)| {
            read_comment_words(&free.unit.text)
                .split('\u{1}')
                .filter(|word| !word.is_empty())
                .map(|word| CommentWord {
                    word: word.to_string(),
                    comment,
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Called once the SQL of the two is the same: the first comment that is gone, new,
/// changed, out of order or past a Jinja tag, with its line in `before_text`.
pub(crate) fn find_comment_change(
    before_text: &str,
    before: &Units,
    after: &Units,
) -> Option<(usize, Change)> {
    let (old, new) = (
        gather_words(&before.comments),
        gather_words(&after.comments),
    );
    let line_of =
        |comment: &FreeComment| count_line(before_text, comment.unit.span.start);
    let at = old
        .iter()
        .zip(&new)
        .position(|(left, right)| left.word != right.word)
        .unwrap_or(old.len().min(new.len()));
    if at < old.len().max(new.len()) {
        let (comment, change) = describe_word_change(before, after, &old, &new, at);
        let line = match comment {
            Comment::Before(index) => line_of(&before.comments[index]),
            Comment::After(index) => {
                let start = after.comments[index].unit.span.start;
                let follows = after.sql.partition_point(|unit| unit.span.start < start);
                match follows
                    .checked_sub(1)
                    .and_then(|previous| before.sql.get(previous))
                {
                    Some(word) => count_line(before_text, word.span.end),
                    None => 1,
                }
            }
        };
        return Some((line, change));
    }
    let crossed = old.iter().zip(&new).find(|(left, right)| {
        before.comments[left.comment].segment != after.comments[right.comment].segment
    })?;
    let comment = &before.comments[crossed.0.comment];
    let (from, to) = (comment.segment, after.comments[crossed.1.comment].segment);
    let first_crossed = match from < to {
        true => from,
        false => from - 1,
    };
    let past = before
        .sql
        .iter()
        .filter(|unit| is_boundary(unit))
        .nth(first_crossed)
        .map_or_else(String::new, show_unit);
    Some((
        line_of(comment),
        Change::Moved {
            moved: show_comment(comment),
            past,
        },
    ))
}

/// Where a change of comments is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comment {
    Before(usize),
    /// A comment only `after` has.
    After(usize),
}

/// Which comment it happened at, and what happened.
fn describe_word_change(
    before: &Units,
    after: &Units,
    old: &[CommentWord],
    new: &[CommentWord],
    at: usize,
) -> (Comment, Change) {
    let one = old.get(at).map(|word| word.comment);
    let other = new.get(at).map(|word| word.comment);
    let words_of = |free: &FreeComment| read_comment_words(&free.unit.text);
    if let (Some(one), Some(other)) = (one, other) {
        let wanted = words_of(&after.comments[other]);
        let later = before.comments[one + 1..]
            .iter()
            .find(|free| words_of(free) == wanted);
        if let Some(later) = later {
            return (
                Comment::Before(one),
                Change::Moved {
                    moved: show_comment(&before.comments[one]),
                    past: show_comment(later),
                },
            );
        }
    }
    // A word more or less at the end of a comment changes that comment; a whole comment
    // more or less is new or gone.
    let previous = at
        .checked_sub(1)
        .map(|index| (old[index].comment, new[index].comment));
    let paired = match (one, other, previous) {
        (Some(one), Some(other), _) => Some((one, other)),
        (Some(one), None, Some((same, other))) if one == same => Some((one, other)),
        (None, Some(other), Some((one, same))) if other == same => Some((one, other)),
        _ => None,
    };
    match (paired, one, other) {
        (Some((one, other)), _, _) => (
            Comment::Before(one),
            Change::Became {
                written: show_comment(&before.comments[one]),
                sqlfmt_writes: show_comment(&after.comments[other]),
            },
        ),
        (None, Some(gone), _) => (
            Comment::Before(gone),
            Change::IsGone(show_comment(&before.comments[gone])),
        ),
        // `find_comment_change` asks only where one side has a word at `at`.
        (None, None, added) => {
            let added = added.unwrap_or_default();
            (
                Comment::After(added),
                Change::IsNew(show_comment(&after.comments[added])),
            )
        }
    }
}

fn show_comment(comment: &FreeComment) -> String {
    show_unit(&comment.unit)
}
