//! A change as text: what it does, how it was shown right, and what is left.

use std::path::PathBuf;

use crate::changes::{ChangeSet, Edit, Proof};

/// The widest line of the report, indent included.
const WIDTH: usize = 95;

/// Where the third column starts after the edit's own text: the width of the widest
/// edit a rename writes, `old → old as new`, and a gap.
const REASON_COLUMN: usize = 57;

pub fn describe_change_set(changes: &ChangeSet) -> String {
    let mut blocks: Vec<String> = vec![changes.title.clone()];
    blocks.extend(describe_counts(changes));
    blocks.extend(describe_proof(changes));
    blocks.extend(describe_renamed_columns(changes));
    blocks.extend(describe_renamed_files(changes));
    blocks.extend(describe_new_files(changes));
    blocks.extend(describe_edits(changes));
    blocks.extend(describe_by_hand(changes));
    blocks.extend(describe_look_at(changes));
    blocks.extend(describe_notes(changes));
    blocks.join("\n\n")
}

fn describe_counts(changes: &ChangeSet) -> Option<String> {
    let files = changes.gather_edited_files().len();
    let mut counts: Vec<(usize, String)> = Vec::new();
    let renamed = changes.renamed_files.len();
    if !changes.edits.is_empty() {
        let edits = changes.edits.len();
        let mut text = format!(
            "{} in {}",
            plural_noun(edits, "edit", "edits"),
            plural(files, "file", "files")
        );
        if renamed > 0 {
            text.push_str(&format!(", {} renamed", plural(renamed, "file", "files")));
        }
        counts.push((edits, text));
    } else if renamed > 0 {
        let noun = plural_noun(renamed, "file", "files");
        counts.push((renamed, format!("{noun} renamed")));
    }
    let by_hand = changes.by_hand.len();
    if by_hand > 0 {
        let noun = plural_noun(by_hand, "place", "places");
        counts.push((by_hand, format!("{noun} to change by hand")));
    }
    let look_at = changes.look_at.len();
    if look_at > 0 {
        let noun = plural_noun(look_at, "place", "places");
        counts.push((look_at, format!("{noun} to look at")));
    }
    if let Some(other) = &changes.other_places
        && other.count > 0
    {
        let (noun, verb, stay) = match other.count {
            1 => ("place", "spells", "stays"),
            _ => ("places", "spell", "stay"),
        };
        let text = format!(
            "other {noun} {verb} {} and {stay}: there it is another column",
            other.name
        );
        counts.push((other.count, text));
    }
    if counts.is_empty() {
        return None;
    }
    let width = counts
        .iter()
        .map(|(count, _)| count.to_string().len())
        .max()
        .unwrap_or(1);
    let lines: Vec<String> = counts
        .iter()
        .map(|(count, text)| format!("  {count:>width$} {text}"))
        .collect();
    Some(lines.join("\n"))
}

/// `3 edits`: the count and its noun.
fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", plural_noun(count, one, many))
}

fn plural_noun(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => one.to_string(),
        _ => many.to_string(),
    }
}

/// What a proof leaves out: the places a person changes, when there are some.
fn describe_proof_exception(places: usize) -> &'static str {
    match places {
        0 => "",
        1 => ", except at the place to change by hand",
        _ => ", except at the places to change by hand",
    }
}

fn describe_proof(changes: &ChangeSet) -> Option<String> {
    let by_hand = describe_proof_exception(changes.by_hand.len());
    let text = match &changes.proof {
        Proof::ReadAgain { models: 1 } => format!(
            "Proven: 1 model was read again with the edits. It returns the columns it \
             returned before, read from where it read them before{by_hand}."
        ),
        Proof::ReadAgain { models } => format!(
            "Proven: {models} models were read again with the edits. Each returns the \
             columns it returned before, read from where it read them before{by_hand}."
        ),
        Proof::FileReadAgain => {
            "Proven: the model was read again with the edits and returns what it returned \
             before."
                .to_string()
        }
        Proof::SameResult => {
            "Proven: the model returns the same columns in the same order from the same \
             places."
                .to_string()
        }
        Proof::SameQuery => {
            "Proven: every render of the model compiles to the same query as before."
                .to_string()
        }
        Proof::FoundByName { what } => format!("Found by name, not proven: {what}"),
        Proof::RoutineReadAgain => {
            "Proven: the routine was read again with the edits. Every name reads what it \
             read before, and no other word reads the new one."
                .to_string()
        }
        Proof::CallsReadAgain { files: 1 } => {
            "Proven: 1 file was read again with the edits. Every call reads the routine it \
             read before."
                .to_string()
        }
        Proof::CallsReadAgain { files } => format!(
            "Proven: {files} files were read again with the edits. Every call reads the \
             routine it read before."
        ),
        Proof::NothingRead => return None,
    };
    Some(wrap(&text, 0, 0))
}

fn describe_renamed_columns(changes: &ChangeSet) -> Option<String> {
    if changes.renamed_columns.is_empty() {
        return None;
    }
    let width = changes
        .renamed_columns
        .iter()
        .map(|renamed| renamed.shown.chars().count())
        .max()
        .unwrap_or(0);
    let mut lines = vec!["Gets the new name".to_string()];
    for renamed in &changes.renamed_columns {
        let line = match &renamed.why {
            Some(why) => format!("  {:<width$}        {why}", renamed.shown),
            None => format!("  {}", renamed.shown),
        };
        lines.push(line);
    }
    Some(lines.join("\n"))
}

fn describe_renamed_files(changes: &ChangeSet) -> Option<String> {
    if changes.renamed_files.is_empty() {
        return None;
    }
    let lines: Vec<String> = changes
        .renamed_files
        .iter()
        .map(|rename| format!("{} → {}", rename.from.display(), rename.to.display()))
        .collect();
    Some(lines.join("\n"))
}

fn describe_new_files(changes: &ChangeSet) -> Option<String> {
    if changes.new_files.is_empty() {
        return None;
    }
    let mut blocks = Vec::new();
    for file in &changes.new_files {
        blocks.push(format!(
            "New file {}\n\n{}",
            file.path.display(),
            file.text.trim_end()
        ));
    }
    Some(blocks.join("\n\n"))
}

fn describe_edits(changes: &ChangeSet) -> Vec<String> {
    let line_width = changes
        .edits
        .iter()
        .map(|edit| edit.at.line.to_string().len())
        .max()
        .unwrap_or(1)
        .max(2);
    let column_width = changes
        .edits
        .iter()
        .map(|edit| edit.at.column.to_string().len())
        .max()
        .unwrap_or(1);
    let widest = changes
        .edits
        .iter()
        .map(|edit| describe_edit_text(edit).chars().count() + 3)
        .max()
        .unwrap_or(0);
    let reason_at = REASON_COLUMN.max(widest);
    let files: Vec<PathBuf> =
        changes.gather_edited_files().into_iter().cloned().collect();
    let mut blocks = Vec::new();
    for file in files {
        let mut lines = vec![file.display().to_string()];
        for edit in changes.edits.iter().filter(|edit| edit.file == file) {
            let text = describe_edit_text(edit);
            let place = format!(
                "  {:>line_width$}:{:<column_width$}   ",
                edit.at.line, edit.at.column
            );
            let line = match &edit.reason {
                Some(reason) => {
                    let padding = reason_at - text.chars().count();
                    format!("{place}{text}{}{reason}", " ".repeat(padding))
                }
                None => format!("{place}{text}"),
            };
            lines.push(line);
        }
        blocks.push(lines.join("\n"));
    }
    blocks
}

fn describe_edit_text(edit: &Edit) -> String {
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{} → {}", one_line(&edit.old), one_line(&edit.text))
}

fn describe_by_hand(changes: &ChangeSet) -> Option<String> {
    if changes.by_hand.is_empty() {
        return None;
    }
    let mut lines = vec!["Change by hand".to_string()];
    for place in &changes.by_hand {
        lines.push(format!(
            "  {}:{}:{}",
            place.file.display(),
            place.at.line,
            place.at.column
        ));
        lines.push(wrap(&place.reason, 6, 6));
    }
    Some(lines.join("\n"))
}

fn describe_look_at(changes: &ChangeSet) -> Option<String> {
    if changes.look_at.is_empty() {
        return None;
    }
    let mut lines = vec!["Look at".to_string()];
    for place in &changes.look_at {
        lines.push(format!(
            "  {}:{}:{}",
            place.file.display(),
            place.at.line,
            place.at.column
        ));
        lines.push(format!("      {}", place.text));
        if let Some(reason) = &place.reason {
            lines.push(wrap(reason, 6, 6));
        }
    }
    Some(lines.join("\n"))
}

fn describe_notes(changes: &ChangeSet) -> Option<String> {
    if changes.notes.is_empty() {
        return None;
    }
    let mut lines = vec!["After the rename".to_string()];
    for note in &changes.notes {
        lines.push(wrap(note, 2, 2));
    }
    Some(lines.join("\n"))
}

/// Words filled into lines of at most [`WIDTH`] characters, the first line indented
/// `first` and the others `rest`.
pub(crate) fn wrap(text: &str, first: usize, rest: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut current = " ".repeat(first);
    let mut empty = true;
    for word in text.split_whitespace() {
        let joined =
            current.chars().count() + usize::from(!empty) + word.chars().count();
        if !empty && joined > WIDTH {
            lines.push(current);
            current = " ".repeat(rest);
            empty = true;
        }
        if !empty {
            current.push(' ');
        }
        current.push_str(word);
        empty = false;
    }
    lines.push(current);
    lines.join("\n")
}
