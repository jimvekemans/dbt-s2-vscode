//! Texts of YAML that read the environment: a card shows the text as written, never what
//! the environment gave.

use dbt_yaml::Value;
use s2_project::ProjectNode;

use crate::analysis::Analysis;
use crate::hover::table::{find_node_entry, read_description, read_yaml_of};

/// A text from YAML as a card prints it: as written when it reads the environment,
/// otherwise as the engine rendered it.
pub(crate) fn show_yaml_text(
    analysis: &Analysis,
    written: Option<String>,
    rendered: String,
) -> String {
    match written {
        Some(written) if analysis.reads_environment(&written) => written,
        _ => rendered,
    }
}

/// The description of a column as its YAML file writes it.
pub(crate) fn find_written_column_description(
    analysis: &Analysis,
    found: &ProjectNode,
    column: &str,
) -> Option<String> {
    let document = read_yaml_of(analysis, found)?;
    let entry = find_node_entry(&document, found)?;
    let columns = entry.get("columns")?.as_sequence()?;
    let declared = columns.iter().find(|declared| {
        declared
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name.eq_ignore_ascii_case(column))
    })?;
    read_description(declared)
}
