//! *Turn off <rule> for this project*: the one edit that makes the project file say
//! `<rule>: off` under `rules:`, and leaves every other line as it is.

use s2_sql::TextSpan;

use super::files::ProjectFileRead;
use super::model::{PlaceKind, ProjectFileName, ProjectRule, RulesInForce};
use crate::style::CustomRuleId;

const NEW_FILE_HEADER: &str =
    "# dbt S2: the checks and the house style of this project.\n";
const INDENT: &str = "  ";

/// What to write, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileTurnOff {
    /// The file to edit; the one that is read, else `dbt_s2.yml`.
    pub file: ProjectFileName,
    /// The file is not there yet: the edit is its whole text.
    pub creates_the_file: bool,
    /// The part of the saved text that is replaced (empty for an insertion).
    pub replaces: TextSpan,
    pub text: String,
}

/// Why the file is left alone.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TurnOffRefusal {
    #[error(
        "`rules:` in {file} is not written one line per rule, so dbt S2 does not edit it: \
         write `{rule}: off` there"
    )]
    RulesNotInBlockStyle { file: &'static str, rule: String },
    #[error(
        "{file} names `{rule}` in a way dbt S2 does not edit: change its state there"
    )]
    StateNotOnItsLine { file: &'static str, rule: String },
    #[error("dbt S2 could not read {file}, so it does not edit it: see its problem")]
    FileNotRead { file: &'static str },
}

/// The edit that turns `rule` off in the project file as it is saved.
pub fn plan_turn_off(
    read: &ProjectFileRead,
    rules: &RulesInForce,
    rule: ProjectRule,
) -> Result<ProjectFileTurnOff, TurnOffRefusal> {
    let named = read.name.and_then(|file| {
        rules
            .rule(rule)
            .said_by(PlaceKind::ProjectFile(file))
            .and_then(|said| said.place.line())
    });
    plan_turn_off_of(read, rule.id(), named)
}

/// The edit that writes `<id>: off` under `rules:` for a rule that the project defines.
pub fn plan_turn_off_custom(
    read: &ProjectFileRead,
    rules: &RulesInForce,
    id: &CustomRuleId,
) -> Result<ProjectFileTurnOff, TurnOffRefusal> {
    let in_force = rules.custom_state(id);
    let named = read.name.and_then(|file| {
        in_force
            .said_by(PlaceKind::ProjectFile(file))
            .and_then(|said| said.place.line())
    });
    plan_turn_off_of(read, id.as_str(), named)
}

/// `named` is the line of the project file that names the rule's state, when one does.
fn plan_turn_off_of(
    read: &ProjectFileRead,
    id: &str,
    named: Option<u32>,
) -> Result<ProjectFileTurnOff, TurnOffRefusal> {
    let Some(file) = read.name else {
        return Ok(ProjectFileTurnOff {
            file: ProjectFileName::DbtS2Yml,
            creates_the_file: true,
            replaces: TextSpan::new(0, 0),
            text: format!("{NEW_FILE_HEADER}rules:\n{INDENT}{id}: off\n"),
        });
    };
    let text = &read.text;
    // A file that is there and was not read (too big, unreadable) is not edited blind.
    if text.is_empty() && !read.file.problems.is_empty() {
        return Err(TurnOffRefusal::FileNotRead {
            file: file.as_str(),
        });
    }
    if let Some(line) = named {
        return change_the_state_on(file, text, line, id);
    }
    // A line for the rule that the file's reader found wrong is not written a second time.
    if let Some(line) = find_line_of_key(text, id) {
        return change_the_state_on(file, text, line, id);
    }
    add_a_line_under_rules(file, text, id)
}

/// The line (from 1) under `rules:` whose key is `id`, with or without quotes and case.
/// A key of another part of the file (`style:` has a `coalesce` too) is not the state.
fn find_line_of_key(text: &str, id: &str) -> Option<u32> {
    let mut under_rules = false;
    for (at, line) in text.lines().enumerate() {
        let line = line.strip_prefix('\u{feff}').unwrap_or(line);
        let is_blank_or_comment =
            line.trim().is_empty() || line.trim_start().starts_with('#');
        if !is_blank_or_comment && !line.starts_with([' ', '\t']) {
            under_rules = line.starts_with("rules:");
            continue;
        }
        let key = line.split(':').next().unwrap_or_default();
        let is_the_key = key
            .trim()
            .trim_matches(['"', '\''])
            .eq_ignore_ascii_case(id)
            && line.contains(':');
        if under_rules && !is_blank_or_comment && is_the_key {
            return u32::try_from(at + 1).ok();
        }
    }
    None
}

/// The state is the word after the key's colon: it becomes `off`, and a comment after it
/// stays.
fn change_the_state_on(
    file: ProjectFileName,
    text: &str,
    line: u32,
    id: &str,
) -> Result<ProjectFileTurnOff, TurnOffRefusal> {
    let refused = TurnOffRefusal::StateNotOnItsLine {
        file: file.as_str(),
        rule: id.to_string(),
    };
    let start = line_starts(text)
        .nth((line as usize).saturating_sub(1))
        .ok_or_else(|| refused.clone())?;
    let line_text = text[start..].split('\n').next().unwrap_or_default();
    let after_colon = line_text.find(':').ok_or_else(|| refused.clone())? + 1;
    let rest = &line_text[after_colon..];
    let skipped = rest.len() - rest.trim_start().len();
    let word = &rest[skipped..];
    let length = word
        .find(|character: char| character.is_whitespace() || character == '#')
        .unwrap_or(word.len());
    // `key:` with its state on the next line, or a flow mapping: not for a one-line edit.
    if length == 0 || word.starts_with(['{', '[', '&', '*', '|', '>']) {
        return Err(refused);
    }
    let begin = start + after_colon + skipped;
    Ok(ProjectFileTurnOff {
        file,
        creates_the_file: false,
        replaces: TextSpan::new(begin, begin + length),
        text: "off".to_string(),
    })
}

/// A line under `rules:`, or a `rules:` of its own at the end of the file.
fn add_a_line_under_rules(
    file: ProjectFileName,
    text: &str,
    id: &str,
) -> Result<ProjectFileTurnOff, TurnOffRefusal> {
    let not_in_block_style = TurnOffRefusal::RulesNotInBlockStyle {
        file: file.as_str(),
        rule: id.to_string(),
    };
    // A file that begins with a byte order mark has it before the first key; a file with
    // Windows line ends keeps them in the line that is written.
    let bom = text
        .strip_prefix('\u{feff}')
        .map_or(0, |_| '\u{feff}'.len_utf8());
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<(usize, &str)> = line_starts(text)
        .map(|start| {
            let start = if start == 0 { bom } else { start };
            (start, text[start..].split('\n').next().unwrap_or_default())
        })
        .collect();
    let has_rules_key = |line: &str| {
        line.starts_with("rules:")
            || line.starts_with("\"rules\"")
            || line.starts_with("'rules'")
            || line.starts_with("? rules")
    };
    let found = lines.iter().position(|(_, line)| has_rules_key(line));
    let Some(at) = found else {
        let separator = match text.trim().is_empty() {
            true => String::new(),
            false if text.ends_with('\n') => eol.to_string(),
            false => format!("{eol}{eol}"),
        };
        return Ok(ProjectFileTurnOff {
            file,
            creates_the_file: false,
            replaces: TextSpan::new(text.len(), text.len()),
            text: format!("{separator}rules:{eol}{INDENT}{id}: off{eol}"),
        });
    };
    let (start, line) = lines[at];
    let rest = line.strip_prefix("rules:").unwrap_or("rules").trim();
    if !line.starts_with("rules:") || !(rest.is_empty() || rest.starts_with('#')) {
        return Err(not_in_block_style);
    }
    let indent = lines[at + 1..]
        .iter()
        .map(|(_, next)| *next)
        .find(|next| !next.trim().is_empty() && !next.trim_start().starts_with('#'))
        .map(|next| &next[..next.len() - next.trim_start().len()])
        .filter(|indent| !indent.is_empty())
        .unwrap_or(INDENT);
    let end_of_line = start + line.len();
    let at_the_end = end_of_line == text.len();
    let (place, new_line) = match at_the_end {
        true => (end_of_line, format!("{eol}{indent}{id}: off{eol}")),
        false => (end_of_line + 1, format!("{indent}{id}: off{eol}")),
    };
    Ok(ProjectFileTurnOff {
        file,
        creates_the_file: false,
        replaces: TextSpan::new(place, place),
        text: new_line,
    })
}

/// The offset each line starts at.
fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .filter(move |start| *start < text.len() || (text.is_empty() && *start == 0))
}
