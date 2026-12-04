//! Inferred output columns against a dump of `information_schema.columns`.

use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;

use miette::{IntoDiagnostic, WrapErr, miette};
use serde_json::{Value, json};

use s2_catalog::{ColumnOrder, Completeness};
use s2_graph::{NodeLineage, NodeStatus, ProjectLineage};
use s2_project::{Materialization, NodeKind};

/// Column names per relation, in ordinal order; keys are lowercased.
#[derive(Debug, Default)]
pub struct ActualColumns {
    relations: HashMap<(String, String), Vec<(u64, String)>>,
}

impl ActualColumns {
    fn find(&self, database: &str, table: &str) -> Option<Vec<String>> {
        let key = (database.to_lowercase(), table.to_lowercase());
        let mut columns = self.relations.get(&key)?.clone();
        columns.sort_by_key(|(position, _)| *position);
        Some(columns.into_iter().map(|(_, name)| name).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Matches,
    /// The inferred schema is open: its known columns exist, in the same order.
    OpenButConsistent,
    Differs(Vec<String>),
    NotInDump,
    NotTraced(NodeStatus),
}

#[derive(Debug)]
pub struct ModelComparison {
    pub name: String,
    pub relation: String,
    /// Untrusted: dbt-s2 does not claim an order, so only the names were compared.
    pub order: ColumnOrder,
    pub inferred: Vec<String>,
    pub actual: Vec<String>,
    pub verdict: Verdict,
}

#[derive(Debug)]
pub struct ColumnComparison {
    pub models: Vec<ModelComparison>,
}

impl ColumnComparison {
    pub fn count(&self, wanted: fn(&Verdict) -> bool) -> usize {
        self.models
            .iter()
            .filter(|model| wanted(&model.verdict))
            .count()
    }

    pub fn differing(&self) -> usize {
        self.count(|verdict| matches!(verdict, Verdict::Differs(_)))
    }
}

pub fn read_actual_columns(path: &Path) -> miette::Result<ActualColumns> {
    let text = std::fs::read_to_string(path)
        .into_diagnostic()
        .wrap_err_with(|| format!("cannot read --actual-columns {}", path.display()))?;
    parse_actual_columns(&text)
        .map_err(|message| miette!("--actual-columns {}: {message}", path.display()))
}

/// Tab-separated with a header, as `singlestore --batch` (or `mysql -B`) prints it.
pub fn parse_actual_columns(text: &str) -> Result<ActualColumns, String> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header: Vec<String> = lines
        .next()
        .ok_or("the file is empty")?
        .split('\t')
        .map(|field| field.trim().to_lowercase())
        .collect();
    let position_of = |name: &str| header.iter().position(|field| field == name);
    let needed = ["table_schema", "table_name", "column_name"];
    let [schema_at, table_at, column_at] = needed.map(position_of);
    let (Some(schema_at), Some(table_at), Some(column_at)) =
        (schema_at, table_at, column_at)
    else {
        return Err(format!(
            "the header needs {} (tab-separated), got: {}",
            needed.join(", "),
            header.join(", ")
        ));
    };
    let ordinal_at = position_of("ordinal_position");
    let mut actual = ActualColumns::default();
    for (row, line) in lines.enumerate() {
        let fields: Vec<String> = line.split('\t').map(standardize_field).collect();
        let field = |at: usize| {
            fields
                .get(at)
                .cloned()
                .ok_or_else(|| format!("row {} has {} fields", row + 2, fields.len()))
        };
        let key = (
            field(schema_at)?.to_lowercase(),
            field(table_at)?.to_lowercase(),
        );
        let position = match ordinal_at {
            Some(at) => field(at)?.parse::<u64>().map_err(|_| {
                format!("row {}: ordinal_position is not a number", row + 2)
            })?,
            None => row as u64,
        };
        let columns = actual.relations.entry(key).or_default();
        columns.push((position, field(column_at)?));
    }
    Ok(actual)
}

/// Undoes the batch client's escapes: `\n`, `\t`, `\\` and `\0`.
fn standardize_field(field: &str) -> String {
    let mut text = String::with_capacity(field.len());
    let mut characters = field.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            text.push(character);
            continue;
        }
        match characters.next() {
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('0') => text.push('\0'),
            Some(other) => text.push(other),
            None => text.push('\\'),
        }
    }
    text
}

/// Models that create a relation, and seeds; sources and ephemeral models are skipped.
pub fn compare_columns(
    lineage: &ProjectLineage,
    actual: &ActualColumns,
) -> ColumnComparison {
    let models = lineage
        .nodes()
        .filter(|node| creates_relation(node))
        .map(|node| compare_node(node, actual))
        .collect();
    ColumnComparison { models }
}

fn creates_relation(node: &NodeLineage) -> bool {
    let summary = &node.summary;
    match summary.kind {
        NodeKind::Model => summary.materialization != Materialization::Ephemeral,
        NodeKind::Seed => true,
        NodeKind::Source | NodeKind::Snapshot => false,
    }
}

fn compare_node(node: &NodeLineage, actual: &ActualColumns) -> ModelComparison {
    let relation = &node.summary.relation;
    let inferred: Vec<String> = node
        .columns
        .iter()
        .map(|column| column.name.clone())
        .collect();
    let found = actual.find(&relation.database, &relation.table);
    let order = node
        .variants
        .first()
        .map_or(ColumnOrder::Trusted, |variant| variant.lineage.schema.order);
    let verdict = match (&found, node.status) {
        (
            _,
            status @ (NodeStatus::NotCompiled
            | NodeStatus::ParseFailed
            | NodeStatus::NoModelQuery
            | NodeStatus::TraceFailed),
        ) => Verdict::NotTraced(status),
        (None, _) => Verdict::NotInDump,
        (Some(actual_names), _) => {
            let open = node.completeness == Completeness::Open;
            judge_columns(&inferred, actual_names, order, open)
        }
    };
    ModelComparison {
        name: node.summary.name.clone(),
        relation: format!("{}.{}", relation.database, relation.table),
        order,
        inferred,
        actual: found.unwrap_or_default(),
        verdict,
    }
}

fn judge_columns(
    inferred: &[String],
    actual: &[String],
    order: ColumnOrder,
    open: bool,
) -> Verdict {
    if inferred == actual {
        return Verdict::Matches;
    }
    let differences = list_differences(inferred, actual, order, open);
    match (differences.is_empty(), open) {
        (true, true) => Verdict::OpenButConsistent,
        (true, false) => Verdict::Matches,
        (false, _) => Verdict::Differs(differences),
    }
}

fn list_differences(
    inferred: &[String],
    actual: &[String],
    order: ColumnOrder,
    open: bool,
) -> Vec<String> {
    let find_in = |names: &[String], name: &str| {
        names
            .iter()
            .find(|other| other.eq_ignore_ascii_case(name))
            .cloned()
    };
    let mut differences = Vec::new();
    for name in inferred {
        match find_in(actual, name) {
            None => differences.push(format!("not created: {name:?}")),
            Some(found) if &found != name => differences.push(format!(
                "case differs: inferred {name:?}, created {found:?}"
            )),
            Some(_) => {}
        }
    }
    if !open {
        for name in actual
            .iter()
            .filter(|name| find_in(inferred, name).is_none())
        {
            differences.push(format!("not inferred: {name:?}"));
        }
    }
    let common = |names: &[String], others: &[String]| -> Vec<String> {
        names
            .iter()
            .filter(|name| find_in(others, name).is_some())
            .map(|name| name.to_lowercase())
            .collect()
    };
    if order == ColumnOrder::Trusted
        && common(inferred, actual) != common(actual, inferred)
    {
        differences.push("order differs".to_string());
    }
    differences
}

pub fn render_comparison(comparison: &ColumnComparison, dump: &Path) -> String {
    let mut text = String::new();
    let compared_columns: usize = comparison
        .models
        .iter()
        .filter(|model| {
            !matches!(model.verdict, Verdict::NotInDump | Verdict::NotTraced(_))
        })
        .map(|model| model.actual.len())
        .sum();
    let _ = writeln!(
        text,
        "\nActual columns ({}): {} relations, {} columns compared; {} match, {} open \
         but consistent, {} differ, {} not in the dump, {} not traced",
        dump.display(),
        comparison.models.len(),
        compared_columns,
        comparison.count(|verdict| *verdict == Verdict::Matches),
        comparison.count(|verdict| *verdict == Verdict::OpenButConsistent),
        comparison.differing(),
        comparison.count(|verdict| *verdict == Verdict::NotInDump),
        comparison.count(|verdict| matches!(verdict, Verdict::NotTraced(_))),
    );
    let names_only: Vec<&str> = comparison
        .models
        .iter()
        .filter(|model| model.order == ColumnOrder::Untrusted)
        .map(|model| model.name.as_str())
        .collect();
    if !names_only.is_empty() {
        let _ = writeln!(
            text,
            "   order not claimed, names only: {}",
            names_only.join(", ")
        );
    }
    for model in &comparison.models {
        let headline = match &model.verdict {
            Verdict::Matches | Verdict::OpenButConsistent => continue,
            Verdict::Differs(_) => "differs",
            Verdict::NotInDump => "not in the dump",
            Verdict::NotTraced(_) => "not traced",
        };
        let _ = writeln!(text, "   {} ({}): {headline}", model.name, model.relation);
        if let Verdict::NotTraced(status) = &model.verdict {
            let _ = writeln!(text, "      status: {status:?}");
        }
        if let Verdict::Differs(differences) = &model.verdict {
            for difference in differences {
                let _ = writeln!(text, "      {difference}");
            }
            let _ = writeln!(text, "      inferred: {}", join_names(&model.inferred));
            let _ = writeln!(text, "      created:  {}", join_names(&model.actual));
        }
    }
    text
}

fn join_names(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("{name:?}")).collect();
    quoted.join(", ")
}

pub fn comparison_to_json(comparison: &ColumnComparison) -> Value {
    let models: Vec<Value> = comparison
        .models
        .iter()
        .map(|model| {
            let (verdict, differences) = match &model.verdict {
                Verdict::Matches => ("matches".to_string(), Vec::new()),
                Verdict::OpenButConsistent => {
                    ("open_but_consistent".to_string(), Vec::new())
                }
                Verdict::Differs(differences) => {
                    ("differs".to_string(), differences.clone())
                }
                Verdict::NotInDump => ("not_in_dump".to_string(), Vec::new()),
                Verdict::NotTraced(status) => {
                    (format!("not_traced: {status:?}"), Vec::new())
                }
            };
            json!({
                "model": model.name,
                "relation": model.relation,
                "verdict": verdict,
                "order_trusted": model.order == ColumnOrder::Trusted,
                "differences": differences,
                "inferred": model.inferred,
                "created": model.actual,
            })
        })
        .collect();
    json!({ "differing": comparison.differing(), "models": models })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "TABLE_SCHEMA\ttable_name\tcolumn_name\tordinal_position\n\
        dw\tOrders\tb\t2\n\
        dw\torders\ta\t1\n\
        dw\tnotes\tcase when x\\n  then 1 end\t1\n";

    #[test]
    fn a_batch_dump_reads_by_header_in_ordinal_order() {
        let actual = parse_actual_columns(DUMP).unwrap();
        assert_eq!(actual.find("DW", "orders").unwrap(), ["a", "b"]);
        assert_eq!(
            actual.find("dw", "notes").unwrap(),
            ["case when x\n  then 1 end"]
        );
        assert!(actual.find("dw", "missing").is_none());
    }

    #[test]
    fn a_header_without_the_needed_columns_is_named() {
        let error = parse_actual_columns("name\tposition\nx\t1\n").unwrap_err();
        assert!(
            error.contains("table_schema, table_name, column_name"),
            "{error}"
        );
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn differences_name_missing_unexpected_case_and_order() {
        let inferred = names(&["ID", "b", "a", "extra"]);
        let actual = names(&["id", "a", "b", "created"]);
        let differences =
            list_differences(&inferred, &actual, ColumnOrder::Trusted, false);
        assert_eq!(
            differences,
            [
                "case differs: inferred \"ID\", created \"id\"",
                "not created: \"extra\"",
                "not inferred: \"created\"",
                "order differs",
            ]
        );
    }

    #[test]
    fn an_open_schema_only_needs_its_known_columns_in_order() {
        let inferred = names(&["a", "c"]);
        let actual = names(&["a", "b", "c"]);
        assert!(
            list_differences(&inferred, &actual, ColumnOrder::Trusted, true).is_empty()
        );
        let reordered = names(&["c", "a"]);
        assert_eq!(
            list_differences(&reordered, &actual, ColumnOrder::Trusted, true),
            ["order differs"]
        );
    }
}
