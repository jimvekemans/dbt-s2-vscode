//! What is in force, as people read it: *Show Rules* (Markdown), `dbt-s2 rules` (plain
//! columns), and the end of *Explain Rule*. A text from the project file or the settings
//! is one plain line inside backticks, and a `|` cannot end a cell.

use super::model::{
    InForce, Place, PlaceKind, ProjectRule, RuleGroup, RuleState, RulesInForce,
    ValueName,
};
use crate::style::{AvoidedFunction, ImportSettings, ImportStyle, plain_line};

const CHANGE_IN_THE_EDITOR: &str = "To change a rule: the light bulb on one of its findings, \
                                    `dbtS2.rules` in the settings, or `rules:` in dbt_s2.yml.";
const CHANGE_ON_THE_COMMAND_LINE: &str =
    "To change a rule: `rules:` in dbt_s2.yml, or `dbtS2.rules` in the settings.";

/// *Show Rules*: every rule in exactly one table, in the registry's order, with its state
/// and the place that named it; the values; the problems.
pub fn describe_show_rules(rules: &RulesInForce, project: &str) -> String {
    let mut text = format!(
        "# Rules of {}\n\n{}\n",
        escape_markdown(project),
        describe_order(rules)
    );
    for group in RuleGroup::ALL {
        text.push_str(&format!(
            "\n## {}\n\n| Rule | State | Named by | What it is |\n|---|---|---|---|\n",
            group.title()
        ));
        for rule in ProjectRule::all().filter(|rule| rule.group() == group) {
            let row = RuleRow::of(rules, rule);
            text.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                rule.id(),
                row.state,
                row.named_by,
                escape_cell(&row.what)
            ));
        }
    }
    text.push_str(
        "\n## Values of the house style\n\n| Value | In force | Named by |\n|---|---|---|\n",
    );
    for name in ValueName::ALL {
        let row = ValueRow::of(rules, name);
        text.push_str(&format!(
            "| {} | {} | {} |\n",
            name.id(),
            escape_cell(&row.in_force),
            escape_cell(&row.named_by)
        ));
    }
    if !rules.problems().is_empty() {
        text.push_str("\n## Problems\n\n");
        for problem in rules.problems() {
            text.push_str(&format!("- {}\n", problem.describe()));
        }
    }
    text.push_str(&format!("\n{CHANGE_IN_THE_EDITOR}\n"));
    text
}

/// `dbt-s2 rules`: the content of *Show Rules* as plain columns, after the line that says
/// what was read.
pub fn describe_rules_plainly(rules: &RulesInForce, rules_from: &[String]) -> String {
    let mut text = format!(
        "{}\n\n{}\n",
        describe_rules_from(rules_from),
        describe_order(rules)
    );
    for group in RuleGroup::ALL {
        text.push_str(&format!("\n{}\n", group.title()));
        for rule in ProjectRule::all().filter(|rule| rule.group() == group) {
            let row = RuleRow::of(rules, rule);
            text.push_str(&format!(
                "  {}{}{}{}\n",
                pad(rule.id(), 18),
                pad(row.state, 5),
                pad(&row.named_by, 26),
                row.what
            ));
        }
    }
    text.push_str("\nValues of the house style\n");
    for name in ValueName::ALL {
        let row = ValueRow::of(rules, name);
        text.push_str(&format!(
            "  {}{}{}\n",
            pad(name.id(), 31),
            pad(&row.in_force, 27),
            row.named_by
        ));
    }
    if !rules.problems().is_empty() {
        text.push_str("\nProblems\n");
        for problem in rules.problems() {
            text.push_str(&format!("  {}\n", problem.describe()));
        }
    }
    text.push_str(&format!("\n{CHANGE_ON_THE_COMMAND_LINE}\n"));
    text
}

/// `Rules: built in, dbt_s2.yml, .vscode/settings.json`: the first line of `lint`,
/// `style` and `rules`.
pub fn describe_rules_from(rules_from: &[String]) -> String {
    format!("Rules: {}", rules_from.join(", "))
}

/// The end of *Explain Rule*: the rule's state in the project, and who says so.
pub fn describe_rule_in_force(
    rules: &RulesInForce,
    rule: ProjectRule,
    project: &str,
) -> String {
    let in_force = rules.rule(rule);
    let state = in_force.value().id();
    let project = name_the_project(project);
    let first = match in_force.place() {
        Place::BuiltIn => {
            format!(
                "In {project}, `{}` is {state}, as built in: no place names it.",
                rule.id()
            )
        }
        place => format!(
            "In {project}, `{}` is {state}: {}.",
            rule.id(),
            place.describe_naming()
        ),
    };
    let others = describe_overruled(in_force, |state| state.id().to_string());
    [first, others]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The project's name in a sentence: a name of letters, digits and `_` as it is, any other
/// (a folder's) as one line of plain text inside a code span.
fn name_the_project(project: &str) -> String {
    let plain = plain_line(project);
    match crate::names::is_plain_name(&plain) {
        true => plain,
        false => format!("`{plain}`"),
    }
}

/// What someone set in a place since `before`, though a more specific place names it:
/// one sentence for each rule or value, that says so and who wins.
pub fn describe_what_changes_nothing(
    before: &RulesInForce,
    now: &RulesInForce,
    project: &str,
) -> Vec<String> {
    let project = name_the_project(project);
    let mut sentences = Vec::new();
    for rule in ProjectRule::all() {
        let is = now.rule(rule);
        let stays = format!("stays {}", is.value().id());
        sentences.extend(describe_overruled_changes(
            rule.id(),
            &stays,
            &project,
            before.rule(rule),
            is,
        ));
    }
    let stays = "stays as it is";
    sentences.extend(describe_overruled_changes(
        ValueName::FinalCte.id(),
        stays,
        &project,
        before.final_cte(),
        now.final_cte(),
    ));
    sentences.extend(describe_overruled_changes(
        ValueName::Imports.id(),
        stays,
        &project,
        before.imports(),
        now.imports(),
    ));
    sentences.extend(describe_overruled_changes(
        ValueName::RemoveCommentsStartingWith.id(),
        stays,
        &project,
        before.remove_comments_starting_with(),
        now.remove_comments_starting_with(),
    ));
    sentences.extend(describe_overruled_changes(
        ValueName::AvoidFunctions.id(),
        stays,
        &project,
        before.avoid_functions(),
        now.avoid_functions(),
    ));
    cut_to_a_few(sentences)
}

/// A change of many rules at once is three sentences and one that counts the rest.
fn cut_to_a_few(mut sentences: Vec<String>) -> Vec<String> {
    const MOST: usize = 3;
    let more = sentences.len().saturating_sub(MOST);
    if more > 1 {
        sentences.truncate(MOST);
        sentences.push(format!(
            "{more} more settings change nothing in the same way: Show Rules lists every rule and the place that named it."
        ));
    }
    sentences
}

/// A sentence for each place that names `what` differently than before and is not the
/// one in force.
fn describe_overruled_changes<T: Clone + PartialEq>(
    what: &str,
    stays: &str,
    project: &str,
    was: &InForce<T>,
    is: &InForce<T>,
) -> Vec<String> {
    let winner = is.place().kind();
    let (names, wins) = match winner.is_plural() {
        true => (
            format!("{} name it", winner.describe()),
            "they win".to_string(),
        ),
        false => (
            format!("{} names it", winner.describe()),
            format!("{} wins", describe_as_winner(winner)),
        ),
    };
    let overruled = is.said().len().saturating_sub(1);
    is.said()[..overruled]
        .iter()
        .filter(|said| {
            was.said_by(said.place.kind())
                .is_none_or(|before| before.value != said.value)
        })
        .map(|said| {
            let place = said.place.kind().describe();
            format!("`{what}` {stays} in {project}: {names}, and {wins} over {place}.")
        })
        .collect()
}

/// How a sentence names the place that wins, where the place was named just before.
fn describe_as_winner(kind: PlaceKind) -> String {
    match kind {
        PlaceKind::ProjectFile(_) => "the project file".to_string(),
        other => other.describe().to_string(),
    }
}

/// `Each rule takes its state …: built in, then your user settings, then dbt_s2.yml.`
fn describe_order(rules: &RulesInForce) -> String {
    let mut places: Vec<PlaceKind> = Vec::new();
    for kind in rules.places_read() {
        if !places.contains(kind) {
            places.push(*kind);
        }
    }
    let names: Vec<&str> = places.iter().map(|kind| kind.describe()).collect();
    format!(
        "Each rule takes its state from the most specific place that names it:\n{}.",
        names.join(", then ")
    )
}

/// What a row of the rules says.
struct RuleRow {
    state: &'static str,
    named_by: String,
    /// The summary, then what less specific places said.
    what: String,
}

impl RuleRow {
    fn of(rules: &RulesInForce, rule: ProjectRule) -> RuleRow {
        let in_force = rules.rule(rule);
        let others =
            describe_overruled(in_force, |state: &RuleState| state.id().to_string());
        let what = match others.is_empty() {
            true => rule.summary().to_string(),
            false => format!("{}. {others}", rule.summary()),
        };
        RuleRow {
            state: in_force.value().id(),
            named_by: in_force.place().describe(),
            what,
        }
    }
}

/// What a row of the values says.
struct ValueRow {
    in_force: String,
    /// The place, then what less specific places said.
    named_by: String,
}

impl ValueRow {
    fn of(rules: &RulesInForce, name: ValueName) -> ValueRow {
        match name {
            ValueName::FinalCte => ValueRow::from(rules.final_cte(), |name| {
                format!("`{}`", plain_line(name))
            }),
            ValueName::Imports => ValueRow::from(rules.imports(), describe_imports),
            ValueName::RemoveCommentsStartingWith => {
                ValueRow::from(rules.remove_comments_starting_with(), |texts| {
                    describe_texts(texts.iter().map(String::as_str))
                })
            }
            ValueName::AvoidFunctions => ValueRow::from(
                rules.avoid_functions(),
                |functions: &Vec<AvoidedFunction>| {
                    describe_texts(
                        functions.iter().map(|function| function.name.as_str()),
                    )
                },
            ),
        }
    }

    fn from<T: Clone + PartialEq>(
        in_force: &InForce<T>,
        describe: impl Fn(&T) -> String,
    ) -> ValueRow {
        let place = in_force.place().describe();
        let others = describe_overruled(in_force, &describe);
        ValueRow {
            in_force: describe(in_force.value()),
            named_by: match others.is_empty() {
                true => place,
                false => format!("{place}. {others}"),
            },
        }
    }
}

/// `dbt_s2.yml, line 4, says on. Your user settings say off.`
fn describe_overruled<T: Clone + PartialEq>(
    in_force: &InForce<T>,
    describe: impl Fn(&T) -> String,
) -> String {
    in_force
        .overruled()
        .iter()
        .map(|said| said.place.describe_saying(&describe(&said.value)))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn describe_imports(imports: &ImportSettings) -> String {
    match (imports.style, &imports.macro_name) {
        (ImportStyle::Cte, _) => "a CTE per input".to_string(),
        (ImportStyle::Macro, Some(name)) => format!("the macro `{}`", plain_line(name)),
        (ImportStyle::Macro, None) => "a macro, which none names".to_string(),
    }
}

fn describe_texts<'a>(texts: impl Iterator<Item = &'a str>) -> String {
    let quoted: Vec<String> = texts
        .map(|text| format!("`{}`", plain_line(text)))
        .collect();
    match quoted.is_empty() {
        true => "none".to_string(),
        false => quoted.join(", "),
    }
}

fn pad(text: &str, width: usize) -> String {
    let spaces = width.saturating_sub(text.chars().count()).max(2);
    format!("{text}{}", " ".repeat(spaces))
}

/// A `|` would end the cell of a Markdown table.
fn escape_cell(text: &str) -> String {
    text.replace('|', "\\|")
}

/// A name in a heading: each character Markdown reads as markup is escaped, unless the
/// name is letters, digits and `_` (an `_` inside a word is no markup).
fn escape_markdown(text: &str) -> String {
    let plain = plain_line(text);
    if crate::names::is_plain_name(&plain) {
        return plain;
    }
    let mut escaped = String::with_capacity(plain.len());
    for character in plain.chars() {
        if "\\`*_{}[]()<>#+-.!|~".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}
