//! Names as SingleStore compares them, and the names dbt S2 writes.

use s2_functions::{ReservedWord, WordUse, check_word};

/// Column names are compared without regard to case.
pub(crate) fn same_column(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// A name dbt S2 writes without quotes: letters, digits and `_`, and no digit first.
pub(crate) fn is_plain_name(name: &str) -> bool {
    let starts_well = name
        .chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_');
    starts_well && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Whether a word is refused wherever a name of that kind is written.
pub(crate) fn is_reserved_as(name: &str, uses: &[WordUse]) -> bool {
    uses.iter()
        .any(|used_as| check_word(name, *used_as) == ReservedWord::Reserved)
}

pub(crate) const COLUMN_USES: [WordUse; 3] =
    [WordUse::Column, WordUse::AliasAfterAs, WordUse::Qualified];
pub(crate) const TABLE_USES: [WordUse; 2] = [WordUse::TableAlias, WordUse::Qualified];

pub(crate) fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// Byte offsets in `text` of the whole-word occurrences of `word`, without regard to
/// case. An occurrence that does not have the length of `word` in `text` (a character
/// that lowercasing makes longer or shorter) is not one.
pub(crate) fn find_words(text: &str, word: &str) -> Vec<usize> {
    let word: String = word.chars().flat_map(char::to_lowercase).collect();
    if word.is_empty() {
        return Vec::new();
    }
    let mut lower = String::with_capacity(text.len());
    // For each byte of `lower`, where in `text` the character it comes from starts.
    let mut origins: Vec<usize> = Vec::with_capacity(text.len());
    for (at, character) in text.char_indices() {
        for lowered in character.to_lowercase() {
            lower.push(lowered);
            origins.extend(std::iter::repeat_n(at, lowered.len_utf8()));
        }
    }
    lower
        .match_indices(&word)
        .filter_map(|(start, _)| {
            let end = start + word.len();
            let at = origins[start];
            let to = origins.get(end).copied().unwrap_or(text.len());
            let whole = (start == 0 || origins[start - 1] != at)
                && (end == origins.len() || origins[end - 1] != to);
            (whole && to - at == word.len()).then_some(at)
        })
        .filter(|at| {
            let before = text[..*at].chars().next_back();
            let after = text[at + word.len()..].chars().next();
            !before.is_some_and(is_word_character)
                && !after.is_some_and(is_word_character)
        })
        .collect()
}
