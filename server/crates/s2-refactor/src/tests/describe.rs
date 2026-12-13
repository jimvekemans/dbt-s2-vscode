//! Descriptions: what a properties file says of them, and the edit that writes what a
//! person typed.

mod reading;
mod refusals;
mod writing;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::golden::{golden, golden_blocks};
use super::vault::{Screen, Vault, model_id};
use crate::{
    ChangeSet, ColumnText, DescribeRefusal, Descriptions, Edit, ModelDescriptions,
    ProjectFiles, Refusal, World, apply_edits, describe_refusal, plan_describe,
    plan_descriptions, read_descriptions,
};

const HUB: &str = "models/raw_vault/hub_customer.yml";
const BY_REF: &str = "select hub_customer_hkey as a, customer_bk as b, dv_load_ts as c from {{ ref('hub_customer') }}\n";

fn wanted(model: Option<&str>, columns: &[(&str, &str)]) -> Descriptions {
    Descriptions {
        model: model.map(str::to_string),
        columns: columns
            .iter()
            .map(|(name, description)| ColumnText {
                name: name.to_string(),
                description: description.to_string(),
            })
            .collect(),
    }
}

fn plan(
    vault: &Vault,
    model: &str,
    typed: &Descriptions,
) -> Result<ChangeSet, Refusal> {
    plan_describe(&vault.world(), &model_id(model), typed)
}

fn refusal_of(vault: &Vault, model: &str, typed: &Descriptions) -> String {
    match plan(vault, model, typed) {
        Ok(changes) => panic!("{model} was planned: {:?}", changes.edits),
        Err(refusal) => describe_refusal(&refusal),
    }
}

/// The text of `file` with the edits of the change applied.
fn after(vault: &Vault, changes: &ChangeSet, file: &str) -> String {
    let edits: Vec<Edit> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new(file))
        .cloned()
        .collect();
    apply_edits(vault.text(file), &edits)
}

/// The project's files, one of which reads as another text.
struct Edited<'v> {
    vault: &'v Vault,
    files: BTreeMap<PathBuf, String>,
}

impl ProjectFiles for Edited<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        match self.files.get(path) {
            Some(text) => Some(text.clone()),
            None => self.vault.read_file(path),
        }
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.vault.list_files()
    }
}

/// What the file says of the model once `file` has this text.
fn read_after(vault: &Vault, model: &str, file: &str, text: &str) -> ModelDescriptions {
    let edited = Edited {
        vault,
        files: BTreeMap::from([(PathBuf::from(file), text.to_string())]),
    };
    let world = World {
        files: &edited,
        ..vault.world()
    };
    read_descriptions(&world, &model_id(model)).unwrap()
}

fn read(vault: &Vault, model: &str) -> ModelDescriptions {
    read_descriptions(&vault.world(), &model_id(model)).unwrap()
}

/// What a YAML reader makes of the descriptions of one entry: the model's, then each
/// column's.
type ReadBack = (Option<String>, Vec<(String, Option<String>)>);

fn oracle_of(yaml: &str, model: &str) -> ReadBack {
    let document: dbt_yaml::Value = dbt_yaml::from_str(yaml)
        .unwrap_or_else(|error| panic!("{error}: not YAML:\n{yaml}"));
    let text = |value: &dbt_yaml::Value| match value {
        dbt_yaml::Value::String(text, ..) => Some(text.clone()),
        dbt_yaml::Value::Null(..) => None,
        other => panic!("a description that reads as {other:?} in\n{yaml}"),
    };
    let entry = document["models"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|entry| text(&entry["name"]).as_deref() == Some(model))
        .unwrap_or_else(|| panic!("no entry of {model} in\n{yaml}"));
    let columns = entry["columns"]
        .as_sequence()
        .map(|columns| {
            columns
                .iter()
                .map(|column| {
                    (text(&column["name"]).unwrap(), text(&column["description"]))
                })
                .collect()
        })
        .unwrap_or_default();
    (text(&entry["description"]), columns)
}

/// The document with every description of the model and its columns left out: what an edit
/// of descriptions must not change.
fn without_descriptions(yaml: &str) -> serde_json::Value {
    let document: dbt_yaml::Value = dbt_yaml::from_str(yaml).unwrap();
    let mut json = serde_json::to_value(&document).unwrap();
    for entry in json["models"].as_array_mut().unwrap() {
        entry.as_object_mut().unwrap().remove("description");
        for column in entry["columns"].as_array_mut().into_iter().flatten() {
            column.as_object_mut().unwrap().remove("description");
        }
    }
    json
}
/// An entry of `described` with these lines in place of its descriptions.
fn entry_with(model_lines: &str, a_lines: &str) -> String {
    format!(
        "version: 2\n\nmodels:\n  - name: described\n{model_lines}    config:\n      materialized: view\n    columns:\n      - name: a\n{a_lines}        data_type: int\n      - name: b\n      - name: c\n"
    )
}

fn described(yaml: &str) -> Vault {
    Vault::rename_vault().with_files(&[
        ("models/marts/described.sql", BY_REF),
        ("models/marts/described.yml", yaml),
    ])
}

const DESCRIBED: &str = "models/marts/described.yml";
