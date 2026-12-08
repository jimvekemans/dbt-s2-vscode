//! Completion in the body of a procedure or function: the names in scope, and inside a
//! query what a model's query gets at that place. Goldens:
//! `fixtures/edit/goldens/procedures.md`, section `completion`.

use s2_sql::{
    Clause, DeclaredRole, Slot, TextSpan, parse_with_cursor_marker, read_routine_file,
};

use crate::sql::{gather_sql_candidates, locate_sql_cursor};
use crate::{
    Candidate, CandidateKind, CompletionList, InsertFormat, NextList, SqlCursor,
    Subject, World,
};

/// A parameter, a variable or a loop variable in scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredName {
    pub name: String,
    /// `parameter · bigint`
    pub grey: String,
}

/// The cursor in the body of a routine.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutineCursor {
    /// The word being typed.
    pub typed: TextSpan,
    pub offset: usize,
    /// What can be written here, the nearest first; none where no name can be written.
    pub declared: Vec<DeclaredName>,
    /// The query around the cursor, read as in a file of its own.
    pub query: Option<SqlCursor>,
}

/// `text` has its Jinja blanked, so that offsets stay offsets.
pub fn locate_routine_cursor(
    text: &str,
    offset: usize,
    world: &World,
) -> Option<RoutineCursor> {
    let file = read_routine_file(text);
    let routine = file
        .routines()
        .find(|routine| routine.reach.start <= offset && offset <= routine.reach.end)?;
    let place = routine.find_place(offset)?;
    let (from, to) = match (place.query, place.statement) {
        (Some(query), _) => (query.start, query.end),
        (None, Some(statement)) => (statement.start, statement.end),
        (None, None) => (offset, offset),
    };
    let view = keep_only(text, from.min(offset), to.max(offset));
    let marked = parse_with_cursor_marker(&view, offset);
    let (typed, offers) = match marked.place() {
        Some(at) => (
            at.typed,
            place.names_allowed
                && at.slot == Slot::Name
                && at.qualifier.is_empty()
                && !matches!(at.clause, Clause::From | Clause::CteList),
        ),
        None => (TextSpan::new(offset, offset), false),
    };
    let declared = match offers {
        true => place
            .scope
            .iter()
            .map(|declared| DeclaredName {
                name: declared.name.clone(),
                grey: match (&declared.role, &declared.data_type) {
                    (DeclaredRole::LoopVariable, _) => "loop variable".to_string(),
                    (DeclaredRole::Parameter, Some(data_type)) => {
                        format!("parameter · {data_type}")
                    }
                    (DeclaredRole::Parameter, None) => "parameter".to_string(),
                    (DeclaredRole::Variable, Some(data_type)) => {
                        format!("variable · {data_type}")
                    }
                    (DeclaredRole::Variable, None) => "variable".to_string(),
                },
            })
            .collect(),
        false => Vec::new(),
    };
    let query = place.query.map(|_| locate_sql_cursor(&view, offset, world));
    Some(RoutineCursor {
        typed,
        offset,
        declared,
        query,
    })
}

/// The bytes of `from..to` and the line breaks; spaces elsewhere.
fn keep_only(text: &str, from: usize, to: usize) -> String {
    let mut kept = String::with_capacity(text.len());
    for (at, character) in text.char_indices() {
        match character {
            '\n' | '\r' => kept.push(character),
            _ if (from..to).contains(&at) => kept.push(character),
            _ => kept.extend(std::iter::repeat_n(' ', character.len_utf8())),
        }
    }
    kept
}

pub(crate) fn gather_routine_candidates(
    cursor: &RoutineCursor,
    world: &World,
) -> CompletionList {
    let mut items: Vec<Candidate> = cursor
        .declared
        .iter()
        .map(|declared| Candidate {
            label: declared.name.clone(),
            grey: declared.grey.clone(),
            insert: declared.name.clone(),
            format: InsertFormat::Text,
            replaces: cursor.typed,
            filter: declared.name.clone(),
            rank: 0,
            kind: CandidateKind::Declared,
            next: NextList::Stays,
            subject: Subject::Declared {
                name: declared.name.clone(),
                at: cursor.offset,
            },
        })
        .collect();
    let mut reason = None;
    if let Some(query) = &cursor.query {
        let list = gather_sql_candidates(query, world);
        reason = list.empty_because;
        items.extend(list.items);
    }
    CompletionList::of(items, || reason.unwrap_or_default())
}
