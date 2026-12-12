//! Where the names of a routine are written: a parameter, a variable, a loop variable,
//! and the routine itself. Read from the tokens of each statement, as the reader does.

use std::collections::BTreeSet;

use sqlparser::tokenizer::Token;

use crate::routines::{Tok, read_tokens};
use crate::{Declared, Routine, RoutineFile, TextSpan, split_statements};

/// What the place of a use of a declared name stands in, for whoever must tell the name
/// from a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UseContext {
    /// Where the name is declared.
    Declaration,
    /// Where only names of the routine can be read.
    Plain,
    /// In a statement that reads these tables, as written; `opaque` when it also reads
    /// a subquery, a CTE or a table function, whose columns nobody lists.
    InQuery {
        relations: Vec<String>,
        opaque: bool,
    },
    /// The name alone, an item of the list an `ECHO` returns, with no alias: the caller
    /// reads the column under this name.
    Returned,
    /// An item of that list that holds the name and has no alias: the caller reads the
    /// column under the text of the item.
    ReturnedExpression,
}

/// A place where a declared name reads the declared thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameUse {
    pub at: TextSpan,
    pub context: UseContext,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameUses {
    /// In text order, the declaration among them.
    pub uses: Vec<NameUse>,
    /// Where the name is written inside a text of its scope.
    pub in_texts: Vec<TextSpan>,
    /// Where the name is written in quotes in its scope.
    pub in_quotes: Vec<TextSpan>,
    /// Where the name is the bare alias of an item of a select list in its scope: the
    /// name of a column that a query returns.
    pub in_aliases: Vec<TextSpan>,
    /// The routine runs SQL it builds from texts (`EXECUTE`).
    pub builds_sql: bool,
    /// The routine's statement does not tokenize.
    pub unread: bool,
}

/// Every place of `routine` where `declared` is written as a name that reads it, and
/// where else the same word stands in its scope. `text` is the file the routine was read
/// from, Jinja blanked.
pub fn find_declared_uses(
    text: &str,
    routine: &Routine,
    declared: &Declared,
) -> NameUses {
    let mut found = NameUses::default();
    let Some(tokens) = read_tokens(text, routine.span) else {
        found.unread = true;
        return found;
    };
    found.builds_sql = tokens
        .iter()
        .any(|token| token.word.as_deref() == Some("EXECUTE"));
    let all = routine.find_declared();
    // What a declaration says after its name, up to its value, is a type.
    let types: Vec<TextSpan> = all
        .iter()
        .map(|other| {
            TextSpan::new(other.at.end, other.value_from.unwrap_or(other.span.end))
        })
        .collect();
    let reads_declared = |offset: usize| {
        routine.find_place(offset).is_some_and(|place| {
            place
                .scope
                .iter()
                .find(|other| same_name(&other.name, &declared.name))
                .is_some_and(|nearest| nearest.at == declared.at)
        })
    };
    for (index, token) in tokens.iter().enumerate() {
        if token.span == declared.at {
            found.uses.push(NameUse {
                at: token.span,
                context: UseContext::Declaration,
            });
            continue;
        }
        let in_type = types.iter().any(|span| span.contains(token.span));
        match &token.token {
            Token::Word(word) if same_name(&word.value, &declared.name) => {
                let before = index.checked_sub(1).map(|at| &tokens[at]);
                let after = tokens.get(index + 1);
                let is_field = before.is_some_and(|found| found.token == Token::Period);
                let is_call = after.is_some_and(|found| found.token == Token::LParen);
                let is_alias =
                    before.is_some_and(|found| found.word.as_deref() == Some("AS"));
                let declares = all.iter().any(|other| other.at == token.span);
                if in_type
                    || declares
                    || is_field
                    || is_call
                    || is_alias
                    || !reads_declared(token.span.start)
                {
                    continue;
                }
                if word.quote_style.is_some() {
                    found.in_quotes.push(token.span);
                    continue;
                }
                if names_an_alias(routine, &tokens, index) {
                    found.in_aliases.push(token.span);
                    continue;
                }
                if let Some(context) = describe_context(routine, &tokens, index) {
                    found.uses.push(NameUse {
                        at: token.span,
                        context,
                    });
                }
            }
            Token::SingleQuotedString(_) | Token::DoubleQuotedString(_)
                if !in_type && reads_declared(token.span.start) =>
            {
                let written = &text[token.span.start..token.span.end];
                found.in_texts.extend(
                    find_words_in(written, &declared.name)
                        .into_iter()
                        .map(|at| shift(at, token.span.start)),
                );
            }
            _ => {}
        }
    }
    found
}

fn same_name(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

fn shift(span: TextSpan, by: usize) -> TextSpan {
    TextSpan::new(span.start + by, span.end + by)
}

/// Where the whole word `name` stands in `text`, without regard to case.
fn find_words_in(text: &str, name: &str) -> Vec<TextSpan> {
    let wanted = name.to_lowercase();
    let mut found = Vec::new();
    for (start, _) in text.char_indices() {
        let Some(candidate) = text.get(start..start + name.len()) else {
            continue;
        };
        if candidate.to_lowercase() != wanted {
            continue;
        }
        let before = text[..start].chars().next_back();
        let after = text[start + name.len()..].chars().next();
        if before.is_none_or(|found| !is_word_character(found))
            && after.is_none_or(|found| !is_word_character(found))
        {
            found.push(TextSpan::new(start, start + name.len()));
        }
    }
    found
}

/// The words that end the list of items of a select.
const ENDS_OF_LIST: [&str; 12] = [
    "FROM",
    "INTO",
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "MINUS",
    "WINDOW",
];

/// The tokens of the statement, the value of a declaration or the head of a compound
/// statement that the token at `index` is in, and where it stands among them.
fn read_statement_region<'t>(
    routine: &Routine,
    tokens: &'t [Tok],
    index: usize,
) -> Option<(Vec<&'t Tok>, usize)> {
    let place = routine.find_place(tokens[index].span.start)?;
    let statement = place.statement?;
    // The tokens are in the order of the text: the statement's are found, not filtered
    // out of all of them for every word.
    let first = tokens.partition_point(|token| token.span.start < statement.start);
    let last = tokens.partition_point(|token| token.span.start < statement.end);
    let region: Vec<&Tok> = tokens[first..last].iter().collect();
    let position = region
        .iter()
        .position(|token| token.span == tokens[index].span)?;
    Some((region, position))
}

/// What the use at `index` of the routine's tokens stands in; `None` where the word is
/// the name of a column, a table or the like by its place.
fn describe_context(
    routine: &Routine,
    tokens: &[Tok],
    index: usize,
) -> Option<UseContext> {
    routine.find_place(tokens[index].span.start)?;
    let Some((region, position)) = read_statement_region(routine, tokens, index) else {
        return Some(UseContext::Plain);
    };
    let read = read_relations(&region);
    if find_objects(&region, read.objects).contains(&position) {
        return None;
    }
    let first = region[0].word.as_deref();
    let second = region.get(1).and_then(|token| token.word.as_deref());
    if first == Some("ECHO")
        && second == Some("SELECT")
        && let Some(returned) = describe_returned(&region, position)
    {
        return Some(returned);
    }
    if matches!(first, Some("INSERT" | "REPLACE")) {
        match place_in_insert(&region, position) {
            InsertPlace::Names => return None,
            InsertPlace::Values => return Some(UseContext::Plain),
            InsertPlace::Other => {}
        }
    }
    let (relations, opaque) = (read.relations, read.opaque);
    Some(match relations.is_empty() && !opaque {
        true => UseContext::Plain,
        false => UseContext::InQuery { relations, opaque },
    })
}

/// Words that start a statement that creates, changes, drops, shows or grants: what it
/// says, up to its query, names objects.
const STARTS_OF_DEFINITIONS: [&str; 12] = [
    "CREATE", "ALTER", "DROP", "TRUNCATE", "SHOW", "GRANT", "REVOKE", "RENAME",
    "DESCRIBE", "DESC", "USE", "ANALYZE",
];

/// Words after which a name is an object: a table, a view, a routine.
const BEFORE_OBJECTS: [&str; 5] = ["TABLE", "VIEW", "PROCEDURE", "FUNCTION", "CALL"];

/// The places of a statement where a word names an object, a table, a column that is
/// defined, an alias, a CTE or a routine, and so is no name of the routine being read.
/// `relations` are those a `FROM`, a `JOIN`, an `UPDATE` or an `INSERT INTO` names.
fn find_objects(region: &[&Tok], relations: Vec<usize>) -> BTreeSet<usize> {
    let word = |at: usize| region.get(at).and_then(|token| token.word.as_deref());
    let mut objects: BTreeSet<usize> = relations.into_iter().collect();
    if word(0).is_some_and(|first| STARTS_OF_DEFINITIONS.contains(&first)) {
        let query = (0..region.len())
            .find(|at| matches!(word(*at), Some("SELECT" | "WITH")))
            .unwrap_or(region.len());
        objects.extend(0..query);
    }
    let mut depth = 0usize;
    for at in 0..region.len() {
        match region[at].token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            _ => {}
        }
        let after_keyword = at > 0
            && word(at - 1).is_some_and(|before| BEFORE_OBJECTS.contains(&before));
        let names_a_cte = depth == 0
            && region[at].ident.is_some()
            && word(at + 1) == Some("AS")
            && region
                .get(at + 2)
                .is_some_and(|open| open.token == Token::LParen);
        if after_keyword {
            let mut last = at;
            objects.insert(last);
            while region
                .get(last + 1)
                .is_some_and(|period| period.token == Token::Period)
                && region
                    .get(last + 2)
                    .is_some_and(|part| part.ident.is_some())
            {
                objects.insert(last + 2);
                last += 2;
            }
        }
        if names_a_cte {
            objects.insert(at);
        }
    }
    objects
}

/// Whether the word at `index` of the routine's tokens names an object by its place.
fn names_an_object(routine: &Routine, tokens: &[Tok], index: usize) -> bool {
    let Some((region, position)) = read_statement_region(routine, tokens, index) else {
        return false;
    };
    let read = read_relations(&region);
    find_objects(&region, read.objects).contains(&position)
        || find_aliases(&region).contains(&position)
}

/// Whether the word at `index` is the bare alias of an item of a select list.
fn names_an_alias(routine: &Routine, tokens: &[Tok], index: usize) -> bool {
    read_statement_region(routine, tokens, index)
        .is_some_and(|(region, position)| find_aliases(&region).contains(&position))
}

/// Words after which no expression is complete.
const OPEN_ENDS: [&str; 26] = [
    "AND",
    "OR",
    "NOT",
    "IS",
    "IN",
    "LIKE",
    "BETWEEN",
    "REGEXP",
    "RLIKE",
    "XOR",
    "DIV",
    "MOD",
    "SELECT",
    "DISTINCT",
    "ALL",
    "DISTINCTROW",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "ON",
    "BY",
    "AS",
    "INTERVAL",
    "COLLATE",
    "ESCAPE",
];

/// Words that end an item and are no name.
const NO_ALIASES: [&str; 6] = ["END", "NULL", "TRUE", "FALSE", "UNKNOWN", "DEFAULT"];

/// The places in the statement where an item of a select list is given a name without
/// `AS`: the last word of an item of more than one word, after a complete expression.
fn find_aliases(region: &[&Tok]) -> BTreeSet<usize> {
    let word = |at: usize| region.get(at).and_then(|token| token.word.as_deref());
    let mut found = BTreeSet::new();
    for select in 0..region.len() {
        if word(select) != Some("SELECT") {
            continue;
        }
        let mut start = select + 1;
        while matches!(word(start), Some("DISTINCT" | "ALL" | "DISTINCTROW")) {
            start += 1;
        }
        let mut depth = 0usize;
        let mut item_start = start;
        let mut at = start;
        loop {
            let token = region.get(at);
            let ends_list = token.is_none_or(|token| {
                depth == 0
                    && (token.token == Token::SemiColon
                        || token.token == Token::RParen
                        || token
                            .word
                            .as_deref()
                            .is_some_and(|word| ENDS_OF_LIST.contains(&word)))
            });
            let ends_item = ends_list
                || token.is_some_and(|token| depth == 0 && token.token == Token::Comma);
            if ends_item {
                if let Some(alias) = find_alias_of(region, item_start, at) {
                    found.insert(alias);
                }
                if ends_list {
                    break;
                }
                item_start = at + 1;
            }
            match token.map(|token| &token.token) {
                Some(Token::LParen) => depth += 1,
                Some(Token::RParen) => depth = depth.saturating_sub(1),
                _ => {}
            }
            at += 1;
        }
    }
    found
}

/// The bare alias of the item `from..to`, if it has one.
fn find_alias_of(region: &[&Tok], from: usize, to: usize) -> Option<usize> {
    if to < from + 2 {
        return None;
    }
    let mut depth = 0usize;
    for token in &region[from..to] {
        match token.token {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            _ if depth == 0 && token.word.as_deref() == Some("AS") => return None,
            _ => {}
        }
    }
    let last = region[to - 1];
    let before = region[to - 2];
    let names = last.ident.is_some()
        && !last
            .word
            .as_deref()
            .is_some_and(|word| NO_ALIASES.contains(&word));
    let ends_an_expression = match &before.token {
        Token::Number(..)
        | Token::SingleQuotedString(_)
        | Token::DoubleQuotedString(_)
        | Token::RParen
        | Token::RBracket => true,
        Token::Word(_) => !before
            .word
            .as_deref()
            .is_some_and(|word| OPEN_ENDS.contains(&word)),
        _ => false,
    };
    (names && ends_an_expression).then_some(to - 1)
}

/// The words of the routine that name an object by their place: a table, a column that
/// is defined, an alias, a CTE, a routine.
pub fn find_object_names(text: &str, routine: &Routine) -> Vec<TextSpan> {
    let Some(tokens) = read_tokens(text, routine.span) else {
        return Vec::new();
    };
    (0..tokens.len())
        .filter(|index| matches!(tokens[*index].token, Token::Word(_)))
        .filter(|index| names_an_object(routine, &tokens, *index))
        .map(|index| tokens[index].span)
        .collect()
}

/// Whether the word at `offset` of `text` names an object by its place.
pub fn is_object_name_at(text: &str, routine: &Routine, offset: usize) -> bool {
    let Some(tokens) = read_tokens(text, routine.span) else {
        return false;
    };
    tokens
        .iter()
        .position(|token| token.span.start <= offset && offset <= token.span.end)
        .is_some_and(|index| names_an_object(routine, &tokens, index))
}

/// The item of the list of an `ECHO SELECT` that holds `position`, when it has no alias.
fn describe_returned(region: &[&Tok], position: usize) -> Option<UseContext> {
    let mut start = 2;
    while matches!(
        region.get(start).and_then(|token| token.word.as_deref()),
        Some("DISTINCT" | "ALL")
    ) {
        start += 1;
    }
    let mut depth = 0usize;
    let mut item_start = start;
    let mut at = start;
    loop {
        let token = region.get(at);
        let ends_list = token.is_none_or(|token| {
            depth == 0
                && (token.token == Token::SemiColon
                    || token
                        .word
                        .as_deref()
                        .is_some_and(|word| ENDS_OF_LIST.contains(&word)))
        });
        let ends_item = ends_list
            || token.is_some_and(|token| depth == 0 && token.token == Token::Comma);
        if ends_item {
            if (item_start..at).contains(&position) {
                let item = &region[item_start..at];
                let mut inside = 0usize;
                let mut aliased = false;
                for token in item {
                    match token.token {
                        Token::LParen => inside += 1,
                        Token::RParen => inside = inside.saturating_sub(1),
                        _ if inside == 0 && token.word.as_deref() == Some("AS") => {
                            aliased = true;
                        }
                        _ => {}
                    }
                }
                return match (item.len(), aliased) {
                    (1, _) => Some(UseContext::Returned),
                    (_, true) => None,
                    _ => Some(UseContext::ReturnedExpression),
                };
            }
            if ends_list {
                return None;
            }
            item_start = at + 1;
        }
        match token.map(|token| &token.token) {
            Some(Token::LParen) => depth += 1,
            Some(Token::RParen) => depth = depth.saturating_sub(1),
            _ => {}
        }
        at += 1;
    }
}

enum InsertPlace {
    /// In the name of the table or the list of its columns.
    Names,
    /// In the rows of `VALUES`, where no column can be read.
    Values,
    Other,
}

fn place_in_insert(region: &[&Tok], position: usize) -> InsertPlace {
    let word_at = |at: usize| region.get(at).and_then(|token| token.word.as_deref());
    let Some(into) = (0..region.len()).find(|at| word_at(*at) == Some("INTO")) else {
        return InsertPlace::Other;
    };
    let mut at = into + 1;
    if region.get(at).is_some_and(|token| token.ident.is_some()) {
        at += 1;
        while region
            .get(at)
            .is_some_and(|token| token.token == Token::Period)
            && region
                .get(at + 1)
                .is_some_and(|token| token.ident.is_some())
        {
            at += 2;
        }
    }
    let mut names_end = at;
    if region
        .get(at)
        .is_some_and(|token| token.token == Token::LParen)
    {
        names_end = skip_group(region, at);
    }
    if (into + 1..names_end).contains(&position) {
        return InsertPlace::Names;
    }
    let values = (names_end..region.len())
        .find(|at| matches!(word_at(*at), Some("VALUES" | "VALUE")));
    match values {
        Some(values)
            if values < position
                && !(values..position).any(|at| word_at(at) == Some("SELECT")) =>
        {
            InsertPlace::Values
        }
        _ => InsertPlace::Other,
    }
}

/// Where the group that opens at `open` ends: the place after its closing parenthesis.
fn skip_group(region: &[&Tok], open: usize) -> usize {
    let mut depth = 0usize;
    for (at, token) in region.iter().enumerate().skip(open) {
        match token.token {
            Token::LParen => depth += 1,
            Token::RParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    region.len()
}

/// Functions whose `FROM` names no table.
const FROM_OF_FUNCTIONS: [&str; 5] =
    ["EXTRACT", "TRIM", "SUBSTRING", "SUBSTR", "OVERLAY"];

/// Words after a table that are no alias of it.
const AFTER_A_TABLE: [&str; 24] = [
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "CROSS",
    "NATURAL",
    "OUTER",
    "STRAIGHT_JOIN",
    "ON",
    "USING",
    "SET",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "MINUS",
    "WINDOW",
    "VALUES",
    "SELECT",
];

/// What a statement reads.
struct Relations {
    /// The tables, as written.
    relations: Vec<String>,
    /// It also reads what has no list of columns here: a subquery, a CTE, a table
    /// function.
    opaque: bool,
    /// The places of the names of the tables and of their aliases.
    objects: Vec<usize>,
}

fn read_relations(region: &[&Tok]) -> Relations {
    let first = region[0].word.as_deref();
    let inserts = matches!(first, Some("INSERT" | "REPLACE"));
    let mut read = Relations {
        relations: Vec::new(),
        opaque: first == Some("WITH"),
        objects: Vec::new(),
    };
    let mut owners: Vec<Option<String>> = Vec::new();
    let mut at = 0;
    while at < region.len() {
        let token = region[at];
        match token.token {
            Token::LParen => owners.push(
                at.checked_sub(1)
                    .and_then(|before| region[before].word.clone()),
            ),
            Token::RParen => {
                owners.pop();
            }
            _ => {}
        }
        let introduces = match token.word.as_deref() {
            Some("FROM") => !owners
                .last()
                .and_then(|owner| owner.as_deref())
                .is_some_and(|owner| FROM_OF_FUNCTIONS.contains(&owner)),
            Some("JOIN") => true,
            Some("UPDATE") => {
                at.checked_sub(1)
                    .and_then(|before| region[before].word.as_deref())
                    != Some("KEY")
            }
            Some("INTO") => inserts,
            _ => false,
        };
        at = match introduces {
            true => read_relation_list(region, at + 1, &mut read),
            false => at + 1,
        };
    }
    read
}

/// The tables from `at`, with their aliases and commas; where the list ends.
fn read_relation_list(region: &[&Tok], mut at: usize, read: &mut Relations) -> usize {
    loop {
        match region.get(at) {
            Some(token) if token.token == Token::LParen => {
                read.opaque = true;
                at = skip_group(region, at);
            }
            Some(token)
                if token.ident.is_some()
                    && !token
                        .word
                        .as_deref()
                        .is_some_and(|word| AFTER_A_TABLE.contains(&word)) =>
            {
                let mut parts = vec![token.ident.clone().unwrap_or_default()];
                read.objects.push(at);
                at += 1;
                while region
                    .get(at)
                    .is_some_and(|period| period.token == Token::Period)
                    && let Some(part) =
                        region.get(at + 1).and_then(|part| part.ident.clone())
                {
                    parts.push(part);
                    read.objects.push(at + 1);
                    at += 2;
                }
                match region.get(at) {
                    Some(open) if open.token == Token::LParen => {
                        read.opaque = true;
                        at = skip_group(region, at);
                    }
                    _ => read.relations.push(parts.join(".")),
                }
            }
            _ => return at,
        }
        match region.get(at).and_then(|token| token.word.as_deref()) {
            Some("AS") => {
                read.objects.push(at + 1);
                at += 2;
            }
            Some(word) if !AFTER_A_TABLE.contains(&word) => {
                read.objects.push(at);
                at += 1;
            }
            _ => {}
        }
        match region.get(at) {
            Some(comma) if comma.token == Token::Comma => at += 1,
            _ => return at,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineReferenceKind {
    /// The name where a statement creates the routine.
    Definition,
    /// `CALL name` and `name(`.
    Call,
    /// The name after `PROCEDURE` or `FUNCTION` where the statement does not create it:
    /// `INTO PROCEDURE name` of a pipeline, `DROP PROCEDURE name`.
    Named,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineReference {
    /// The last part of the name, as written.
    pub at: TextSpan,
    pub kind: RoutineReferenceKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutineReferences {
    /// In text order.
    pub places: Vec<RoutineReference>,
    /// Where a text holds a call of the routine.
    pub in_texts: Vec<TextSpan>,
    /// Statements that spell the name and do not tokenize.
    pub unread: Vec<TextSpan>,
}

/// Words after which a name followed by `(` is a table, not a call.
const TABLE_PLACES: [&str; 8] = [
    "INTO", "FROM", "JOIN", "TABLE", "UPDATE", "WITH", "VIEW", "KEY",
];

/// How the word at `index` names a routine; `None` when it does not.
fn read_reference_kind(tokens: &[Tok], index: usize) -> Option<RoutineReferenceKind> {
    let mut first = index;
    while first >= 2
        && tokens[first - 1].token == Token::Period
        && tokens[first - 2].ident.is_some()
    {
        first -= 2;
    }
    let word_before = |back: usize| {
        first
            .checked_sub(back)
            .and_then(|at| tokens.get(at))
            .and_then(|token| token.word.as_deref())
    };
    let kind_word = |word: Option<&str>| matches!(word, Some("PROCEDURE" | "FUNCTION"));
    let named = kind_word(word_before(1))
        || (word_before(1) == Some("EXISTS")
            && (kind_word(word_before(3))
                || (word_before(2) == Some("NOT") && kind_word(word_before(4)))));
    if named {
        return Some(RoutineReferenceKind::Named);
    }
    if word_before(1) == Some("CALL") {
        return Some(RoutineReferenceKind::Call);
    }
    let opens = tokens
        .get(index + 1)
        .is_some_and(|after| after.token == Token::LParen);
    let after_period = first > 0 && tokens[first - 1].token == Token::Period;
    let in_table_place =
        word_before(1).is_some_and(|word| TABLE_PLACES.contains(&word));
    (opens && !after_period && !in_table_place).then_some(RoutineReferenceKind::Call)
}

/// The places of `text` that name the routine called `name`; Jinja blanked.
pub fn find_routine_references(text: &str, name: &str) -> RoutineReferences {
    let last = last_part(name);
    let mut found = RoutineReferences::default();
    let file = crate::read_routine_file(text);
    let definitions: Vec<usize> = file
        .routines()
        .filter(|routine| same_name(last_part(&routine.name), last))
        .map(|routine| routine.name_at.end)
        .collect();
    for statement in split_statements(text) {
        if find_words_in(&statement.text, last).is_empty() {
            continue;
        }
        let Some(tokens) = read_tokens(text, statement.span) else {
            found.unread.push(statement.span);
            continue;
        };
        for (index, token) in tokens.iter().enumerate() {
            match &token.token {
                Token::Word(word) if same_name(&word.value, last) => {
                    let kind = match definitions.contains(&token.span.end) {
                        true => Some(RoutineReferenceKind::Definition),
                        false => read_reference_kind(&tokens, index),
                    };
                    if let Some(kind) = kind {
                        found.places.push(RoutineReference {
                            at: token.span,
                            kind,
                        });
                    }
                }
                Token::SingleQuotedString(_) | Token::DoubleQuotedString(_) => {
                    let written = &text[token.span.start..token.span.end];
                    found.in_texts.extend(
                        find_called_texts(written, last)
                            .into_iter()
                            .map(|at| shift(at, token.span.start)),
                    );
                }
                _ => {}
            }
        }
    }
    found
}

fn last_part(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// Where `text` calls `name`: the word followed by `(`, or after `CALL`.
pub fn find_called_texts(text: &str, name: &str) -> Vec<TextSpan> {
    find_words_in(text, name)
        .into_iter()
        .filter(|span| {
            let after = text[span.end..].trim_start();
            let before = text[..span.start].trim_end();
            let call_word = before
                .rsplit(|character: char| !is_word_character(character))
                .next()
                .unwrap_or("");
            after.starts_with('(') || call_word.eq_ignore_ascii_case("call")
        })
        .collect()
}

/// What the name at an offset is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameAt<'a> {
    Declared {
        routine: &'a Routine,
        declared: &'a Declared,
        /// The word under the cursor.
        at: TextSpan,
    },
    Routine {
        /// The last part of the name, as written.
        name: String,
        at: TextSpan,
        kind: RoutineReferenceKind,
    },
}

/// The name written at `offset` of `text`, which `file` was read from.
pub fn find_name_at<'a>(
    text: &str,
    file: &'a RoutineFile,
    offset: usize,
) -> Option<NameAt<'a>> {
    let statement = split_statements(text).into_iter().find(|statement| {
        statement.span.start <= offset && offset <= statement.span.end
    })?;
    let tokens = read_tokens(text, statement.span)?;
    let index = tokens.iter().position(|token| {
        matches!(token.token, Token::Word(_))
            && token.span.start <= offset
            && offset <= token.span.end
    })?;
    let token = &tokens[index];
    let routine = file
        .routines()
        .find(|routine| routine.reach.start <= offset && offset <= routine.reach.end);
    if let Some(routine) = routine
        && let Some(declared) = routine.find_declared_at(offset)
    {
        return Some(NameAt::Declared {
            routine,
            declared,
            at: token.span,
        });
    }
    if let Some(kind) = read_reference_kind(&tokens, index) {
        let is_definition = file
            .routines()
            .any(|routine| routine.name_at.end == token.span.end);
        return Some(NameAt::Routine {
            name: token.ident.clone()?,
            at: token.span,
            kind: match is_definition {
                true => RoutineReferenceKind::Definition,
                false => kind,
            },
        });
    }
    let routine = routine?;
    let name = token.ident.as_deref()?;
    let before = index.checked_sub(1).map(|before| &tokens[before]);
    let after = tokens.get(index + 1);
    let excluded = before.is_some_and(|found| {
        found.token == Token::Period || found.word.as_deref() == Some("AS")
    }) || after.is_some_and(|found| found.token == Token::LParen);
    if excluded {
        return None;
    }
    let tokens_of_routine = read_tokens(text, routine.span)?;
    let at_token = tokens_of_routine
        .iter()
        .position(|found| found.span == token.span)?;
    if names_an_object(routine, &tokens_of_routine, at_token) {
        return None;
    }
    let place = routine.find_place(token.span.start)?;
    let declared = place
        .scope
        .iter()
        .copied()
        .find(|declared| same_name(&declared.name, name))?;
    Some(NameAt::Declared {
        routine,
        declared,
        at: token.span,
    })
}
