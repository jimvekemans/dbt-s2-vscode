//! The project file that *Create dbt_s2.yml* writes: every rule and every value as it
//! is in force, so that what applied until then stands in the file.

use super::model::{Place, ProjectRule, RuleGroup, RulesInForce, ValueName};
use super::values::{
    ALIAS_WORDS, CASE_WORDS, CAST_WORDS, COALESCE_WORDS, COMMA_WORDS, COUNT_WORDS,
    ELSE_NULL_WORDS, FINAL_CTE_WHEN_WORDS, GUARD_WORDS, IMPORT_ORDER_WORDS, JOIN_WORDS,
    MODE_WORDS, NOT_EQUAL_WORDS, ORDER_WORDS, OUTER_JOIN_WORDS, QUALIFY_ORDER_WORDS,
    QUALIFY_SCOPE_WORDS, StyleValue, UNION_WORDS, describe_indent, word_of,
};
use crate::style::{
    AvoidedFunction, CompiledCustomRule, CustomRuleMode, CustomRuleSpec,
    FunctionRename, ImportSettings, ImportStyle, MaterializeHint, TypeRename,
    plain_line,
};

/// A comment ends at this column; a longer summary is cut at a word.
const LINE_LENGTH: usize = 100;
/// Where the comment of a key starts.
const COMMENT_COLUMN: usize = 28;

const HEADER: &str = "\
# dbt S2: the checks and the house style of this project.
# A rule is on, off or, for a rule to decide, fix. The more specific place wins:
# built in, then your user settings, then this file, then the workspace's settings.
# \"dbt S2: Show Rules\" says what is in force and where it comes from.
# To start from a style pack: extends: [dbt-labs] (singlestore, dbt-labs, ansi-sql, minimal),
# or a relative path to a file of this repository that ends in .yml.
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
    if !rules.custom_rules().is_empty() {
        text.push_str(
            "\n  # Rules that this project defines under `style: custom_rules`.\n",
        );
        for rule in rules.custom_rules() {
            text.push_str(&write_custom_state(rules, rule));
        }
    }
    text.push_str("\nstyle:\n");
    text.push_str(&write_final_cte(rules));
    text.push_str(&write_imports(rules));
    text.push_str(&write_remove_comments(rules));
    text.push_str(&write_avoid_functions(rules));
    text.push_str(&write_options(rules));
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
    let summary = rule.summary_under(rules.settings());
    format!("{head}{}{was}\n", cut_at_a_word(&summary, budget))
}

/// The state of a rule that the project defines, with its summary.
fn write_custom_state(rules: &RulesInForce, rule: &CompiledCustomRule) -> String {
    let in_force = rules.custom_state(rule.id());
    let state = in_force.value().id();
    let was = match in_force.said().is_empty() {
        true => String::new(),
        false => format!(" (was {state} in {})", in_force.place().describe()),
    };
    let head = with_comment_column(&format!("  {}: {state}", rule.id()));
    let budget = LINE_LENGTH.saturating_sub(head.chars().count() + was.chars().count());
    format!(
        "{head}{}{was}\n",
        cut_at_a_word(&plain_line(rule.summary()), budget)
    )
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
        order,
        cte_names,
        materialize,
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
        text.push_str(&format!("    macro: {}\n", scalar(name)));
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
    let defaults = ImportSettings::default();
    if *order != defaults.order {
        text.push_str(&format!(
            "    order: {}\n",
            word_of(&IMPORT_ORDER_WORDS, *order)
        ));
    }
    if *cte_names != defaults.cte_names {
        text.push_str("    cte_names:\n");
        text.push_str(&format!("      ref: {}\n", quote(&cte_names.reference)));
        text.push_str(&format!("      source: {}\n", quote(&cte_names.source)));
    }
    if *materialize == MaterializeHint::Off {
        text.push_str("    materialize_off: true\n");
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
    let mut text = format!("    - name: {}\n", scalar(&function.name));
    if let Some(replacement) = &function.replacement {
        text.push_str(&format!("      use: {}\n", scalar(replacement)));
    }
    if let Some(reason) = &function.reason {
        text.push_str(&format!("      because: {}\n", quote(reason)));
    }
    text
}

/// A YAML text: in single quotes, or in double quotes (escaped as JSON) when it holds a
/// single quote, a line break or another control character.
fn quote(text: &str) -> String {
    // U+2028 and U+2029 end a line for some YAML readers, though they are no control.
    let plain = !text.contains('\'')
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'));
    match plain {
        true => format!("'{text}'"),
        false => serde_json::to_string(text)
            .unwrap_or_else(|_| "''".to_string())
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029"),
    }
}

/// A name as the file has it: as it is when it is a plain word, and quoted when anything
/// else (a word YAML reads as another kind, a space, a colon) could be read as more.
fn scalar(text: &str) -> String {
    let is_word = text
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let means_more = matches!(
        text.to_ascii_lowercase().as_str(),
        "null" | "true" | "false" | "yes" | "no" | "on" | "off" | "y" | "n"
    );
    match is_word && !means_more {
        true => text.to_string(),
        false => quote(text),
    }
}

/// The values beyond the four above, each that a place other than built in names, in
/// the order the file documents them.
fn write_options(rules: &RulesInForce) -> String {
    let mut text = String::new();
    for name in ValueName::ALL
        .into_iter()
        .filter(|name| !name.is_original())
    {
        let Some(in_force) = rules.option(name) else {
            continue;
        };
        let Some(value) = StyleValue::of(name, rules.settings()) else {
            continue;
        };
        if in_force.place() == Place::BuiltIn {
            continue;
        }
        let was = describe_where_set(in_force.place());
        text.push_str(&write_option(&value, was.trim_start()));
    }
    text
}

/// One value, with the comment that says where it was set.
fn write_option(value: &StyleValue, was: &str) -> String {
    let key = format!("  {}:", value.name().id());
    let head = |inline: &str| match (inline.is_empty(), was.is_empty()) {
        (_, true) => format!("{key}{inline}\n"),
        (_, false) => {
            format!("{}{was}\n", with_comment_column(&format!("{key}{inline}")))
        }
    };
    let word = |word: &str| head(&format!(" {word}"));
    match value {
        StyleValue::Extends(_) => String::new(),
        StyleValue::NotEqual(value) => word(&quote(word_of(&NOT_EQUAL_WORDS, *value))),
        StyleValue::AliasAs(value) => format!(
            "{}    columns: {}\n    tables: {}\n",
            head(""),
            word_of(&ALIAS_WORDS, value.columns),
            word_of(&ALIAS_WORDS, value.tables)
        ),
        StyleValue::JoinType(value) => word(word_of(&JOIN_WORDS, *value)),
        StyleValue::OuterJoin(value) => word(word_of(&OUTER_JOIN_WORDS, *value)),
        StyleValue::CastStyle(value) => word(word_of(&CAST_WORDS, *value)),
        StyleValue::Coalesce(value) => word(word_of(&COALESCE_WORDS, *value)),
        StyleValue::UnionDistinct(value) => word(word_of(&UNION_WORDS, *value)),
        StyleValue::OrderDirection(value) => word(word_of(&ORDER_WORDS, *value)),
        StyleValue::CountStar(value) => word(word_of(&COUNT_WORDS, *value)),
        StyleValue::ElseNull(value) => word(word_of(&ELSE_NULL_WORDS, *value)),
        StyleValue::QualifyColumns(value) => format!(
            "{}    scope: {}\n    order_by: {}\n",
            head(""),
            word_of(&QUALIFY_SCOPE_WORDS, value.scope),
            word_of(&QUALIFY_ORDER_WORDS, value.order_by)
        ),
        StyleValue::FinalCteWhen(value) => word(word_of(&FINAL_CTE_WHEN_WORDS, *value)),
        StyleValue::SqlCase(value) => format!(
            "{}    keywords: {}\n    functions: {}\n    types: {}\n",
            head(""),
            word_of(&CASE_WORDS, value.keywords),
            word_of(&CASE_WORDS, value.functions),
            word_of(&CASE_WORDS, value.types)
        ),
        StyleValue::Layout(value) => format!(
            "{}    indent: {}\n    commas: {}\n",
            head(""),
            quote(&describe_indent(value.indent)),
            word_of(&COMMA_WORDS, value.commas)
        ),
        StyleValue::FunctionRenames(renames) => write_list(
            head,
            renames.is_empty(),
            renames.iter().map(write_function_rename),
        ),
        StyleValue::TypeRenames(renames) => write_list(
            head,
            renames.is_empty(),
            renames.iter().map(write_type_rename),
        ),
        StyleValue::CustomRules(rules) => {
            write_list(head, rules.is_empty(), rules.iter().map(write_custom_rule))
        }
    }
}

/// A key whose value is a list of entries; `[]` when there is none.
fn write_list(
    head: impl Fn(&str) -> String,
    is_empty: bool,
    entries: impl Iterator<Item = String>,
) -> String {
    match is_empty {
        true => head(" []"),
        false => format!("{}{}", head(""), entries.collect::<String>()),
    }
}

fn write_function_rename(rename: &FunctionRename) -> String {
    let mut text = format!(
        "    - from: {}\n      to: {}\n",
        scalar(&rename.from),
        scalar(&rename.to)
    );
    if let Some(arity) = rename.arity {
        text.push_str(&format!("      arity: {arity}\n"));
    }
    if let Some(because) = &rename.because {
        text.push_str(&format!("      because: {}\n", quote(because)));
    }
    if rename.mode == CustomRuleMode::Decide {
        text.push_str("      mode: decide\n");
    }
    text
}

fn write_type_rename(rename: &TypeRename) -> String {
    format!(
        "    - from: {}\n      to: {}\n",
        quote(&rename.from),
        quote(&rename.to)
    )
}

fn write_custom_rule(rule: &CustomRuleSpec) -> String {
    let mut text = format!(
        "    - id: {}\n      summary: {}\n      match: {}\n",
        rule.id,
        quote(&rule.summary),
        quote(rule.pattern.as_str())
    );
    if let Some(replacement) = &rule.replacement {
        text.push_str(&format!("      replace: {}\n", quote(replacement.as_str())));
    }
    if let Some(because) = &rule.because {
        text.push_str(&format!("      because: {}\n", quote(because)));
    }
    let default_mode = match rule.replacement {
        Some(_) => CustomRuleMode::Fix,
        None => CustomRuleMode::Decide,
    };
    if rule.mode != default_mode {
        text.push_str(&format!(
            "      mode: {}\n",
            word_of(&MODE_WORDS, rule.mode)
        ));
    }
    if !rule.guards.is_empty() {
        text.push_str("      where:\n");
        for (variable, guard) in &rule.guards {
            text.push_str(&format!(
                "        {variable}: {}\n",
                word_of(&GUARD_WORDS, *guard)
            ));
        }
    }
    text
}
