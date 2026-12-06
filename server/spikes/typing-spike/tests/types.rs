//! `typing-spike types` on `fixtures/lint_vault`, compiled by hand into a target
//! directory: the report counts, and names nothing of the project.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Map, Value, json};

fn lint_vault() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lint_vault")
}

fn gather_sql_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            gather_sql_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "sql") {
            found.push(path);
        }
    }
}

/// What the fixture compiles to outside a chunked rebuild: `ref` and `source` to
/// relation names, the chunk macros to nothing, `import_chunked` to its CTE, an
/// `is_incremental()` block left out. Returns the SQL and the parents.
fn render_model(template: &str) -> (String, Vec<String>) {
    let mut sql = String::new();
    let mut parents = Vec::new();
    let mut rest = template;
    let mut skipping = false;
    loop {
        let next = ["{{", "{%"]
            .into_iter()
            .filter_map(|open| Some((rest.find(open)?, open)))
            .min();
        let Some((at, open)) = next else {
            if !skipping {
                sql.push_str(rest);
            }
            break;
        };
        if !skipping {
            sql.push_str(&rest[..at]);
        }
        let close = match open {
            "{{" => "}}",
            _ => "%}",
        };
        let end = at + rest[at..].find(close).unwrap() + 2;
        let tag = rest[at + 2..end - 2].trim();
        rest = &rest[end..];
        if open == "{%" {
            skipping = tag.starts_with("if ");
            continue;
        }
        if skipping {
            continue;
        }
        let (name, arguments) = tag.split_once('(').unwrap_or((tag, ""));
        let arguments: Vec<&str> = arguments
            .trim_end_matches(')')
            .split(',')
            .map(|argument| argument.trim().trim_matches('\''))
            .collect();
        match name.trim() {
            "ref" | "import_chunked" => {
                let model = arguments[0];
                match name.trim() {
                    "ref" => sql.push_str(&format!("`analytics`.`{model}`")),
                    _ => sql.push_str(&format!(
                        "{model} as (\n    select * from `analytics`.`{model}`\n)"
                    )),
                }
                parents.push(format!("model.lint_vault.{model}"));
            }
            "source" => {
                sql.push_str(&format!("`raw_vault`.`{}`", arguments[1]));
                parents.push(format!(
                    "source.lint_vault.{}.{}",
                    arguments[0], arguments[1]
                ));
            }
            "chunk_where" | "chunk_and" => {}
            other => {
                panic!("the fixture calls `{other}`, which this test does not render")
            }
        }
    }
    (sql, parents)
}

/// A column's name and declared type.
type SourceColumn = (String, Option<String>);

/// The source tables of `models/sources.yml`, each with its columns.
fn read_sources() -> Vec<(String, Vec<SourceColumn>)> {
    let text =
        std::fs::read_to_string(lint_vault().join("models/sources.yml")).unwrap();
    let mut tables: Vec<(String, Vec<SourceColumn>)> = Vec::new();
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim_start();
        if let Some(name) = trimmed.strip_prefix("- name: ") {
            match indent {
                6 => tables.push((name.to_string(), Vec::new())),
                10 => tables.last_mut().unwrap().1.push((name.to_string(), None)),
                _ => {}
            }
        } else if let Some(data_type) = trimmed.strip_prefix("data_type: ") {
            tables.last_mut().unwrap().1.last_mut().unwrap().1 =
                Some(data_type.to_string());
        }
    }
    tables
}

/// Not in the fixture, whose columns all have a type: one column per kind of reason.
const PROBE_SQL: &str = "select reverse(customer_bk) as reversed_bk, \
     lint_udf(customer_bk) as udf_bk, customer_bk * 2 as doubled_bk \
     from `analytics`.`hub_customer`";
const PROBE_NAMES: &[&str] = &[
    "typing_probe",
    "reversed_bk",
    "udf_bk",
    "doubled_bk",
    "lint_udf",
];

/// `target/manifest.json` with every model's compiled SQL in it, and the probe's.
fn write_artifacts(target: &Path) {
    let mut nodes = Map::new();
    let mut files = Vec::new();
    gather_sql_files(&lint_vault().join("models"), &mut files);
    for path in files {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let (sql, parents) = render_model(&std::fs::read_to_string(&path).unwrap());
        let file = path.strip_prefix(lint_vault()).unwrap().to_string_lossy();
        let id = format!("model.lint_vault.{name}");
        nodes.insert(
            id.clone(),
            json!({
                "unique_id": id, "resource_type": "model", "name": name,
                "package_name": "lint_vault", "database": "analytics", "alias": name,
                "relation_name": format!("`analytics`.`{name}`"),
                "original_file_path": file,
                "compiled_code": sql,
                "depends_on": {"nodes": parents},
                "config": {"enabled": true, "materialized": "table"}
            }),
        );
    }
    let (id, name) = ("model.lint_vault.typing_probe", "typing_probe");
    nodes.insert(
        id.to_string(),
        json!({
            "unique_id": id, "resource_type": "model", "name": name,
            "package_name": "lint_vault", "database": "analytics", "alias": name,
            "relation_name": format!("`analytics`.`{name}`"),
            "original_file_path": "models/typing_probe.sql",
            "compiled_code": PROBE_SQL,
            "depends_on": {"nodes": ["model.lint_vault.hub_customer"]},
            "config": {"enabled": true, "materialized": "table"}
        }),
    );
    let mut sources = Map::new();
    for (table, columns) in read_sources() {
        let id = format!("source.lint_vault.raw.{table}");
        let columns: Map<String, Value> = columns
            .into_iter()
            .map(|(name, data_type)| {
                let column = json!({"name": name, "data_type": data_type});
                (name, column)
            })
            .collect();
        sources.insert(
            id.clone(),
            json!({
                "unique_id": id, "resource_type": "source", "name": table,
                "source_name": "raw", "database": "raw_vault", "identifier": table,
                "relation_name": format!("`raw_vault`.`{table}`"),
                "original_file_path": "models/sources.yml",
                "columns": columns, "config": {"enabled": true}
            }),
        );
    }
    let manifest = json!({
        "metadata": {"project_name": "lint_vault"},
        "nodes": nodes,
        "sources": sources,
    });
    std::fs::create_dir_all(target).unwrap();
    std::fs::write(target.join("manifest.json"), manifest.to_string()).unwrap();
}

/// Every name the project gives: models, sources, their columns, CTEs and column
/// aliases, macros, databases.
fn gather_project_names() -> Vec<String> {
    let mut names: Vec<String> = ["lint_vault", "analytics", "raw_vault", "raw"]
        .into_iter()
        .chain(["import_chunked", "chunk_where", "chunk_and"])
        .chain(PROBE_NAMES.iter().copied())
        .map(str::to_string)
        .collect();
    for (table, columns) in read_sources() {
        names.push(table);
        names.extend(columns.into_iter().map(|(name, _)| name));
    }
    let mut files = Vec::new();
    gather_sql_files(&lint_vault().join("models"), &mut files);
    for path in files {
        names.push(path.file_stem().unwrap().to_string_lossy().to_string());
        let text = std::fs::read_to_string(&path).unwrap();
        let words: Vec<&str> = text.split_whitespace().collect();
        for pair in words.windows(2) {
            if pair[0].eq_ignore_ascii_case("as") {
                let alias =
                    pair[1].trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
                if !alias.is_empty() {
                    names.push(alias.to_string());
                }
            }
        }
        for word in text.split(|c: char| !c.is_alphanumeric() && c != '_') {
            if word.contains("_hkey") || word.ends_with("_ts") || word.ends_with("_bk")
            {
                names.push(word.to_string());
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

fn contains_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|part| part.eq_ignore_ascii_case(word))
}

#[test]
fn the_types_report_prints_no_name_of_the_project() {
    let scratch =
        std::env::temp_dir().join(format!("typing-spike-types-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    write_artifacts(&scratch.join("target"));
    let details = scratch.join("details.tsv");
    let output = Command::new(env!("CARGO_BIN_EXE_typing-spike"))
        .arg("types")
        .arg("--artifacts")
        .arg(scratch.join("target"))
        .arg("--project")
        .arg(lint_vault())
        .arg("--details")
        .arg(&details)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    println!("{stdout}");

    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines[0].starts_with("columns of models"), "{stdout}");
    assert!(lines[1].starts_with("  with a type"), "{stdout}");
    assert!(lines.last().unwrap().starts_with("time"), "{stdout}");
    let names = gather_project_names();
    assert!(names.iter().any(|name| name == "order_rank"), "{names:?}");
    let printed: Vec<&String> = names
        .iter()
        .filter(|name| contains_word(&stdout, name))
        .collect();
    assert!(printed.is_empty(), "names on stdout: {printed:?}\n{stdout}");

    let expected = [
        "columns of models                       56",
        "  with a type                           53   (94%)",
        "  without, by reason",
        "    arguments not measured              1",
        "    no rule for the function            1",
        "    not a SingleStore function          1",
        "functions without a rule, by name",
        "    reverse                             1",
        "functions that are not SingleStore's    1",
    ];
    assert_eq!(lines[..lines.len() - 1], expected, "{stdout}");

    let details = std::fs::read_to_string(&details).unwrap();
    let details: Vec<&str> = details.lines().collect();
    assert_eq!(details.len(), 3, "{details:?}");
    assert!(
        details[0].starts_with("typing_probe\treversed_bk\tno rule for the function\t"),
        "{details:?}"
    );
    let _ = std::fs::remove_dir_all(&scratch);
}
