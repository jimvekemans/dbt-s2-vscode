//! Rename a parameter, a variable, the variable of a loop, or a procedure or function.
//! The places are found by reading each file; the change is proven by reading each file
//! again with the edits.

use std::path::{Path, PathBuf};

use s2_catalog::{Completeness, RelationKey, SchemaLookup};
use s2_outline::blank_jinja;
use s2_sql::{
    Declared, DeclaredRole, NameAt, Routine, RoutineKind, SqlText, StatementOutcome,
    TextSpan, UseContext, find_called_texts, find_declared_uses, find_name_at,
    find_object_names, find_routine_references, parse_statements_tolerantly,
    read_routine_file,
};

use crate::World;
use crate::changes::{ChangeSet, Edit, Proof, apply_edits};
use crate::column::check_new_name;
use crate::names::{COLUMN_USES, find_words};
use crate::refusal::{FileLine, Refusal};
use crate::thing::{Found, Thing};
use crate::verify::RenamedName;

/// The routine or the parameter, variable or loop variable whose name stands at
/// `offset` of `file`; none when no name of a routine does.
pub(crate) fn find_routine_name(
    world: &World,
    file: &Path,
    text: &str,
    offset: usize,
) -> Option<Result<Found, Refusal>> {
    let blank = blank_jinja(text);
    let read = read_routine_file(&blank);
    match find_name_at(&blank, &read, offset)? {
        NameAt::Declared { declared, at, .. } => Some(Ok(Found {
            thing: Thing::Declared {
                file: file.to_path_buf(),
                name: declared.name.clone(),
                defined: declared.at,
            },
            name: declared.name.clone(),
            file: file.to_path_buf(),
            at,
        })),
        NameAt::Routine { name, at, .. } => {
            let created = find_definitions(world)
                .iter()
                .any(|definition| same_name(&definition.name, &name));
            created.then(|| {
                Ok(Found {
                    thing: Thing::Routine(name.clone()),
                    name,
                    file: file.to_path_buf(),
                    at,
                })
            })
        }
    }
}

struct Definition {
    name: String,
    kind: RoutineKind,
}

/// The procedures and functions the script files of the workspace create.
fn find_definitions(world: &World) -> Vec<Definition> {
    let mut found = Vec::new();
    for file in world.files.list_script_files() {
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        let lower = text.to_lowercase();
        if !(lower.contains("procedure") || lower.contains("function")) {
            continue;
        }
        let blank = blank_jinja(&text);
        for routine in read_routine_file(&blank).routines() {
            found.push(Definition {
                name: routine.name.rsplit('.').next().unwrap_or("").to_string(),
                kind: routine.kind,
            });
        }
    }
    found
}

fn same_name(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

fn file_line(file: &Path, text: &str, at: usize) -> FileLine {
    let place = SqlText::new(text).line_column(at);
    FileLine {
        file: file.to_path_buf(),
        line: place.line,
        column: place.column,
    }
}

/// The statement that creates the routine reads as SQL, or the refusal that names the
/// line where it does not.
fn refuse_broken(file: &Path, blank: &str, statement: TextSpan) -> Result<(), Refusal> {
    let sql = SqlText::new(blank);
    for outcome in parse_statements_tolerantly(blank) {
        let StatementOutcome::Broken { problem, span } = &outcome else {
            continue;
        };
        if span.start < statement.end && statement.start < span.end {
            return Err(Refusal::RoutineFileError {
                file: file.to_path_buf(),
                line: sql.line_column(starts_at(problem)).line,
            });
        }
    }
    Ok(())
}

/// Where a problem started: the place that is not closed, when it names one.
fn starts_at(problem: &s2_sql::SyntaxProblem) -> usize {
    problem
        .related
        .first()
        .map_or(problem.at.start, |(span, _)| span.start)
}

fn describe_role(declared: &Declared) -> &'static str {
    match declared.role {
        DeclaredRole::Parameter => "parameter",
        DeclaredRole::Variable => "variable",
        DeclaredRole::LoopVariable => "loop variable",
    }
}

/// Which of the tables a statement reads may have a column called `word`: those that are
/// not known, or whose columns are not all known, or that have it. A table written
/// without its database is not known: the database a script runs in is not.
fn find_holders(
    world: &World,
    relations: &[String],
    opaque: bool,
    word: &str,
) -> Vec<String> {
    let mut holders = Vec::new();
    for relation in relations {
        let parts: Vec<&str> = relation.split('.').collect();
        let holds = match parts.as_slice() {
            [database, table] => world
                .project
                .catalog
                .find_relation(&RelationKey::new(database, table))
                .is_none_or(|(_, schema)| {
                    schema.completeness == Completeness::Open
                        || schema.find_column(word).is_some()
                }),
            _ => true,
        };
        if holds {
            holders.push(parts.last().copied().unwrap_or("").to_string());
        }
    }
    if opaque {
        holders.push("a subquery".to_string());
    }
    holders
}

/// The change that renames the parameter, variable or loop variable `name`, declared at
/// `defined` of `file`.
pub(crate) fn plan_declared_rename(
    world: &World,
    file: &Path,
    name: &str,
    defined: TextSpan,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let text = world.files.read_file(file).ok_or(Refusal::NoName)?;
    let blank = blank_jinja(&text);
    let read = read_routine_file(&blank);
    let (routine, declared) = read
        .routines()
        .find_map(|routine| {
            let declared = routine.find_declared_at(defined.start)?;
            (declared.at == defined).then_some((routine, declared))
        })
        .ok_or(Refusal::NoName)?;
    check_new_name(new, &COLUMN_USES)?;
    if name == new {
        return Err(Refusal::SameName {
            name: name.to_string(),
        });
    }
    refuse_broken(file, &blank, routine.span)?;
    if routine
        .find_declared()
        .iter()
        .any(|other| same_name(&other.name, new))
    {
        return Err(Refusal::NameTaken {
            routine: routine.name.clone(),
            new: new.to_string(),
        });
    }
    let uses = find_declared_uses(&blank, routine, declared);
    if let Some(quoted) = uses.in_quotes.first() {
        return Err(Refusal::NameInQuotes {
            name: name.to_string(),
            at: file_line(file, &text, quoted.start),
        });
    }
    if let Some(alias) = uses.in_aliases.first() {
        return Err(Refusal::NameAsColumn {
            name: name.to_string(),
            at: file_line(file, &text, alias.start),
        });
    }
    if let (Some(inside), true) = (uses.in_texts.first(), uses.builds_sql) {
        return Err(Refusal::NameInText {
            name: name.to_string(),
            at: file_line(file, &text, inside.start),
        });
    }
    let sql = SqlText::new(&text);
    let mut edits = Vec::new();
    for used in &uses.uses {
        let at = file_line(file, &text, used.at.start);
        match &used.context {
            UseContext::Declaration | UseContext::Plain => {
                edits.push(Edit::replace(file.to_path_buf(), &sql, used.at, new, None));
            }
            UseContext::InQuery { relations, opaque } => {
                let holders = find_holders(world, relations, *opaque, name);
                if !holders.is_empty() {
                    return Err(Refusal::NameOrColumn {
                        name: name.to_string(),
                        at,
                        what: format!(
                            "the {} {name} of {}",
                            describe_role(declared),
                            routine.name
                        ),
                        holders,
                    });
                }
                let others = find_holders(world, relations, *opaque, new);
                if !others.is_empty() {
                    return Err(Refusal::Ambiguous {
                        name: new.to_string(),
                        at,
                        holders: others,
                    });
                }
                edits.push(Edit::replace(file.to_path_buf(), &sql, used.at, new, None));
            }
            UseContext::Returned => {
                let word = match echo_is_lower_case(&blank, used.at) {
                    true => "as",
                    false => "AS",
                };
                let written = format!("{new} {word} {}", sql.slice(used.at));
                edits.push(Edit::replace(
                    file.to_path_buf(),
                    &sql,
                    used.at,
                    &written,
                    Some(&format!("the caller reads the column as {name}")),
                ));
            }
            UseContext::ReturnedExpression => {
                return Err(Refusal::ReturnedByText {
                    name: name.to_string(),
                    at,
                });
            }
        }
    }
    let role = describe_role(declared);
    let mut changes = ChangeSet::new(
        format!("Rename the {role} {name} to {new} in {}", file.display()),
        Proof::RoutineReadAgain,
    );
    changes.edits = edits;
    changes.renamed_names.push(RenamedName {
        file: file.to_path_buf(),
        old: name.to_string(),
        new: new.to_string(),
    });
    verify_routine_change(world, &changes)?;
    Ok(changes)
}

/// Whether the statement that holds the offset is written in lower case: its `ECHO` is.
fn echo_is_lower_case(blank: &str, at: TextSpan) -> bool {
    let before = &blank[..at.start];
    before
        .rfind(';')
        .map_or(before, |end| &before[end..])
        .split_whitespace()
        .find(|word| word.eq_ignore_ascii_case("echo"))
        .is_some_and(|word| word.chars().any(char::is_lowercase))
}

/// The change that renames the procedure or function `old`: where files create it and
/// where they call it.
pub(crate) fn plan_routine_rename(
    world: &World,
    old: &str,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let definitions = find_definitions(world);
    let own: Vec<&Definition> = definitions
        .iter()
        .filter(|definition| same_name(&definition.name, old))
        .collect();
    let Some(first) = own.first() else {
        return Err(Refusal::NoName);
    };
    check_new_name(new, &COLUMN_USES)?;
    if old == new {
        return Err(Refusal::SameName {
            name: old.to_string(),
        });
    }
    if s2_functions::find_function(new).is_some() {
        return Err(Refusal::Function {
            name: new.to_string(),
        });
    }
    if definitions
        .iter()
        .any(|definition| same_name(&definition.name, new))
    {
        return Err(Refusal::RoutineExists {
            new: new.to_string(),
        });
    }
    let mut edits = Vec::new();
    for file in world.files.list_script_files() {
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        if find_words(&text, old).is_empty() {
            continue;
        }
        let blank = blank_jinja(&text);
        let found = find_routine_references(&blank, old);
        let sql = SqlText::new(&text);
        for outcome in parse_statements_tolerantly(&blank) {
            let StatementOutcome::Broken { problem, span } = &outcome else {
                continue;
            };
            if !find_words(&blank[span.start..span.end], old).is_empty() {
                return Err(Refusal::RoutineFileError {
                    file: file.clone(),
                    line: SqlText::new(&blank).line_column(starts_at(problem)).line,
                });
            }
        }
        if let Some(inside) = found.in_texts.first() {
            return Err(Refusal::NameInText {
                name: old.to_string(),
                at: file_line(&file, &text, inside.start),
            });
        }
        for reference in &found.places {
            edits.push(Edit::replace(file.clone(), &sql, reference.at, new, None));
        }
    }
    for file in world.files.list_files() {
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        if let Some(called) = find_called_texts(&text, old).first() {
            return Err(Refusal::CalledElsewhere {
                name: old.to_string(),
                at: file_line(&file, &text, called.start),
            });
        }
    }
    edits.sort_by(|left, right| {
        (&left.file, left.span.start).cmp(&(&right.file, right.span.start))
    });
    edits.dedup_by(|left, right| left.file == right.file && left.span == right.span);
    let kind = match own.iter().all(|definition| definition.kind == first.kind) {
        true => match first.kind {
            RoutineKind::Procedure => "procedure",
            RoutineKind::Function => "function",
        },
        false => "routine",
    };
    let mut changes = ChangeSet::new(
        format!("Rename the {kind} {old} to {new}"),
        Proof::CallsReadAgain {
            files: changes_files(&edits),
        },
    );
    for file in edits_files(&edits) {
        changes.renamed_names.push(RenamedName {
            file,
            old: old.to_string(),
            new: new.to_string(),
        });
    }
    changes.edits = edits;
    verify_routine_change(world, &changes)?;
    Ok(changes)
}

fn edits_files(edits: &[Edit]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    for edit in edits {
        if !files.contains(&edit.file) {
            files.push(edit.file.clone());
        }
    }
    files
}

fn changes_files(edits: &[Edit]) -> usize {
    edits_files(edits).len()
}

/// Reads every file the change touches again with its edits, and finds each name where
/// it was, and no other word reading it. The comparison knows the names that are
/// renamed and nothing of how the edits were found.
pub fn verify_routine_change(
    world: &World,
    changes: &ChangeSet,
) -> Result<(), Refusal> {
    match changes.proof {
        Proof::RoutineReadAgain => changes
            .renamed_names
            .iter()
            .try_for_each(|renamed| verify_declared(world, changes, renamed)),
        Proof::CallsReadAgain { .. } => changes
            .renamed_names
            .iter()
            .try_for_each(|renamed| verify_calls(world, changes, renamed)),
        _ => Ok(()),
    }
}

/// Where an offset of the file as read lies in the file with the edits applied.
struct Shift {
    /// Each edit by where it starts and ends, and how much longer its text makes the
    /// file.
    edits: Vec<(TextSpan, isize)>,
}

impl Shift {
    fn new(edits: &[Edit]) -> Shift {
        let mut spans: Vec<(TextSpan, isize)> = edits
            .iter()
            .map(|edit| {
                (
                    edit.span,
                    edit.text.len() as isize - edit.span.len() as isize,
                )
            })
            .collect();
        spans.sort_by_key(|(span, _)| span.start);
        Shift { edits: spans }
    }

    fn forward(&self, offset: usize) -> usize {
        let grown: isize = self
            .edits
            .iter()
            .filter(|(span, _)| span.start < offset)
            .map(|(_, grown)| *grown)
            .sum();
        offset.saturating_add_signed(grown)
    }

    fn back(&self, offset: usize) -> usize {
        let mut grown = 0isize;
        for (span, edit_grown) in &self.edits {
            let start = span.start.saturating_add_signed(grown);
            if start >= offset {
                break;
            }
            grown += edit_grown;
        }
        offset.saturating_add_signed(-grown)
    }
}

fn not_what_it_was(file: &Path, text: &str, routine: &str, at: usize) -> Refusal {
    Refusal::NotWhatItWas {
        model: routine.to_string(),
        at: file_line(file, text, at),
    }
}

fn verify_declared(
    world: &World,
    changes: &ChangeSet,
    renamed: &RenamedName,
) -> Result<(), Refusal> {
    let file = &renamed.file;
    let text = world.files.read_file(file).ok_or(Refusal::NoName)?;
    let edits: Vec<Edit> = changes
        .edits
        .iter()
        .filter(|edit| &edit.file == file)
        .cloned()
        .collect();
    let first = edits.iter().map(|edit| edit.span.start).min().unwrap_or(0);
    let blank = blank_jinja(&text);
    let read = read_routine_file(&blank);
    let routines: Vec<&Routine> = read.routines().collect();
    let (index, routine, target) = routines
        .iter()
        .enumerate()
        .find_map(|(index, routine)| {
            let target = routine.find_declared().into_iter().find(|declared| {
                same_name(&declared.name, &renamed.old)
                    && edits.iter().any(|edit| edit.span == declared.at)
            })?;
            Some((index, *routine, target))
        })
        .ok_or_else(|| not_what_it_was(file, &text, "the file", first))?;
    let after = apply_edits(&text, &edits);
    let after_blank = blank_jinja(&after);
    let after_read = read_routine_file(&after_blank);
    let after_routines: Vec<&Routine> = after_read.routines().collect();
    let broken = || not_what_it_was(file, &text, &routine.name, target.at.start);
    if after_routines.len() != routines.len() {
        return Err(broken());
    }
    for (before, after) in routines.iter().zip(&after_routines) {
        let names = |routine: &Routine, renamed_to: Option<&str>| -> Vec<String> {
            routine
                .find_declared()
                .iter()
                .map(|declared| match renamed_to {
                    Some(new) if declared.at == target.at => new.to_string(),
                    _ => declared.name.clone(),
                })
                .collect()
        };
        if before.name != after.name
            || before.kind != after.kind
            || names(before, Some(&renamed.new)) != names(after, None)
        {
            return Err(broken());
        }
    }
    let ordinal = routine
        .find_declared()
        .iter()
        .position(|declared| declared.at == target.at)
        .ok_or_else(broken)?;
    let after_routine = after_routines[index];
    let after_target = after_routine.find_declared()[ordinal];
    let used_before = find_declared_uses(&blank, routine, target);
    let used_after = find_declared_uses(&after_blank, after_routine, after_target);
    let shift = Shift::new(&edits);
    // Nothing but a use of the name is edited.
    if let Some(edit) = edits
        .iter()
        .find(|edit| !used_before.uses.iter().any(|used| used.at == edit.span))
    {
        return Err(not_what_it_was(file, &text, &routine.name, edit.span.start));
    }
    // The words that name an object, a table, a column that is defined, an alias, a
    // routine, are the words they were.
    let named = |blank: &str,
                 routine: &Routine,
                 shifted: Option<&Shift>|
     -> Vec<(usize, String)> {
        find_object_names(blank, routine)
            .into_iter()
            .map(|span| {
                let at = shifted.map_or(span.start, |shift| shift.forward(span.start));
                (at, blank[span.start..span.end].to_string())
            })
            .collect()
    };
    let objects_before = named(&blank, routine, Some(&shift));
    let objects_after = named(&after_blank, after_routine, None);
    if let Some((at, _)) = objects_before
        .iter()
        .find(|place| !objects_after.contains(place))
    {
        return Err(not_what_it_was(file, &text, &routine.name, shift.back(*at)));
    }
    if let Some((at, _)) = objects_after
        .iter()
        .find(|place| !objects_before.contains(place))
    {
        return Err(not_what_it_was(file, &text, &routine.name, shift.back(*at)));
    }
    // A name returned as it is gains an alias, and reads as a name with one.
    let mapped: Vec<(usize, UseKind)> = used_before
        .uses
        .iter()
        .map(|used| {
            (
                shift.forward(used.at.start),
                UseKind::after_edit(&used.context),
            )
        })
        .collect();
    let found: Vec<(usize, UseKind)> = used_after
        .uses
        .iter()
        .map(|used| (used.at.start, UseKind::of(&used.context)))
        .collect();
    if let Some((at, _)) = mapped.iter().find(|place| !found.contains(place)) {
        return Err(not_what_it_was(file, &text, &routine.name, shift.back(*at)));
    }
    if let Some((at, _)) = found.iter().find(|place| !mapped.contains(place)) {
        return Err(Refusal::Captured {
            name: renamed.new.clone(),
            at: file_line(file, &text, shift.back(*at)),
            other: format!(
                "the {} {} of {}",
                describe_role(after_target),
                renamed.new,
                routine.name
            ),
        });
    }
    Ok(())
}

/// What the place of a use is, for comparing the uses before and after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UseKind {
    Declaration,
    Plain,
    InQuery,
    Returned,
    ReturnedExpression,
}

impl UseKind {
    fn after_edit(context: &UseContext) -> UseKind {
        match context {
            UseContext::Returned => UseKind::Plain,
            other => UseKind::of(other),
        }
    }

    fn of(context: &UseContext) -> UseKind {
        match context {
            UseContext::Declaration => UseKind::Declaration,
            UseContext::Plain => UseKind::Plain,
            UseContext::InQuery { .. } => UseKind::InQuery,
            UseContext::Returned => UseKind::Returned,
            UseContext::ReturnedExpression => UseKind::ReturnedExpression,
        }
    }
}

fn verify_calls(
    world: &World,
    changes: &ChangeSet,
    renamed: &RenamedName,
) -> Result<(), Refusal> {
    let file = &renamed.file;
    let text = world.files.read_file(file).ok_or(Refusal::NoName)?;
    let edits: Vec<Edit> = changes
        .edits
        .iter()
        .filter(|edit| &edit.file == file)
        .cloned()
        .collect();
    let blank = blank_jinja(&text);
    let after = apply_edits(&text, &edits);
    let after_blank = blank_jinja(&after);
    let shift = Shift::new(&edits);
    let before_places = find_routine_references(&blank, &renamed.old).places;
    let kept = find_routine_references(&after_blank, &renamed.old).places;
    if let Some(left) = kept.first() {
        return Err(not_what_it_was(
            file,
            &text,
            &renamed.old,
            shift.back(left.at.start),
        ));
    }
    let now = find_routine_references(&after_blank, &renamed.new).places;
    let expected: Vec<(usize, _)> = before_places
        .iter()
        .map(|place| (shift.forward(place.at.start), place.kind))
        .collect();
    let found: Vec<(usize, _)> = now
        .iter()
        .map(|place| (place.at.start, place.kind))
        .collect();
    if let Some((at, _)) = expected.iter().find(|place| !found.contains(place)) {
        return Err(not_what_it_was(file, &text, &renamed.old, shift.back(*at)));
    }
    if let Some((at, _)) = found.iter().find(|place| !expected.contains(place)) {
        return Err(Refusal::Captured {
            name: renamed.new.clone(),
            at: file_line(file, &text, shift.back(*at)),
            other: format!("the routine {}", renamed.new),
        });
    }
    let before_routines = read_routine_file(&blank).routines().count();
    let after_routines = read_routine_file(&after_blank).routines().count();
    if before_routines != after_routines {
        return Err(not_what_it_was(file, &text, &renamed.old, 0));
    }
    Ok(())
}
