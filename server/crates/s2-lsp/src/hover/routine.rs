//! What a file that creates procedures and functions names: a parameter, a variable, a
//! loop variable, and a call of a routine that a file of the workspace creates.

use s2_cards::{Card, DeclaredFacts, DeclaredKind, Linked, RoutineFacts};
use s2_outline::blank_jinja;
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{
    Declared, DeclaredRole, LocatedToken, Routine, RoutineKind, SqlText, TextSpan,
    is_object_name_at, locate_tokens, read_routine_file,
};

use std::path::Path;

use super::HoverInput;
use crate::paths::uri_from_path;
use crate::routines::RoutineHome;
use crate::symbols::display_path;

/// The card of the name at `offset`, or none.
pub(super) fn find_routine_card(input: &HoverInput, offset: usize) -> Option<Card> {
    let on_screen = input.on_screen;
    let text = on_screen.text;
    let word = find_word_at(text, offset)?;
    let is_call = text[word.end..].trim_start().starts_with('(');
    let in_a_model = on_screen.model.is_some();
    let mentions_routines = {
        let lower = text.to_ascii_lowercase();
        lower.contains("procedure") || lower.contains("function")
    };
    let may_name_a_routine = is_call && !input.routines.is_empty();
    let proceeds = match in_a_model {
        true => may_name_a_routine,
        false => mentions_routines || may_name_a_routine,
    };
    if !proceeds {
        return None;
    }
    let blank = blank_jinja(text);
    let tokens = locate_tokens(&blank)?;
    let at = tokens.iter().position(|located| {
        matches!(located.token, Token::Word(_))
            && located.span.start <= word.start
            && word.end <= located.span.end
    })?;
    let name = match &tokens[at].token {
        Token::Word(word) => word.value.clone(),
        _ => return None,
    };
    let significant =
        |token: &&LocatedToken| !matches!(token.token, Token::Whitespace(_));
    let before = tokens[..at].iter().rev().find(significant);
    let after = tokens[at + 1..].iter().find(significant);
    let is_field = before.is_some_and(|before| before.token == Token::Period);
    let is_call = after.is_some_and(|after| after.token == Token::LParen);
    let after_call_word = before
        .and_then(|before| match &before.token {
            Token::Word(word) => Some(word.value.to_ascii_uppercase()),
            _ => None,
        })
        .is_some_and(|word| word == "CALL");
    if !in_a_model && !is_field {
        let file = read_routine_file(&blank);
        let routine = file.routines().find(|routine| {
            routine.reach.start <= offset && offset <= routine.reach.end
        });
        if let Some(routine) = routine
            && let Some(card) =
                describe_in_routine(input, routine, &name, offset, is_call)
        {
            return Some(card);
        }
    }
    (is_call || after_call_word)
        .then(|| describe_call(input, &name))
        .flatten()
}

/// The routine's own name, or a name it declares or reads.
fn describe_in_routine(
    input: &HoverInput,
    routine: &Routine,
    name: &str,
    offset: usize,
    is_call: bool,
) -> Option<Card> {
    if routine.name_at.start <= offset && offset <= routine.name_at.end {
        return describe_routine(input, &routine.name, Some(routine));
    }
    if let Some(declared) = routine.find_declared_at(offset) {
        return Some(describe_declared(
            input.on_screen.text,
            input.file,
            routine,
            declared,
        ));
    }
    if is_call || is_object_name_at(&blank_jinja(input.on_screen.text), routine, offset)
    {
        return None;
    }
    let place = routine.find_place(offset)?;
    let declared = place
        .scope
        .iter()
        .find(|declared| declared.name.eq_ignore_ascii_case(name))?;
    Some(describe_declared(
        input.on_screen.text,
        input.file,
        routine,
        declared,
    ))
}

fn describe_declared(
    text: &str,
    file: &Path,
    routine: &Routine,
    declared: &Declared,
) -> Card {
    let sql = SqlText::new(text);
    let at = sql.utf16_position(declared.at.start);
    let place = match at.character {
        0 => format!("L{}", at.line + 1),
        character => format!("L{},{}", at.line + 1, character + 1),
    };
    let uri = uri_from_path(file);
    Card::Declared(DeclaredFacts {
        name: declared.name.clone(),
        kind: match declared.role {
            DeclaredRole::Parameter => DeclaredKind::Parameter,
            DeclaredRole::Variable => DeclaredKind::Variable,
            DeclaredRole::LoopVariable => DeclaredKind::LoopVariable,
        },
        routine: routine.name.clone(),
        data_type: declared.data_type.clone(),
        value: declared.value.clone(),
        declared: Linked::new(
            format!("line {}", at.line + 1),
            format!("{uri}#{place}"),
        ),
    })
}

fn describe_call(input: &HoverInput, name: &str) -> Option<Card> {
    describe_routine(input, name, None)
}

/// The card of the routine called `name` that the files create; `own` is the one the
/// open file creates here, which counts even before any file lists it.
fn describe_routine(
    input: &HoverInput,
    name: &str,
    own: Option<&Routine>,
) -> Option<Card> {
    let found = input.routines.find(name);
    let own_home;
    let homes: Vec<&RoutineHome> = match (found.is_empty(), own) {
        (true, Some(routine)) => {
            let sql = SqlText::new(input.on_screen.text);
            own_home = RoutineHome {
                path: input.file.to_path_buf(),
                line: sql.utf16_position(routine.name_at.start).line,
                name_at: crate::refactor::editor_range_of(
                    &sql,
                    routine.find_own_name(input.on_screen.text),
                ),
                routine: routine.clone(),
            };
            vec![&own_home]
        }
        _ => found,
    };
    let first = homes.first()?;
    let routine = &first.routine;
    Some(Card::Routine(RoutineFacts {
        name: routine.name.clone(),
        is_function: routine.kind == RoutineKind::Function,
        parameters: routine
            .parameters
            .iter()
            .map(|parameter| match &parameter.data_type {
                Some(data_type) => format!("{} {data_type}", parameter.name),
                None => parameter.name.clone(),
            })
            .collect(),
        returns: routine.returns.clone(),
        homes: homes.iter().map(|home| link_home(input, home)).collect(),
    }))
}

fn link_home(input: &HoverInput, home: &RoutineHome) -> Linked {
    let relative = home.path.strip_prefix(input.root).unwrap_or(&home.path);
    Linked::new(
        display_path(relative),
        format!("{}#L{}", uri_from_path(&home.path), home.line + 1),
    )
}

/// The letters, digits and underscores around `offset`.
fn find_word_at(text: &str, offset: usize) -> Option<TextSpan> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(offset, |(at, _)| at);
    let end = offset
        + text[offset..]
            .char_indices()
            .find(|(_, c)| !is_word(*c))
            .map_or(text.len() - offset, |(at, _)| at);
    (start < end).then(|| TextSpan::new(start, end))
}

/// The card of the name `name` as the file at `file` has it in scope at `offset`: the
/// card beside an item of the list.
pub(crate) fn describe_declared_name(
    text: &str,
    file: &Path,
    name: &str,
    offset: usize,
) -> Option<Card> {
    let blank = blank_jinja(text);
    let found = read_routine_file(&blank);
    let routine = found
        .routines()
        .find(|routine| routine.reach.start <= offset && offset <= routine.reach.end)?;
    let place = routine.find_place(offset)?;
    let declared = place
        .scope
        .iter()
        .find(|declared| declared.name.eq_ignore_ascii_case(name))?;
    Some(describe_declared(text, file, routine, declared))
}
