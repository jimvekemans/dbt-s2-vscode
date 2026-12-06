//! The signs and words of SQL that are SingleStore's own, found in text.

use s2_sql::TextSpan;

use crate::lexer::{Lexeme, LexemeKind, lex_template};

/// Signs, longest first, so `!:>` is not read as `:>`.
const SIGNS: &[&str] = &["!:>", "::$", "::%", "<=>", "<*>", "<->", ":>", "::", "||"];

const WORDS: &[&str] = &["rlike", "regexp", "div"];

/// The sign or word under `offset` (the cursor may stand right after it): `:>`, `!:>`,
/// `::`, `::$`, `::%`, `<=>`, `||`, `<*>`, `<->`, `rlike`, `regexp` and `div`. Not
/// inside a string, a comment or a Jinja tag.
pub fn find_sign_at(template: &str, offset: usize) -> Option<TextSpan> {
    let (lexemes, _) = lex_template(template);
    let starts_a_sign = |lexeme: &&Lexeme| {
        matches!(lexeme.kind, LexemeKind::Operator | LexemeKind::CastOperator)
    };
    let sign = lexemes
        .iter()
        .filter(starts_a_sign)
        .filter(|lexeme| lexeme.at.start <= offset)
        .filter_map(|lexeme| {
            let rest = &template[lexeme.at.start..];
            let sign = SIGNS.iter().find(|sign| rest.starts_with(**sign))?;
            Some(TextSpan::new(lexeme.at.start, lexeme.at.start + sign.len()))
        })
        .find(|span| offset <= span.end);
    if sign.is_some() {
        return sign;
    }
    lexemes
        .iter()
        .filter(|lexeme| lexeme.kind == LexemeKind::Word)
        .filter(|lexeme| lexeme.at.start <= offset && offset <= lexeme.at.end)
        .find(|lexeme| {
            let text = &template[lexeme.at.start..lexeme.at.end];
            WORDS.iter().any(|word| word.eq_ignore_ascii_case(text))
        })
        .map(|lexeme| lexeme.at)
}
