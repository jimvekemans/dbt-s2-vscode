//! The values of environment variables: a card never shows one. `env_var('NAME')` stands
//! where a value would be.

use std::collections::BTreeSet;

use s2_cards::{Card, HiddenValue, hide_values, render_card};

use crate::analysis::Analysis;

/// What dbt itself keeps out of its logs, whether or not the project writes the name.
const SECRET_PREFIX: &str = "DBT_ENV_SECRET";

/// The names written as `env_var('NAME'` or `env_var("NAME"` in a text.
pub(crate) fn find_env_var_names(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("env_var").filter_map(|(at, call)| {
        let rest = text[at + call.len()..].trim_start().strip_prefix('(')?;
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        let name = rest[1..].split(quote).next()?;
        (!name.is_empty() && !name.contains(char::is_whitespace)).then_some(name)
    })
}

/// The value of each variable the project or `text` reads with `env_var`, and each
/// secret one of dbt's.
fn gather_hidden_values(project: Option<&Analysis>, text: &str) -> Vec<HiddenValue> {
    let mut names: BTreeSet<String> =
        find_env_var_names(text).map(str::to_string).collect();
    if let Some(project) = project {
        names.extend(project.env_names().iter().cloned());
    }
    let environment: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        })
        .collect();
    pick_hidden_values(&names, &environment)
}

/// The values of `environment` that `names` read, and of the secret ones.
fn pick_hidden_values(
    names: &BTreeSet<String>,
    environment: &[(String, String)],
) -> Vec<HiddenValue> {
    environment
        .iter()
        .filter(|(name, _)| names.contains(name) || name.starts_with(SECRET_PREFIX))
        .map(|(name, value)| HiddenValue {
            value: value.clone(),
            shown_as: format!("env_var('{name}')"),
        })
        .collect()
}

/// The card as Markdown, with no value of the environment in it. `text` is the file
/// the card was asked in.
pub(crate) fn render_card_without_values(
    card: &Card,
    project: Option<&Analysis>,
    text: &str,
) -> String {
    hide_values(&render_card(card), &gather_hidden_values(project, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_an_env_var_call_reads_are_found() {
        let text = "{{ env_var('A_ONE') }} {{ env_var( \"B_TWO\", 'x') }} {{env_var ('C')}} \
                    {{ env_var(name) }} {{ env_var('') }} {{ env_var('d e') }} env_var";
        let found: Vec<&str> = find_env_var_names(text).collect();
        assert_eq!(found, ["A_ONE", "B_TWO", "C"]);
    }

    #[test]
    fn the_values_of_named_and_of_secret_variables_are_hidden() {
        let environment: Vec<(String, String)> = [
            ("DBT_ENV_SECRET_TOKEN", "tok-9f8e7d6c"),
            ("PLAIN_ONE", "plain-value-1"),
            ("PLAIN_TWO", "not named"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .to_vec();
        let names: BTreeSet<String> = ["PLAIN_ONE".to_string()].into();
        let hidden = pick_hidden_values(&names, &environment);
        let card = "```sql\nselect 'tok-9f8e7d6c' as a, 'plain-value-1' as b, 'not named' as c\n```\n";
        assert_eq!(
            hide_values(card, &hidden),
            "```sql\nselect 'env_var('DBT_ENV_SECRET_TOKEN')' as a, 'env_var('PLAIN_ONE')' as b, 'not named' as c\n```\n"
        );
    }
}
