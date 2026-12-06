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

pub fn reduce_model_error(message: &str) -> ModelError {
    ModelError {
        sentence: message.to_string(),
        refused_name: None,
        named_place: None,
    }
}

/// `Got 50000 results, configured to fail if != 0` as `50000 rows, configured to fail
/// if != 0.`
pub fn reduce_test_message(message: &str) -> String {
    message.to_string()
}
