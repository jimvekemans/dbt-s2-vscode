//! Explain and profile of a resolved statement: `EXPLAIN JSON`, or `PROFILE` with its
//! rows counted and dropped and then `SHOW PROFILE JSON` on the same session.

use std::time::Duration;

use arrow::array::{Array, AsArray};
use arrow::datatypes::DataType;
use s2_queryplan::{
    PlanTree, estimate_rows_read, group_thousands, read_explain_json, read_profile_json,
};
use s2_warehouse::{
    Channel, QueryLimits, QueryResult, ReadOnlySql, RowHandling, Warehouse,
    WarehouseError, explain_statement, profile_statement, show_profile_statement,
};

use crate::ResolvedStatement;

/// The engine's plan, as it gave it and as a tree.
#[derive(Debug, Clone)]
pub struct ReadPlan {
    pub json: String,
    pub tree: PlanTree,
    /// For a profile: the rows the statement returned, counted and dropped.
    pub rows: Option<usize>,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanFailure {
    #[error(transparent)]
    Warehouse(#[from] WarehouseError),
    #[error("SingleStore's plan could not be read: {0}")]
    Unreadable(String),
}

pub fn explain_resolved(
    warehouse: &dyn Warehouse,
    resolved: &ResolvedStatement,
    timeout: Duration,
) -> Result<ReadPlan, PlanFailure> {
    explain_select(warehouse, &resolved.statement, timeout)
}

/// Of any guarded SELECT, e.g. one of a scratch file.
pub fn explain_select(
    warehouse: &dyn Warehouse,
    select: &ReadOnlySql,
    timeout: Duration,
) -> Result<ReadPlan, PlanFailure> {
    let statement = explain_statement(select)
        .map_err(|refusal| PlanFailure::Unreadable(refusal.to_string()))?;
    let limits = QueryLimits::catalog().timeout(timeout);
    let result = warehouse.query(&statement, Channel::Interactive, &limits)?;
    let json = read_text_cell(&result)?;
    let tree = read_explain_json(&json)
        .map_err(|error| PlanFailure::Unreadable(error.to_string()))?;
    Ok(ReadPlan {
        json,
        tree,
        rows: None,
        elapsed: result.elapsed,
    })
}

/// Runs the whole statement, its rows counted and dropped; the time limit stops it on
/// the warehouse.
pub fn profile_resolved(
    warehouse: &dyn Warehouse,
    resolved: &ResolvedStatement,
    timeout: Duration,
) -> Result<ReadPlan, PlanFailure> {
    profile_select(warehouse, &resolved.statement, timeout)
}

pub fn profile_select(
    warehouse: &dyn Warehouse,
    select: &ReadOnlySql,
    timeout: Duration,
) -> Result<ReadPlan, PlanFailure> {
    let statement = profile_statement(select)
        .map_err(|refusal| PlanFailure::Unreadable(refusal.to_string()))?;
    let limits = QueryLimits::catalog()
        .max_bytes(usize::MAX)
        .timeout(timeout)
        .rows(RowHandling::CountAndDiscard);
    let ran = warehouse.query(&statement, Channel::Interactive, &limits)?;
    let profile = warehouse.query(
        &show_profile_statement(),
        Channel::Interactive,
        &QueryLimits::catalog(),
    )?;
    let json = read_text_cell(&profile)?;
    let tree = read_profile_json(&json)
        .map_err(|error| PlanFailure::Unreadable(error.to_string()))?;
    Ok(ReadPlan {
        json,
        tree,
        rows: Some(ran.rows),
        elapsed: ran.elapsed,
    })
}

/// The first column of the first row, as text.
fn read_text_cell(result: &QueryResult) -> Result<String, PlanFailure> {
    let missing = || PlanFailure::Unreadable("it came back empty".to_string());
    let batch = result
        .batches
        .iter()
        .find(|batch| batch.num_rows() > 0)
        .ok_or_else(missing)?;
    let column = batch.column(0);
    if column.is_null(0) {
        return Err(missing());
    }
    let text = match column.data_type() {
        DataType::Utf8 => column.as_string::<i32>().value(0).to_string(),
        DataType::LargeUtf8 => column.as_string::<i64>().value(0).to_string(),
        DataType::Utf8View => column.as_string_view().value(0).to_string(),
        DataType::Binary => {
            String::from_utf8_lossy(column.as_binary::<i32>().value(0)).into_owned()
        }
        DataType::LargeBinary => {
            String::from_utf8_lossy(column.as_binary::<i64>().value(0)).into_owned()
        }
        other => {
            return Err(PlanFailure::Unreadable(format!("it came back as {other}")));
        }
    };
    Ok(text)
}

/// Asked before a profile, with the plan's estimate of the rows read rounded to two
/// figures. The first line is the question.
pub fn render_profile_prompt(
    model: &str,
    tree: &PlanTree,
    timeout_seconds: u64,
) -> String {
    let rows = round_to_two_figures(estimate_rows_read(tree));
    let reads = match rows {
        0 => "This runs the whole query and discards its rows.".to_string(),
        1 => "This runs the whole query: about 1 row is read and then discarded."
            .to_string(),
        rows => format!(
            "This runs the whole query: about {} rows are read and then discarded.",
            group_thousands(rows)
        ),
    };
    format!("Profile {model}?\n\n{reads} It stops after {timeout_seconds} s.")
}

fn round_to_two_figures(number: u64) -> u64 {
    let mut unit = 1;
    while number / unit >= 100 {
        unit *= 10;
    }
    let rounded = number.saturating_add(unit / 2) / unit * unit;
    match rounded {
        0 if number > 0 => number,
        _ => rounded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use s2_queryplan::{PlanNode, ScannedTable};

    fn golden(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/live/goldens/messages.md");
        let text = std::fs::read_to_string(path).unwrap();
        let section = text.split(&format!("\n## {name}\n")).nth(1).unwrap();
        section
            .split("```\n")
            .nth(1)
            .unwrap()
            .trim_end()
            .to_string()
    }

    fn scanning(rows: u64) -> PlanTree {
        PlanTree {
            roots: vec![PlanNode {
                operator: "ColumnStoreScan".to_string(),
                detail: None,
                estimated_rows: None,
                actual_rows: None,
                actual_millis: None,
                scan: Some(ScannedTable {
                    database: Some("d".to_string()),
                    table: "orders".to_string(),
                    alias: None,
                    estimated_table_rows: Some(rows),
                }),
                flag: None,
                estimated_cost: None,
                network_bytes: None,
                fields: Vec::new(),
                children: Vec::new(),
            }],
        }
    }

    #[test]
    fn profile_asks_first_with_the_estimate() {
        assert_eq!(
            render_profile_prompt("customer_orders", &scanning(403_217), 120),
            golden("profile-prompt")
        );
        assert_eq!(
            render_profile_prompt("m", &scanning(0), 60),
            "Profile m?\n\nThis runs the whole query and discards its rows. It stops after 60 s."
        );
        assert_eq!(round_to_two_figures(12_345_678), 12_000_000);
        assert_eq!(round_to_two_figures(7), 7);
        assert_eq!(round_to_two_figures(450_000), 450_000);
    }

    #[test]
    fn the_estimate_is_rounded_without_overflow() {
        let prompt =
            render_profile_prompt("m", &scanning(18_400_000_000_000_000_000), 60);
        assert!(
            prompt.contains("about 18,000,000,000,000,000,000 rows"),
            "{prompt}"
        );
        assert_eq!(round_to_two_figures(u64::MAX), 18_000_000_000_000_000_000);
    }
}
