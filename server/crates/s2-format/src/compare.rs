//! The units two texts are compared by (SQL tokens, runs of comments, Jinja tags), and
//! the first place where they differ, described as a person recognises it.

use s2_draft::{TagKind, scan_jinja};
use s2_sql::TextSpan;

use crate::Change;
use crate::tokens::{
    Piece, RefusalReason, TemplateToken, TokenKind, split_jinja_pieces,
    split_template_tokens,
};

/// How far past a difference the rest must agree for it to be a gone or new unit.
const LOOK_AHEAD: usize = 8;

/// Texts shown in a message are cut to this many characters.
const SHOWN_CHARACTERS: usize = 60;

/// One token, or a run of comments that follow each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    pub(crate) kind: TokenKind,
    /// As written; a run of comments from its first to its last character.
    pub(crate) text: String,
    pub(crate) span: TextSpan,
    /// Equal for two units that differ in layout alone.
    key: String,
    /// Each comment of a run.
    comments: Vec<TextSpan>,
}

pub(crate) fn read_units(text: &str) -> Result<Vec<Unit>, RefusalReason> {
    let tokens = split_template_tokens(text)?;
    let mut units: Vec<Unit> = Vec::with_capacity(tokens.len());
    let mut run: Vec<TemplateToken> = Vec::new();
    for token in tokens {
        match token.kind {
            TokenKind::Comment => run.push(token),
            _ => {
                units.extend(close_comment_run(text, &mut run));
                units.push(Unit {
                    key: prepare_key(&token),
                    kind: token.kind,
                    text: token.text,
                    span: token.span,
                    comments: Vec::new(),
                });
            }
        }
    }
    units.extend(close_comment_run(text, &mut run));
    Ok(units)
}

fn close_comment_run(text: &str, run: &mut Vec<TemplateToken>) -> Option<Unit> {
    let (first, last) = (run.first()?, run.last()?);
    let span = TextSpan::new(first.span.start, last.span.end);
    let key = run
        .iter()
        .map(|comment| read_comment_words(&comment.text))
        .collect::<Vec<_>>()
        .join("\u{1}");
    let comments = run.drain(..).map(|comment| comment.span).collect();
    Some(Unit {
        kind: TokenKind::Comment,
        text: text[span.start..span.end].to_string(),
        span,
        key,
        comments,
    })
}

/// A line comment by its words alone, so that it may be wrapped; a block comment keeps
/// its delimiters, so that it never becomes a line comment.
fn read_comment_words(comment: &str) -> String {
    let (body, style) = match comment.strip_prefix("/*") {
        Some(body) => (body.strip_suffix("*/").unwrap_or(body), CommentStyle::Block),
        None => (
            comment
                .strip_prefix("--")
                .or_else(|| comment.strip_prefix('#'))
                .or_else(|| comment.strip_prefix("//"))
                .unwrap_or(comment),
            CommentStyle::Line,
        ),
    };
    let words = body.split_whitespace().collect::<Vec<_>>().join("\u{1}");
    match style {
        CommentStyle::Block => format!("/*\u{1}{words}\u{1}*/"),
        CommentStyle::Line => words,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommentStyle {
    Line,
    Block,
}

fn prepare_key(token: &TemplateToken) -> String {
    let words = match token.kind {
        TokenKind::Keyword | TokenKind::Name => token.text.to_lowercase(),
        TokenKind::QuotedName | TokenKind::Literal | TokenKind::Symbol => {
            token.text.clone()
        }
        TokenKind::Comment => read_comment_words(&token.text),
        TokenKind::Jinja => prepare_tag_key(&token.text),
        TokenKind::Glued => match split_jinja_pieces(&token.text) {
            Ok(pieces) => pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Sql(range) => {
                        token.text[range.start..range.end].to_lowercase()
                    }
                    Piece::Jinja(range) => {
                        prepare_tag_key(&token.text[range.start..range.end])
                    }
                })
                .collect::<Vec<_>>()
                .join("\u{2}"),
            Err(_) => token.text.clone(),
        },
    };
    format!("{:?}\u{3}{words}", token.kind)
}

/// A piece inside a Jinja tag: a word, a string, or one other character.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TagPiece {
    /// A string with its quotes made the same.
    key: String,
    /// In the tag's text.
    span: TextSpan,
}

/// Delimiters as written; inside, white space, the kind of quote and a comma before a
/// closing bracket do not count.
fn prepare_tag_key(tag: &str) -> String {
    let (opening, pieces, closing) = split_tag_pieces(tag);
    let keys: Vec<&str> = pieces.iter().map(|piece| piece.key.as_str()).collect();
    format!("{opening}\u{1}{}\u{1}{closing}", keys.join("\u{1}"))
}

/// The opening delimiter, the pieces of the inside and the closing delimiter.
fn split_tag_pieces(tag: &str) -> (&str, Vec<TagPiece>, &str) {
    let scan = scan_jinja(tag);
    let Some(found) = scan.tags.first() else {
        return (tag, Vec::new(), "");
    };
    let inner = found.inner;
    let pieces = match found.kind {
        TagKind::Comment => split_words(tag, inner),
        _ => drop_trailing_commas(split_expression(tag, inner)),
    };
    (&tag[..inner.start], pieces, &tag[inner.end..])
}

fn split_words(tag: &str, inner: TextSpan) -> Vec<TagPiece> {
    let mut pieces = Vec::new();
    let mut start: Option<usize> = None;
    let content = tag[inner.start..inner.end]
        .char_indices()
        .chain(std::iter::once((inner.len(), ' ')));
    for (offset, character) in content {
        let at = inner.start + offset;
        match (character.is_whitespace(), start) {
            (true, Some(word_start)) => {
                pieces.push(TagPiece {
                    key: tag[word_start..at].to_string(),
                    span: TextSpan::new(word_start, at),
                });
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    pieces
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn split_expression(tag: &str, inner: TextSpan) -> Vec<TagPiece> {
    let content = &tag[inner.start..inner.end];
    let mut pieces = Vec::new();
    let mut characters = content.char_indices().peekable();
    while let Some((start, character)) = characters.next() {
        let (end, key) = match character {
            _ if character.is_whitespace() => continue,
            '\'' | '"' => {
                let mut closing: Option<usize> = None;
                while let Some((offset, next)) = characters.next() {
                    match next {
                        '\\' => {
                            characters.next();
                        }
                        _ if next == character => {
                            closing = Some(offset);
                            break;
                        }
                        _ => {}
                    }
                }
                match closing {
                    Some(at) => (at + 1, format!("'{}'", &content[start + 1..at])),
                    None => (content.len(), content[start..].to_string()),
                }
            }
            _ if is_word_character(character) => {
                let mut end = start + character.len_utf8();
                while let Some(&(offset, next)) = characters.peek() {
                    if !is_word_character(next) {
                        break;
                    }
                    end = offset + next.len_utf8();
                    characters.next();
                }
                (end, content[start..end].to_string())
            }
            _ => {
                let end = start + character.len_utf8();
                (end, content[start..end].to_string())
            }
        };
        pieces.push(TagPiece {
            key,
            span: TextSpan::new(inner.start + start, inner.start + end),
        });
    }
    pieces
}

/// Words of the template language that a `(` after them does not make a call.
const JINJA_OPERATORS: &[&str] = &[
    "and", "or", "not", "in", "is", "if", "else", "elif", "for", "return", "do",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bracket {
    /// A call, a list or a dict: a comma before its end changes nothing.
    TrailingCommaFree,
    /// `(x)` against `(x,)`: a value against a tuple.
    Grouping,
}

fn drop_trailing_commas(pieces: Vec<TagPiece>) -> Vec<TagPiece> {
    let mut kept: Vec<TagPiece> = Vec::with_capacity(pieces.len());
    let mut open: Vec<Bracket> = Vec::new();
    for piece in pieces {
        match piece.key.as_str() {
            "(" => open.push(classify_parenthesis(kept.last())),
            "[" | "{" => open.push(Bracket::TrailingCommaFree),
            ")" | "]" | "}" => {
                let free = open.pop() == Some(Bracket::TrailingCommaFree);
                if free && kept.last().is_some_and(|last| last.key == ",") {
                    kept.pop();
                }
            }
            _ => {}
        }
        kept.push(piece);
    }
    kept
}

fn classify_parenthesis(previous: Option<&TagPiece>) -> Bracket {
    let Some(previous) = previous else {
        return Bracket::Grouping;
    };
    let names_something = previous.key.starts_with(is_word_character)
        && !previous
            .key
            .starts_with(|character: char| character.is_ascii_digit())
        && !JINJA_OPERATORS.contains(&previous.key.as_str());
    match names_something || previous.key == ")" || previous.key == "]" {
        true => Bracket::TrailingCommaFree,
        false => Bracket::Grouping,
    }
}

/// The first place where `after` differs from `before` by more than layout, with its
/// line in `before_text`.
pub(crate) fn find_first_change(
    before_text: &str,
    before: &[Unit],
    after: &[Unit],
) -> Option<(usize, Change)> {
    let at = before
        .iter()
        .zip(after)
        .position(|(left, right)| left.key != right.key)
        .unwrap_or(before.len().min(after.len()));
    let line_of = |offset: usize| count_line(before_text, offset);
    let line_after_previous = || match at.checked_sub(1) {
        Some(previous) => line_of(before[previous].span.end.saturating_sub(1)),
        None => before.first().map_or(1, |first| line_of(first.span.start)),
    };
    match (before.get(at), after.get(at)) {
        (None, None) => None,
        (Some(gone), None) => Some((line_of(gone.span.start), describe_gone(gone))),
        (None, Some(new)) => Some((line_after_previous(), describe_new(new))),
        (Some(gone), Some(_)) if agree(&before[at + 1..], &after[at..]) => {
            Some((line_of(gone.span.start), describe_gone(gone)))
        }
        (Some(_), Some(new)) if agree(&before[at..], &after[at + 1..]) => {
            Some((line_after_previous(), describe_new(new)))
        }
        (Some(written), Some(rewritten))
            if written.kind == TokenKind::Comment
                && rewritten.kind == TokenKind::Comment =>
        {
            let (start, change) = describe_comment_change(written, rewritten);
            Some((line_of(start), change))
        }
        (Some(written), Some(rewritten)) => {
            let (start, change) = describe_became(written, rewritten);
            Some((line_of(start), change))
        }
    }
}

/// The comment of each run where their words part.
fn describe_comment_change(written: &Unit, rewritten: &Unit) -> (usize, Change) {
    let read_words = |unit: &Unit, text: &str| -> Vec<(String, usize)> {
        unit.comments
            .iter()
            .enumerate()
            .flat_map(|(index, span)| {
                let comment =
                    &text[span.start - unit.span.start..span.end - unit.span.start];
                read_comment_words(comment)
                    .split('\u{1}')
                    .map(|word| (word.to_string(), index))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let old = read_words(written, &written.text);
    let new = read_words(rewritten, &rewritten.text);
    let at = old
        .iter()
        .zip(&new)
        .position(|(left, right)| left.0 != right.0)
        .unwrap_or(old.len().min(new.len()));
    let show = |unit: &Unit, index: usize| {
        let span = unit.comments[index];
        let comment =
            &unit.text[span.start - unit.span.start..span.end - unit.span.start];
        shorten(&collapse_white_space(comment))
    };
    // A word more or less at the end of a comment changes that comment; a whole
    // comment more or less is new or gone.
    let previous = at.checked_sub(1).map(|index| (old[index].1, new[index].1));
    let one = old.get(at).map(|word| word.1);
    let other = new.get(at).map(|word| word.1);
    let paired = match (one, other, previous) {
        (Some(one), Some(other), _) => Some((one, other)),
        (Some(one), None, Some((same, other))) if one == same => Some((one, other)),
        (None, Some(other), Some((one, same))) if other == same => Some((one, other)),
        _ => None,
    };
    match (paired, one, other) {
        (Some((one, other)), _, _) => (
            written.comments[one].start,
            Change::Became {
                written: show(written, one),
                sqlfmt_writes: show(rewritten, other),
            },
        ),
        (None, Some(gone), _) => (
            written.comments[gone].start,
            Change::IsGone(show(written, gone)),
        ),
        (None, None, Some(added)) => (
            written.span.end.saturating_sub(1),
            Change::IsNew(show(rewritten, added)),
        ),
        (None, None, None) => (
            written.span.start,
            Change::Became {
                written: show_unit(written),
                sqlfmt_writes: show_unit(rewritten),
            },
        ),
    }
}

/// The next units agree, up to `LOOK_AHEAD` of them; fewer only when both texts end.
fn agree(left: &[Unit], right: &[Unit]) -> bool {
    let count = LOOK_AHEAD.min(left.len()).min(right.len());
    let far_enough = count == LOOK_AHEAD || left.len() == right.len();
    far_enough
        && left[..count]
            .iter()
            .zip(&right[..count])
            .all(|(one, other)| one.key == other.key)
}

fn describe_gone(unit: &Unit) -> Change {
    Change::IsGone(show_unit(unit))
}

fn describe_new(unit: &Unit) -> Change {
    Change::IsNew(show_unit(unit))
}

/// For two Jinja tags, the argument that differs; where it starts in `before`.
fn describe_became(written: &Unit, rewritten: &Unit) -> (usize, Change) {
    let whole = || {
        (
            written.span.start,
            Change::Became {
                written: show_unit(written),
                sqlfmt_writes: show_unit(rewritten),
            },
        )
    };
    if written.kind != TokenKind::Jinja || rewritten.kind != TokenKind::Jinja {
        return whole();
    }
    let (opening, written_pieces, closing) = split_tag_pieces(&written.text);
    let (other_opening, rewritten_pieces, other_closing) =
        split_tag_pieces(&rewritten.text);
    if (opening, closing) != (other_opening, other_closing) {
        return whole();
    }
    let at = written_pieces
        .iter()
        .zip(&rewritten_pieces)
        .position(|(left, right)| left.key != right.key)
        .unwrap_or(written_pieces.len().min(rewritten_pieces.len()));
    let start = find_argument_start(&written_pieces, at);
    let old = written_pieces.get(start..find_argument_end(&written_pieces, at));
    let new = rewritten_pieces.get(start..find_argument_end(&rewritten_pieces, at));
    let show = |tag: &str, pieces: Option<&[TagPiece]>| {
        let (first, last) = (pieces?.first()?, pieces?.last()?);
        Some(shorten(&collapse_white_space(
            &tag[first.span.start..last.span.end],
        )))
    };
    match (show(&written.text, old), show(&rewritten.text, new), old) {
        (Some(old_text), Some(new_text), Some([first, ..])) if old_text != new_text => {
            (
                written.span.start + first.span.start,
                Change::Became {
                    written: old_text,
                    sqlfmt_writes: new_text,
                },
            )
        }
        _ => whole(),
    }
}

/// Just after the comma or opening bracket that starts the argument holding `at`.
fn find_argument_start(pieces: &[TagPiece], at: usize) -> usize {
    let mut depth = 0usize;
    for index in (0..at.min(pieces.len())).rev() {
        match pieces[index].key.as_str() {
            ")" | "]" | "}" => depth += 1,
            "(" | "[" | "{" | "," if depth == 0 => return index + 1,
            "(" | "[" | "{" => depth -= 1,
            _ => {}
        }
    }
    0
}

/// At the comma or closing bracket that ends the argument holding `at`.
fn find_argument_end(pieces: &[TagPiece], at: usize) -> usize {
    let mut depth = 0usize;
    for (index, piece) in pieces.iter().enumerate().skip(at) {
        match piece.key.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" | "," if depth == 0 => return index,
            ")" | "]" | "}" => depth -= 1,
            _ => {}
        }
    }
    pieces.len()
}

/// Strings and quoted names exactly, everything else on one line.
fn show_unit(unit: &Unit) -> String {
    match unit.kind {
        TokenKind::Literal | TokenKind::QuotedName => shorten(&unit.text),
        _ => shorten(&collapse_white_space(&unit.text)),
    }
}

fn collapse_white_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shorten(text: &str) -> String {
    match text.chars().count() > SHOWN_CHARACTERS {
        true => {
            let kept: String = text.chars().take(SHOWN_CHARACTERS - 1).collect();
            format!("{kept}…")
        }
        false => text.to_string(),
    }
}

/// 1-based.
pub(crate) fn count_line(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset.min(text.len())]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
        + 1
}
