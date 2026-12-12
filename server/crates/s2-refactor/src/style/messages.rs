//! Every text a user reads from the style rules. `fixtures/edit/goldens/style.md` is
//! their spec.

/// A text that came from the project's own files, as one plain line: no markup of its
/// own, no line break, no control character, and not longer than a sentence.
pub(crate) fn plain_line(text: &str) -> String {
    const LONGEST: usize = 120;
    let spaced: String = text
        .chars()
        .map(|character| {
            if character.is_control() || is_format_character(character) {
                ' '
            } else {
                character
            }
        })
        .map(|character| if character == '`' { '\'' } else { character })
        .collect();
    let clean = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    match clean.chars().count() > LONGEST {
        true => format!("{}…", clean.chars().take(LONGEST).collect::<String>()),
        false => clean,
    }
}

/// A character that is no letter and shows nothing, but changes how the text around it
/// reads or shows: a mark that turns the text right to left, a joiner, a zero-width space,
/// a byte order mark, a tag (the Unicode category Cf).
fn is_format_character(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// `1 change`, `2 changes`.
pub fn describe_count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// The lens above the first line of a model with something to change.
pub fn describe_style_lens(changes: usize) -> String {
    format!(
        "House style · {}",
        describe_count(changes, "change", "changes")
    )
}

/// What *Refactor File* says once the change is applied.
pub(crate) struct Applied<'a> {
    pub file: &'a str,
    pub changes: usize,
    pub rules: usize,
    pub columns: usize,
    pub to_decide: usize,
}

pub(crate) fn applied_message(applied: &Applied) -> String {
    let Applied {
        file,
        changes,
        rules,
        columns,
        to_decide,
    } = applied;
    let main = format!(
        "Refactored {file}: {} by {}. It returns the same {} from the same inputs.",
        describe_count(*changes, "change", "changes"),
        describe_count(*rules, "rule", "rules"),
        describe_count(*columns, "column", "columns"),
    );
    match to_decide {
        0 => main,
        1 => format!("{main} 1 thing is left for you to decide (Problems)."),
        many => format!("{main} {many} things are left for you to decide (Problems)."),
    }
}

pub(crate) fn nothing_to_do_message(file: &str) -> String {
    format!("{file} already follows the house style.")
}

/// Nothing was changed, but places were left as they were or are for the author to decide;
/// a part that is 0 is left out.
pub(crate) fn nothing_changed_message(
    file: &str,
    left: usize,
    to_decide: usize,
) -> String {
    let left_part = match left {
        0 => None,
        1 => Some("1 place is left as it was".to_string()),
        many => Some(format!("{many} places are left as they were")),
    };
    let decide_part = match (to_decide, left_part.is_some()) {
        (0, _) => None,
        (1, true) => Some("1 is for you to decide".to_string()),
        (many, true) => Some(format!("{many} are for you to decide")),
        (1, false) => Some("1 place is for you to decide".to_string()),
        (many, false) => Some(format!("{many} places are for you to decide")),
    };
    let parts: Vec<String> = left_part.into_iter().chain(decide_part).collect();
    format!("Nothing was changed in {file}: {}.", parts.join(", "))
}

pub(crate) fn nothing_proven_message(file: &str) -> String {
    format!("Nothing was changed in {file}: no change could be proven safe.")
}

pub(crate) fn not_compiling_message(file: &str) -> String {
    format!("{file} does not compile: fix that first.")
}

pub(crate) const NOT_A_MODEL_MESSAGE: &str =
    "Refactor File works on a model of the project.";

pub(crate) const TYPES_OFFLINE: &str = "Types were not checked: dbt S2 is offline.";
pub(crate) const TYPES_NOT_CHECKED: &str = "Types were not checked.";
pub(crate) const TYPES_SAME: &str =
    "SingleStore gives every column the same type as before.";

pub(crate) fn same_result(columns: usize) -> String {
    format!(
        "The model returns the same {}, in the same order, from the same columns of \
         the same inputs.",
        describe_count(columns, "column", "columns")
    )
}

// ---- the project file and the settings -------------------------------------------

/// `under` says where the key stands: `under `style``, `of dbt_s2.yml`.
pub(crate) fn unknown_key(
    key: &str,
    under: &str,
    keys: &[&str],
    nearest: Option<&str>,
) -> String {
    let near = match nearest {
        Some(name) => format!(" Did you mean `{name}`?"),
        None => String::new(),
    };
    format!(
        "`{}` is not a key {under}. The keys are: {}.{near}",
        plain_line(key),
        keys.join(", "),
    )
}

pub(crate) fn wrong_kind(path: &str, wanted: &str, found: &str) -> String {
    format!("`{path}` must be {wanted}; here it is {found}.")
}

pub(crate) fn no_rule_named(name: &str, nearest: Option<&str>) -> String {
    let first = format!("no rule is named `{}`.", plain_line(name));
    match nearest {
        Some(rule) => format!("{first} Did you mean `{rule}`?"),
        None => format!("{first} The rules are listed by dbt S2: Show Rules."),
    }
}

/// `fix` for a rule that has no one fix to decide.
pub(crate) fn no_fix_to_decide(rule: crate::project_rules::ProjectRule) -> String {
    use super::StyleRule;
    use crate::project_rules::ProjectRule;
    match rule {
        ProjectRule::Style(StyleRule::UnionDistinct) => {
            "`union-distinct` has two fixes (`union all` keeps duplicate rows, `union \
             distinct` removes them), and the choice is each place's: write `on` or `off`."
                .to_string()
        }
        other => format!(
            "`{}` has no fix to decide: write `on` or `off`.",
            other.id()
        ),
    }
}

/// A key the file has twice in one mapping.
pub(crate) fn named_a_second_time(key: &str, first_line: u32) -> String {
    format!(
        "`{}` is named a second time: dbt S2 reads line {first_line}.",
        plain_line(key)
    )
}

/// `style.off` and `style.decided`, which went: how the same is written now.
pub(crate) fn written_under_rules(key: &str, rule: &str, state: &str) -> String {
    format!("`{key}` is written under `rules:`, one line per rule: `{rule}: {state}`.")
}

pub(crate) fn unknown_place(place: &str, path: &str, places: &[&str]) -> String {
    let list = places
        .iter()
        .map(|name| format!("{{{name}}}"))
        .collect::<Vec<_>>()
        .join(", ");
    let noun = if places.len() == 1 {
        "place is"
    } else {
        "places are"
    };
    format!(
        "`{{{}}}` is not a place of `{path}`. Its {noun}: {list}.",
        plain_line(place)
    )
}

/// `entry`: `An `avoid_functions` entry`, or an entry of the setting.
pub(crate) fn avoid_entry_needs_a_name(entry: &str) -> String {
    format!("{entry} needs a `name`.")
}

/// `imports`: the path of the imports, `style.imports` or the setting.
pub(crate) fn macro_style_needs_a_macro(imports: &str) -> String {
    format!("`{imports}.style` is `macro`, but `{imports}.macro` names no macro.")
}

pub(crate) fn call_needs_one_entries_line(call: &str, found: &str) -> String {
    format!("`{call}` must have one line that is `{{entries}}`; here it has {found}.")
}

pub(crate) fn call_not_found_again(call: &str, macro_name: &str) -> String {
    format!(
        "`{call}` must be one `{{{{ {}([…]) }}}}` with its list written out, or the call it writes is not found again.",
        plain_line(macro_name)
    )
}

pub(crate) fn not_yaml(file: &str, reason: &str) -> String {
    format!(
        "{file} is not YAML that dbt S2 can read, so none of it applies: `{}`",
        plain_line(reason)
    )
}

pub(crate) fn too_big(file: &str, bytes: usize, most: usize) -> String {
    format!(
        "{file} is {} KB; dbt S2 reads a project file of up to {} KB, so none of it applies.",
        bytes.div_ceil(1024),
        most / 1024
    )
}

pub(crate) fn too_deep(file: &str, most: usize) -> String {
    format!(
        "{file} nests lists or mappings more than {most} levels deep, so none of it applies."
    )
}

pub(crate) fn has_anchors(file: &str) -> String {
    format!(
        "{file} uses an anchor or an alias (`&name`, `*name`): anchors and aliases are not read, so none of it applies."
    )
}

/// `fix` for a rule of the project that has nothing to write.
pub(crate) fn custom_fix_needs_a_replacement(id: &str) -> String {
    format!(
        "`{}` has no `replace`, so there is no fix to make: write `on` or `off`.",
        plain_line(id)
    )
}

/// More rules than a project may define.
pub(crate) fn too_many_rules(most: usize, left_out: usize) -> String {
    format!(
        "the project defines more than {most} rules (the shorthands `function_renames` and `type_renames` count too): the last {left_out} are not read."
    )
}

pub(crate) fn fix_needs_a_replacement(path: &str) -> String {
    format!(
        "`{path}` is `fix`, but the rule has no `replace` to write: it only finds (`decide`)."
    )
}

pub(crate) fn too_many_entries(path: &str, most: usize) -> String {
    format!("`{path}` holds more than {most} entries: the rest are not read.")
}

pub(crate) fn rule_defined_twice(path: &str, id: &str) -> String {
    format!(
        "`{path}`: a rule `{}` is defined above: the first one stands.",
        plain_line(id)
    )
}

/// A key a rule's entry must have.
pub(crate) fn rule_needs(path: &str, key: &str) -> String {
    format!("`{path}` needs a `{key}`.")
}

pub(crate) fn id_problem(path: &str, reason: &str) -> String {
    format!("`{path}`: {}.", plain_line(reason))
}

/// A pattern or a replacement that cannot be used: `error` is the compiler's reason.
pub(crate) fn pattern_problem(path: &str, error: &str) -> String {
    format!("`{path}`: {}", plain_line(error))
}

pub(crate) fn cte_name_is_no_name(path: &str) -> String {
    format!(
        "`{path}` must be a name of letters, digits and `_`, with the places it may have."
    )
}

pub(crate) fn extends_wants_texts(path: &str, found: &str) -> String {
    format!(
        "`{path}` must be a list of preset names and paths, as texts; here it holds {found}."
    )
}

pub(crate) fn extends_too_long(path: &str, most: usize) -> String {
    format!("`{path}` lists more than {most} entries: the rest are not read.")
}

pub(crate) fn extends_problem_text(error: &str, via: Option<&str>) -> String {
    match via {
        Some(via) => format!("{error} (reached through `{via}`)"),
        None => error.to_string(),
    }
}

/// The last problem of a list that is cut.
pub(crate) fn more_problems(hidden: usize) -> String {
    let noun = if hidden == 1 { "problem" } else { "problems" };
    format!("{hidden} more {noun} are not listed: fix the ones above first.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_from_the_repository_is_one_plain_line() {
        assert_eq!(
            plain_line("it `breaks`\nthe\tline \u{7} [x](y)"),
            "it 'breaks' the line [x](y)"
        );
        let long = "x".repeat(300);
        assert_eq!(plain_line(&long).chars().count(), 121);
    }

    #[test]
    fn counts_are_singular_for_one() {
        assert_eq!(describe_count(1, "change", "changes"), "1 change");
        assert_eq!(describe_count(0, "change", "changes"), "0 changes");
        assert_eq!(describe_style_lens(16), "House style · 16 changes");
        assert_eq!(describe_style_lens(1), "House style · 1 change");
    }
}
