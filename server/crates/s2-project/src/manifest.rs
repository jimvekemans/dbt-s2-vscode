//! The few `manifest.json` (schema v12) fields this tool reads; everything else is
//! skipped, and every field may be missing.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Manifest {
    pub metadata: Metadata,
    pub nodes: BTreeMap<String, ManifestNode>,
    pub sources: BTreeMap<String, ManifestNode>,
    pub disabled: BTreeMap<String, Vec<ManifestNode>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Metadata {
    pub project_name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ManifestNode {
    pub unique_id: String,
    pub resource_type: String,
    pub name: String,
    pub package_name: Option<String>,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub alias: Option<String>,
    pub identifier: Option<String>,
    pub relation_name: Option<String>,
    pub original_file_path: Option<String>,
    pub patch_path: Option<String>,
    pub compiled_code: Option<String>,
    #[serde(deserialize_with = "ordered_columns")]
    pub columns: Vec<ManifestColumn>,
    pub depends_on: DependsOn,
    pub config: ManifestConfig,
    pub meta: Value,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ManifestColumn {
    pub name: String,
    pub data_type: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct DependsOn {
    pub nodes: Vec<String>,
}

/// Values, not typed fields: projects write these keys in more than one shape.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ManifestConfig {
    pub enabled: Option<bool>,
    pub materialized: Option<String>,
    pub shard_key: Value,
    pub sort_key: Value,
    pub chunks: Value,
    pub full_refresh_strategy: Value,
    pub tags: Value,
    pub docs: Value,
    pub delimiter: Value,
    pub primary_key: Value,
    pub unique_table_key: Value,
    pub fulltext_key: Value,
    pub unique_key: Value,
    pub indexes: Value,
    pub reference: Value,
    pub storage_type: Value,
    pub incremental_strategy: Value,
    pub chunk_output_by: Value,
    pub contract: Value,
    pub meta: Value,
}

/// A string or a list of strings, as a list.
pub(crate) fn standardize_string_list(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn standardize_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// `true`, `false`, or the same as text.
pub(crate) fn standardize_flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) => text.trim().to_lowercase().parse().ok(),
        _ => None,
    }
}

pub(crate) fn standardize_integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// `columns` is a JSON object in YAML order; a map type would sort it.
fn ordered_columns<'de, D>(deserializer: D) -> Result<Vec<ManifestColumn>, D::Error>
where
    D: Deserializer<'de>,
{
    struct ColumnsVisitor;

    impl<'de> Visitor<'de> for ColumnsVisitor {
        type Value = Vec<ManifestColumn>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("an object of columns")
        }

        fn visit_map<A: MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut columns = Vec::new();
            while let Some((key, mut column)) =
                map.next_entry::<String, ManifestColumn>()?
            {
                if column.name.is_empty() {
                    column.name = key;
                }
                columns.push(column);
            }
            Ok(columns)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
    }

    deserializer.deserialize_any(ColumnsVisitor)
}
