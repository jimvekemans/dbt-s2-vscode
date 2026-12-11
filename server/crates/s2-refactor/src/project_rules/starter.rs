//! The project file that *Create dbt_s2.yml* writes: every rule and every value as it
//! is in force, so that what applied until then stands in the file.

use super::model::{Place, ProjectRule, RuleGroup, RulesInForce};
use crate::style::{AvoidedFunction, ImportSettings, ImportStyle};

/// A comment ends at this column; a longer summary is cut at a word.
const LINE_LENGTH: usize = 100;
/// Where the comment of a key starts.
const COMMENT_COLUMN: usize = 28;

const HEADER: &str = "\
# dbt S2: the checks and the house style of this project.
# A rule is on, off or, for a rule to decide, fix. The more specific place wins:
# built in, then your user settings, then this file, then the workspace's settings.
# \"dbt S2: Show Rules\" says what is in force and where it comes from.
";

/// The comment above each group of rules.
fn describe_group(group: RuleGroup) -> &'static str {
    match group {
        RuleGroup::Written => {
            "  # Style rules that Refactor File writes. Each change is proven to return the same.\n"
        }
        RuleGroup::ToDecide => {
            "  # Style rules to decide. `fix` lets Refactor File make the fix; it changes what a\n  # model returns in the cases that Explain Rule names.\n"
        }
        RuleGroup::Check => "  # Checks.\n",
    }
}

pub fn write_project_file(rules: &RulesInForce) -> String {
    let mut text = format!("{HEADER}rules:\n");
    for (position, group) in RuleGroup::ALL.into_iter().enumerate() {
        if position > 0 {
            text.push('\n');
        }
        text.push_str(describe_group(group));
        for rule in ProjectRule::all().filter(|rule| rule.group() == group) {
            text.push_str(&write_rule(rules, rule));
        }
    }
    text.push_str("\nstyle:\n");
    text.push_str(&write_final_cte(rules));
    text.push_str(&write_imports(rules));
    text.push_str(&write_remove_comments(rules));
    text.push_str(&write_avoid_functions(rules));
    text
}

fn write_rule(rules: &RulesInForce, rule: ProjectRule) -> String {
    let in_force = rules.rule(rule);
    let state = in_force.value().id();
    let was = match in_force.place() {
        Place::BuiltIn => String::new(),
        place => format!(" (was {state} in {})", place.describe()),
    };
    let key = format!("  {}: {state}", rule.id());
    let head = with_comment_column(&key);
    let budget = LINE_LENGTH.saturating_sub(head.chars().count() + was.chars().count());
    format!("{head}{}{was}\n", cut_at_a_word(rule.summary(), budget))
}

/// `key` and the spaces to the comment column, then `# `.
fn with_comment_column(key: &str) -> String {
    let spaces = COMMENT_COLUMN.saturating_sub(key.chars().count()).max(2);
    format!("{key}{}# ", " ".repeat(spaces))
}

/// The text, or its words that fit with ` …` after them.
fn cut_at_a_word(text: &str, budget: usize) -> String {
    if text.chars().count() <= budget {
        return text.to_string();
    }
    let mut kept = String::new();
    for word in text.split(' ') {
        let longer = match kept.is_empty() {
            true => word.to_string(),
            false => format!("{kept} {word}"),
        };
        if longer.chars().count() + 2 > budget {
            break;
        }
        kept = longer;
    }
    format!("{kept} …")
}

/// ` (was set in your user settings)`, for a value a place named.
fn describe_where_set(place: Place) -> String {
    match place {
        Place::BuiltIn => String::new(),
        place => format!(" (was set in {})", place.describe()),
    }
}

fn write_final_cte(rules: &RulesInForce) -> String {
    let in_force = rules.final_cte();
    let key = format!("  final_cte: {}", in_force.value());
    format!(
        "{}the name of the last CTE{}\n",
        with_comment_column(&key),
        describe_where_set(in_force.place())
    )
}

fn write_imports(rules: &RulesInForce) -> String {
    let in_force = rules.imports();
    let ImportSettings {
        style,
        macro_name,
        call,
        entries,
    } = in_force.value();
    let mut text = match in_force.place() {
        Place::BuiltIn => "  imports:\n".to_string(),
        place => format!(
            "{}{}\n",
            with_comment_column("  imports:"),
            describe_where_set(place).trim_start()
        ),
    };
    let style_word = match style {
        ImportStyle::Cte => "cte",
        ImportStyle::Macro => "macro",
    };
    text.push_str(&format!(
        "{}cte, or macro with `macro`, `call` and `entries`\n",
        with_comment_column(&format!("    style: {style_word}"))
    ));
    if let Some(name) = macro_name {
        text.push_str(&format!("    macro: {name}\n"));
    }
    if let Some(call) = call {
        text.push_str(&format!("    call: {}\n", quote(call)));
    }
    if entries.reference.is_some() || entries.source.is_some() {
        text.push_str("    entries:\n");
        let named = [("ref", &entries.reference), ("source", &entries.source)];
        for (key, entry) in named {
            if let Some(entry) = entry {
                text.push_str(&format!("      {key}: {}\n", quote(entry)));
            }
        }
    }
    text
}

fn write_remove_comments(rules: &RulesInForce) -> String {
    let in_force = rules.remove_comments_starting_with();
    let texts = in_force.value();
    let key = "  remove_comments_starting_with:";
    let head = match in_force.place() {
        Place::BuiltIn if texts.is_empty() => return format!("{key} []\n"),
        Place::BuiltIn => format!("{key}\n"),
        place if texts.is_empty() => format!(
            "{}{}\n",
            with_comment_column(&format!("{key} []")),
            describe_where_set(place).trim_start()
        ),
        place => format!(
            "{}{}\n",
            with_comment_column(key),
            describe_where_set(place).trim_start()
        ),
    };
    let items: String = texts
        .iter()
        .map(|text| format!("    - {}\n", quote(text)))
        .collect();
    format!("{head}{items}")
}

fn write_avoid_functions(rules: &RulesInForce) -> String {
    let in_force = rules.avoid_functions();
    let functions = in_force.value();
    let key = "  avoid_functions:";
    let head = match (in_force.place(), functions.is_empty()) {
        (Place::BuiltIn, true) => return format!("{key} []\n"),
        (Place::BuiltIn, false) => format!("{key}\n"),
        (place, true) => format!(
            "{}{}\n",
            with_comment_column(&format!("{key} []")),
            describe_where_set(place).trim_start()
        ),
        (place, false) => format!(
            "{}{}\n",
            with_comment_column(key),
            describe_where_set(place).trim_start()
        ),
    };
    let items: String = functions.iter().map(write_avoided).collect();
    format!("{head}{items}")
}

fn write_avoided(function: &AvoidedFunction) -> String {
    let mut text = format!("    - name: {}\n", function.name);
    if let Some(replacement) = &function.replacement {
        text.push_str(&format!("      use: {replacement}\n"));
    }
    if let Some(reason) = &function.reason {
        text.push_str(&format!("      because: {}\n", quote(reason)));
    }
    text
}

/// A YAML text: in single quotes, or in double quotes (escaped as JSON) when it holds a
/// single quote, a line break or another control character.
fn quote(text: &str) -> String {
    let plain = !text.contains('\'') && !text.chars().any(char::is_control);
    match plain {
        true => format!("'{text}'"),
        false => serde_json::to_string(text).unwrap_or_else(|_| "''".to_string()),
    }
}
