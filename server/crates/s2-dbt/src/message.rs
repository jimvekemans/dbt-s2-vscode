//! dbt's messages, reduced to the sentence the user needs.

/// What an error message of a model says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelError {
    /// The engine's own sentence, ending in a full stop.
    pub sentence: String,
    /// A name the engine refused, to be found in the template.
    pub refused_name: Option<String>,
    /// The place dbt names: a project file, a line and a column, both from 1.
    pub named_place: Option<(String, u32, u32)>,
}

/// SingleStore errors whose first quoted text is the name refused.
const NAMING_ERRORS: [u32; 4] = [1054, 1146, 1109, 1051];

const RENDER_PREFIX: &str = "Failed to render SQL ";

pub fn reduce_model_error(message: &str) -> ModelError {
    let named_place = message.lines().find_map(read_named_place);
    let engine = message.lines().find_map(read_engine_error);
    let Some((code, text)) = engine else {
        let first = message.lines().next().unwrap_or_default().trim();
        let text = match first.strip_prefix(RENDER_PREFIX) {
            Some(rest) => rest.split_once(": ").map_or(rest, |(_, said)| said),
            None => first,
        };
        return ModelError {
            sentence: write_sentence(text),
            refused_name: None,
            named_place,
        };
    };
    let refused_name = NAMING_ERRORS
        .contains(&code)
        .then(|| read_first_quoted(text))
        .flatten()
        .map(|quoted| quoted.rsplit('.').next().unwrap_or(quoted).to_string());
    ModelError {
        sentence: format!("{text} (SingleStore error {code})."),
        refused_name,
        named_place,
    }
}

/// `… Error 1054 (42S22): Unknown column …` as the code and the engine's text.
fn read_engine_error(line: &str) -> Option<(u32, &str)> {
    let (_, after) = line.split_once("Error ")?;
    let (code, rest) = after.split_once(' ')?;
    let code: u32 = code.parse().ok()?;
    let rest = rest.strip_prefix('(')?;
    let (_, text) = rest.split_once("): ")?;
    Some((code, text.trim()))
}

/// `(in models/marts/jinja_broken.sql:1:8)`; a compiled file of the target folder has
/// no line and is not the template.
fn read_named_place(line: &str) -> Option<(String, u32, u32)> {
    let inside = line.trim().strip_prefix("(in ")?.strip_suffix(')')?;
    let mut parts = inside.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let file = parts.next()?;
    Some((file.to_string(), line, column))
}

fn read_first_quoted(text: &str) -> Option<&str> {
    let (_, after) = text.split_once('\'')?;
    let (quoted, _) = after.split_once('\'')?;
    (!quoted.is_empty()).then_some(quoted)
}

/// `Got 50000 results, configured to fail if != 0` as `50000 rows, configured to fail
/// if != 0.`
pub fn reduce_test_message(message: &str) -> String {
    let counted = message.strip_prefix("Got ").and_then(|rest| {
        let (count, rest) = rest.split_once(' ')?;
        let rest = rest
            .strip_prefix("results")
            .or_else(|| rest.strip_prefix("result"))?;
        let count: u64 = count.parse().ok()?;
        let rows = match count {
            1 => "1 row".to_string(),
            _ => format!("{count} rows"),
        };
        Some(format!("{rows}{rest}"))
    });
    write_sentence(counted.as_deref().unwrap_or(message.trim()))
}

/// Starts with a capital unless it starts with a name; ends in a full stop.
pub fn write_sentence(text: &str) -> String {
    let text = text.trim();
    let first_word = text.split_whitespace().next().unwrap_or_default();
    let mut sentence = match text.chars().next() {
        Some(first) if first.is_ascii_lowercase() && !first_word.contains('_') => {
            first.to_uppercase().chain(text.chars().skip(1)).collect()
        }
        _ => text.to_string(),
    };
    if !sentence.ends_with('.') {
        sentence.push('.');
    }
    sentence
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_keeps_a_leading_number_or_name() {
        assert_eq!(write_sentence("50000 rows"), "50000 rows.");
        assert_eq!(write_sentence("timeout reached"), "Timeout reached.");
        assert_eq!(
            write_sentence("no_such_macro is unknown"),
            "no_such_macro is unknown."
        );
        assert_eq!(reduce_test_message("Got 1 result, x"), "1 row, x.");
    }

    #[test]
    fn a_missing_table_names_the_table_without_its_database() {
        let error = reduce_model_error(
            "Database Error in model m\n  failed: Error 1146 (42S02): Table 'db.raw_x' doesn't exist",
        );
        assert_eq!(error.refused_name.as_deref(), Some("raw_x"));
        assert_eq!(
            error.sentence,
            "Table 'db.raw_x' doesn't exist (SingleStore error 1146)."
        );
    }
}
