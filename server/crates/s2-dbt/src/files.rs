//! The parts of `run_results.json` and `manifest.json` that are read.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Deserializer};

pub const RESULTS_FILE: &str = "run_results.json";
pub const MANIFEST_FILE: &str = "manifest.json";

#[derive(Debug, Clone, Deserialize)]
pub struct ResultsFile {
    pub metadata: ResultsMetadata,
    #[serde(default)]
    pub results: Vec<NodeResult>,
    #[serde(default)]
    pub args: Option<ResultsArgs>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResultsMetadata {
    pub generated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResultsArgs {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub which: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NodeResult {
    pub status: String,
    pub unique_id: String,
    #[serde(default)]
    pub execution_time: Option<f64>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ManifestFile {
    #[serde(default)]
    pub nodes: BTreeMap<String, ManifestNode>,
    /// Beside `nodes`, not in it.
    #[serde(default, deserialize_with = "read_nodes_leniently")]
    pub unit_tests: BTreeMap<String, ManifestNode>,
}

/// An entry that is not what dbt writes is left out; the others are kept.
fn read_nodes_leniently<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, ManifestNode>, D::Error> {
    let found = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    Ok(found
        .into_iter()
        .filter_map(|(id, node)| Some((id, serde_json::from_value(node).ok()?)))
        .collect())
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestNode {
    pub name: String,
    #[serde(default)]
    pub original_file_path: Option<String>,
    #[serde(default)]
    pub attached_node: Option<String>,
    /// Of a unit test: the model it tests.
    #[serde(default)]
    pub tested_node_unique_id: Option<String>,
    #[serde(default)]
    pub column_name: Option<String>,
    #[serde(default)]
    pub depends_on: Option<DependsOn>,
    #[serde(default)]
    pub test_metadata: Option<TestMetadata>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DependsOn {
    #[serde(default)]
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TestMetadata {
    pub name: String,
    #[serde(default)]
    pub namespace: Option<String>,
}

impl ManifestNode {
    pub fn parents(&self) -> &[String] {
        self.depends_on
            .as_ref()
            .map(|depends| depends.nodes.as_slice())
            .unwrap_or_default()
    }
}

/// `None` when the file is missing or not what dbt writes.
pub fn read_results(target_dir: &Path) -> Option<ResultsFile> {
    let text = std::fs::read_to_string(target_dir.join(RESULTS_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Empty when the file is missing or not what dbt writes.
pub fn read_manifest(target_dir: &Path) -> ManifestFile {
    std::fs::read_to_string(target_dir.join(MANIFEST_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}
