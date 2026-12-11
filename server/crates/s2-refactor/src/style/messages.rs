//! Every text a user reads from the style rules. `fixtures/edit/goldens/style.md` is
//! their spec.

/// A text that came from the project's own files, as one plain line: no markup of its
/// own, no line break, no control character, and not longer than a sentence.
pub(crate) fn plain_line(text: &str) -> String {
    const LONGEST: usize = 120;
    let spaced: String = text
        .chars()
        .map(|character| {
            if character.is_control() {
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

// ---- the project file -----------------------------------------------------------

/// Where a key stands in `dbt_s2.yml`, as a problem names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Under {
    Top,
    Style,
    Imports,
    Entries,
    AvoidEntry,
}

impl Under {
    fn describe(self) -> &'static str {
        match self {
            Under::Top => "of dbt_s2.yml",
            Under::Style => "under `style`",
            Under::Imports => "under `style.imports`",
            Under::Entries => "under `style.imports.entries`",
            Under::AvoidEntry => "of an `avoid_functions` entry",
        }
    }
}

pub(crate) fn unknown_key(
    key: &str,
    under: Under,
    keys: &[&str],
    nearest: Option<&str>,
) -> String {
    let near = match nearest {
        Some(name) => format!(" Did you mean `{name}`?"),
        None => String::new(),
    };
    format!(
        "`{}` is not a key {}. The keys are: {}.{near}",
        plain_line(key),
        under.describe(),
        keys.join(", "),
    )
}

pub(crate) fn wrong_kind(path: &str, wanted: &str, found: &str) -> String {
    format!("`{path}` must be {wanted}; here it is {found}.")
}

pub(crate) fn unknown_rule(name: &str, nearest: Option<&str>) -> String {
    let first = format!("`{}` is not a style rule.", plain_line(name));
    match nearest {
        Some(rule) => format!("{first} Did you mean `{rule}`?"),
        None => format!("{first} See \"dbt S2: Explain Lint Rule\" for the names."),
    }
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

/// A rule in `style.decided` that a project cannot decide, and why.
pub(crate) fn not_decidable(rule: super::StyleRule) -> String {
    use super::StyleRule;
    let why = match rule {
        StyleRule::UnionDistinct => {
            "it has two fixes (`union all` keeps duplicate rows, `union distinct` removes \
             them), and the choice is each place's"
        }
        StyleRule::AvoidFunction => {
            "it has no fix: the function the project names in its place may take other \
             arguments"
        }
        _ => "it is not a rule to decide: Refactor File makes it without being told",
    };
    let decidable: Vec<&str> =
        StyleRule::DECIDABLE.iter().map(|rule| rule.id()).collect();
    format!(
        "`{}` cannot be decided: {why}. The rules a project can decide are: {}.",
        rule.id(),
        decidable.join(", ")
    )
}

pub(crate) fn avoid_entry_needs_a_name() -> String {
    "An `avoid_functions` entry needs a `name`.".to_string()
}

pub(crate) fn macro_style_needs_a_macro() -> String {
    "`style.imports.style` is `macro`, but `style.imports.macro` names no macro."
        .to_string()
}

pub(crate) fn call_needs_one_entries_line(found: &str) -> String {
    format!(
        "`style.imports.call` must have one line that is `{{entries}}`; here it has {found}."
    )
}

pub(crate) fn call_not_found_again(macro_name: &str) -> String {
    format!(
        "`style.imports.call` must be one `{{{{ {}([…]) }}}}` with its list written out, or the call it writes is not found again.",
        plain_line(macro_name)
    )
}

pub(crate) fn not_yaml(reason: &str) -> String {
    format!(
        "dbt_s2.yml is not YAML that dbt S2 can read, so none of it applies: {}",
        plain_line(reason)
    )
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
