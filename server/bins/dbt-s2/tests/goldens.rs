//! Hand-traced one-hop lineage of a real project, checked against `lineage`.
//!
//! Opt-in: set `DBT_S2_GOLDENS` to a directory of golden JSON files and
//! `DBT_S2_GOLDEN_PROJECT` to the project they were traced on. Each file reads
//! `{"model": "m", "columns": {"c": {"feeds": [..], "steers": [..]}}}`, where an
//! input is `model.<name>.<column>` or `source.<source>.<table>.<column>`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

type Inputs = BTreeSet<String>;

#[derive(Debug, Default, PartialEq)]
struct OneHop {
    feeds: Inputs,
    steers: Inputs,
}

#[test]
fn hand_traced_goldens_match_the_lineage_export() {
    let Some(golden_directory) = std::env::var_os("DBT_S2_GOLDENS") else {
        eprintln!("DBT_S2_GOLDENS is not set; skipping the golden comparison");
        return;
    };
    let project = std::env::var_os("DBT_S2_GOLDEN_PROJECT")
        .expect("DBT_S2_GOLDENS needs DBT_S2_GOLDEN_PROJECT, the project traced");

    let traced = gather_one_hop_lineage(Path::new(&project));
    let goldens = gather_goldens(Path::new(&golden_directory));
    assert!(
        !goldens.is_empty(),
        "no golden files in {golden_directory:?}"
    );

    let mismatches: Vec<String> = goldens
        .iter()
        .filter(|(key, expected)| {
            traced.get(*key).unwrap_or(&OneHop::default()) != *expected
        })
        .map(|(key, expected)| describe_mismatch(key, expected, traced.get(key)))
        .collect();
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

fn gather_goldens(directory: &Path) -> BTreeMap<(String, String), OneHop> {
    let mut goldens = BTreeMap::new();
    for path in json_files_in(directory) {
        let golden: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let model = golden["model"].as_str().expect("golden needs \"model\"");
        for (column, expected) in golden["columns"].as_object().expect("\"columns\"") {
            let one_hop = OneHop {
                feeds: string_set(&expected["feeds"]),
                steers: string_set(&expected["steers"]),
            };
            goldens.insert((model.to_string(), column.to_lowercase()), one_hop);
        }
    }
    goldens
}

fn json_files_in(directory: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    files.sort();
    files
}

fn string_set(values: &Value) -> Inputs {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_lowercase)
        .collect()
}

/// Every edge of the export into a model column, keyed by (model, column).
fn gather_one_hop_lineage(project: &Path) -> BTreeMap<(String, String), OneHop> {
    let output = Command::new(env!("CARGO_BIN_EXE_dbt-s2"))
        .args(["lineage", "--format", "json", "--project"])
        .arg(project)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "lineage failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // A debug build of the engine prints `debug:warning=...` lines before the JSON.
    let json_start = output.stdout.iter().position(|byte| *byte == b'{').unwrap();
    let export: Value = serde_json::from_slice(&output.stdout[json_start..]).unwrap();

    let mut lineage: BTreeMap<(String, String), OneHop> = BTreeMap::new();
    for edge in export["column_edges"].as_array().unwrap() {
        let Some(model) = model_name(&edge["to"]["node"]) else {
            continue;
        };
        let column = edge["to"]["column"].as_str().unwrap().to_lowercase();
        let input = format!(
            "{}.{}",
            without_project(&edge["from"]["node"]),
            edge["from"]["column"].as_str().unwrap().to_lowercase()
        );
        let one_hop = lineage.entry((model, column)).or_default();
        match edge["role"].as_str() {
            Some("Value") => one_hop.feeds.insert(input),
            _ => one_hop.steers.insert(input),
        };
    }
    lineage
}

/// `model.<project>.<name>` to `<name>`; anything else is not a model.
fn model_name(node: &Value) -> Option<String> {
    let node = node.as_str()?;
    let mut parts = node.splitn(3, '.');
    (parts.next()? == "model").then_some(())?;
    Some(parts.nth(1)?.to_string())
}

/// `<kind>.<project>.<rest>` to `<kind>.<rest>`, the golden spelling.
fn without_project(node: &Value) -> String {
    let node = node.as_str().unwrap();
    match node.splitn(3, '.').collect::<Vec<_>>()[..] {
        [kind, _project, rest] if kind != "relation" => format!("{kind}.{rest}"),
        _ => node.to_string(),
    }
}

fn describe_mismatch(
    (model, column): &(String, String),
    expected: &OneHop,
    traced: Option<&OneHop>,
) -> String {
    let empty = OneHop::default();
    let traced = traced.unwrap_or(&empty);
    let differences = |label: &str, golden: &Inputs, tool: &Inputs| {
        let only_golden: Vec<_> = golden.difference(tool).collect();
        let only_tool: Vec<_> = tool.difference(golden).collect();
        format!("  {label}: golden only {only_golden:?}, tool only {only_tool:?}")
    };
    [
        format!("{model}.{column}"),
        differences("feeds", &expected.feeds, &traced.feeds),
        differences("steers", &expected.steers, &traced.steers),
    ]
    .join("\n")
}
