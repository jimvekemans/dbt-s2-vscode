//! Check: the engine's result shape for a resolved statement, without rows, compared
//! with lineage's own columns; and where in the statement a rejection points.

use s2_warehouse::{Channel, Warehouse, WarehouseError};

use crate::ResolvedStatement;
use crate::header::describe_rejection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineColumn {
    pub name: String,
    /// As the result grid names it: `decimal(18,2)`, `bigint unsigned`.
    pub engine_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    /// SingleStore accepts the statement; lineage agrees on names and order, or
    /// knows no columns to compare.
    Clean { columns: Vec<EngineColumn> },
    Differs {
        columns: Vec<EngineColumn>,
        difference: ColumnDifference,
    },
    Rejected {
        code: i32,
        /// SingleStore's own message.
        message: String,
    },
}

impl CheckOutcome {
    /// The diagnostic's text.
    pub fn describe(&self) -> Option<String> {
        match self {
            CheckOutcome::Clean { .. } => None,
            CheckOutcome::Differs { difference, .. } => Some(difference.describe()),
            CheckOutcome::Rejected { code, message } => {
                Some(describe_rejection(*code, message))
            }
        }
    }

    pub fn columns(&self) -> &[EngineColumn] {
        match self {
            CheckOutcome::Clean { columns } | CheckOutcome::Differs { columns, .. } => {
                columns
            }
            CheckOutcome::Rejected { .. } => &[],
        }
    }
}

/// Lineage's columns against the engine's, names compared without case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDifference {
    pub traced: usize,
    pub returned: usize,
    /// Returned by SingleStore, unknown to lineage, in the engine's order.
    pub not_traced: Vec<String>,
    /// Traced by lineage, not returned, in lineage's order.
    pub not_returned: Vec<String>,
}

impl ColumnDifference {
    pub fn describe(&self) -> String {
        let columns = |count: usize| match count {
            1 => "1 column".to_string(),
            count => format!("{count} columns"),
        };
        let mut text = match (self.not_traced.is_empty(), self.not_returned.is_empty())
        {
            (true, true) => format!(
                "Lineage differs from the warehouse: dbt S2 traced the same {} in \
                 another order.",
                columns(self.traced)
            ),
            _ => format!(
                "Lineage differs from the warehouse: dbt S2 traced {}, SingleStore \
                 returns {}.",
                columns(self.traced),
                self.returned
            ),
        };
        if !self.not_traced.is_empty() {
            text.push_str(&format!(" Not traced: {}.", self.not_traced.join(", ")));
        }
        if !self.not_returned.is_empty() {
            text.push_str(&format!(" Not returned: {}.", self.not_returned.join(", ")));
        }
        text
    }
}

/// Asks for the result shape on the interactive channel; a rejection is an outcome,
/// any other failure an error. `traced` empty: nothing to compare.
pub fn check_against_warehouse(
    warehouse: &dyn Warehouse,
    resolved: &ResolvedStatement,
    traced: &[String],
) -> Result<CheckOutcome, WarehouseError> {
    let shape = match warehouse.describe(&resolved.statement, Channel::Interactive) {
        Ok(shape) => shape,
        Err(WarehouseError::Rejected { code, message, .. }) => {
            return Ok(CheckOutcome::Rejected { code, message });
        }
        Err(error) => return Err(error),
    };
    let columns: Vec<EngineColumn> = shape
        .schema
        .fields()
        .iter()
        .map(|field| EngineColumn {
            name: field.name().clone(),
            engine_type: crate::page::describe_type(field),
        })
        .collect();
    Ok(match compare_engine_columns(traced, &columns) {
        Some(difference) => CheckOutcome::Differs {
            columns,
            difference,
        },
        None => CheckOutcome::Clean { columns },
    })
}

pub fn compare_engine_columns(
    traced: &[String],
    engine: &[EngineColumn],
) -> Option<ColumnDifference> {
    if traced.is_empty() {
        return None;
    }
    let same = traced.len() == engine.len()
        && traced
            .iter()
            .zip(engine)
            .all(|(traced, engine)| traced.eq_ignore_ascii_case(&engine.name));
    if same {
        return None;
    }
    let not_traced = engine
        .iter()
        .filter(|column| {
            !traced
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&column.name))
        })
        .map(|column| column.name.clone())
        .collect();
    let not_returned = traced
        .iter()
        .filter(|name| {
            !engine
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(name))
        })
        .cloned()
        .collect();
    Some(ColumnDifference {
        traced: traced.len(),
        returned: engine.len(),
        not_traced,
        not_returned,
    })
}

/// What in the statement a rejection names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorTarget {
    /// A column (1054), with the qualifier the engine names it by, or a table (1146),
    /// by its last name part.
    Name {
        qualifier: Option<String>,
        name: String,
    },
    /// A syntax error (1064): the text after `near`, and the line of the statement
    /// it starts on, 1-based.
    Near { text: String, line: Option<usize> },
    /// Nothing more precise than the model.
    Model,
}

pub fn locate_warehouse_error(code: i32, message: &str) -> ErrorTarget {
    let quoted_after = |prefix: &str| {
        let start = message.find(prefix)? + prefix.len();
        let end = start + message[start..].find('\'')?;
        Some(message[start..end].to_string())
    };
    let split = |name: String| match name.rsplit_once('.') {
        Some((before, last)) => {
            let qualifier = before.rsplit('.').next().unwrap_or(before);
            (Some(qualifier.to_string()), last.to_string())
        }
        None => (None, name),
    };
    let target = match code {
        1054 => quoted_after("Unknown column '")
            .map(split)
            .map(|(qualifier, name)| ErrorTarget::Name { qualifier, name }),
        1146 => quoted_after("Table '")
            .map(split)
            .map(|(_, name)| ErrorTarget::Name {
                qualifier: None,
                name,
            }),
        1064 => read_near(message),
        _ => None,
    };
    target.unwrap_or(ErrorTarget::Model)
}

fn read_near(message: &str) -> Option<ErrorTarget> {
    let start = message.find(" near '")? + " near '".len();
    let rest = &message[start..];
    let (text, line) = match rest.rfind("' at line ") {
        Some(end) => (
            &rest[..end],
            rest[end + "' at line ".len()..].trim().parse().ok(),
        ),
        None => (rest.trim_end_matches('\''), None),
    };
    let text = text
        .strip_suffix(crate::header::DRIVER_WRAPPER_END)
        .unwrap_or(text);
    Some(ErrorTarget::Near {
        text: text.to_string(),
        line,
    })
}

/// Where the near text starts in `sql`: of its occurrences, the one on the line the
/// engine names, counted from `statement_start`, else the first.
pub fn find_near_text(
    sql: &str,
    statement_start: usize,
    text: &str,
    line: Option<usize>,
) -> Option<std::ops::Range<usize>> {
    let wanted = match text.lines().next() {
        Some(first) if !sql.contains(text) => first.trim_end(),
        _ => text,
    };
    if wanted.trim().is_empty() {
        return None;
    }
    let starts: Vec<usize> = sql.match_indices(wanted).map(|(at, _)| at).collect();
    let line_of =
        |at: usize| sql[statement_start.min(at)..at].matches('\n').count() + 1;
    let chosen = match line {
        Some(line) => starts
            .iter()
            .copied()
            .min_by_key(|at| line_of(*at).abs_diff(line)),
        None => starts.first().copied(),
    }?;
    Some(chosen..chosen + wanted.len())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn column(name: &str) -> EngineColumn {
        EngineColumn {
            name: name.to_string(),
            engine_type: "text".to_string(),
        }
    }

    #[test]
    fn engine_columns_are_compared_with_inferred_columns() {
        let traced: Vec<String> =
            ["payment_id", "order_id", "paid_amount", "method", "paid_at"]
                .map(str::to_string)
                .into();
        let mut engine: Vec<EngineColumn> = traced
            .iter()
            .map(|name| column(&name.to_uppercase()))
            .collect();
        assert_eq!(
            compare_engine_columns(&traced, &engine),
            None,
            "case is ignored"
        );
        engine.push(column("note"));
        let difference = compare_engine_columns(&traced, &engine).unwrap();
        assert_eq!(difference.describe(), golden("diagnostic-lineage-differs"));
        engine.pop();
        engine.swap(0, 1);
        assert_eq!(
            compare_engine_columns(&traced, &engine).unwrap().describe(),
            "Lineage differs from the warehouse: dbt S2 traced the same 5 columns in \
             another order."
        );
        assert_eq!(compare_engine_columns(&[], &engine), None, "nothing traced");
    }

    #[test]
    fn rejections_read_like_the_diagnostic_goldens() {
        let cases = [
            (
                1054,
                "Unknown column 'o.statuss' in 'field list'",
                "diagnostic-unknown-column",
            ),
            (
                1146,
                "Table 'dbt_s2_fixture.raw_regions' doesn't exist",
                "diagnostic-missing-table",
            ),
            (
                1064,
                "You have an error in your SQL syntax; check the manual that corresponds to \
                 your MySQL server version for the right syntax to use near 'form \
                 stg_orders o' at line 3",
                "diagnostic-syntax",
            ),
        ];
        for (code, message, name) in cases {
            let outcome = CheckOutcome::Rejected {
                code,
                message: message.to_string(),
            };
            assert_eq!(outcome.describe().unwrap(), golden(name), "{name}");
        }
    }

    #[test]
    fn unknown_column_error_maps_to_its_reference() {
        assert_eq!(
            locate_warehouse_error(1054, "Unknown column 'o.statuss' in 'field list'"),
            ErrorTarget::Name {
                qualifier: Some("o".to_string()),
                name: "statuss".to_string()
            }
        );
    }

    #[test]
    fn missing_table_maps_to_the_ref_call() {
        assert_eq!(
            locate_warehouse_error(
                1146,
                "Table 'dbt_s2_fixture.raw_regions' doesn't exist"
            ),
            ErrorTarget::Name {
                qualifier: None,
                name: "raw_regions".to_string()
            }
        );
        assert_eq!(locate_warehouse_error(1045, "denied"), ErrorTarget::Model);
    }

    #[test]
    fn syntax_error_maps_through_near_text_and_line() {
        let message = "You have an error in your SQL syntax; check the manual that \
                       corresponds to your MySQL server version for the right syntax to \
                       use near 'form o' at line 2";
        assert_eq!(
            locate_warehouse_error(1064, message),
            ErrorTarget::Near {
                text: "form o".to_string(),
                line: Some(2),
            }
        );
    }

    #[test]
    fn the_drivers_wrapper_is_left_out_of_the_near_text() {
        let message = "You have an error in your SQL syntax; check the manual that \
                       corresponds to your MySQL server version for the right syntax to \
                       use near 'row_number() over (order by id) = 1) AS subquery LIMIT 0' \
                       at line 1";
        assert_eq!(
            locate_warehouse_error(1064, message),
            ErrorTarget::Near {
                text: "row_number() over (order by id) = 1".to_string(),
                line: Some(1),
            }
        );
        let outcome = CheckOutcome::Rejected {
            code: 1064,
            message: message.to_string(),
        };
        assert_eq!(
            outcome.describe().unwrap(),
            "Syntax error near 'row_number() over (order by id) = 1' (SingleStore 1064)"
        );
    }

    #[test]
    fn error_lines_ignore_the_lines_the_wrapper_adds() {
        let sql = "set @a = 1;\nselect 1\nform o\nunion all select 2\nform o";
        let statement_start = sql.find("select").unwrap();
        let found = find_near_text(sql, statement_start, "form o", Some(4)).unwrap();
        assert_eq!(
            found.start,
            sql.rfind("form o").unwrap(),
            "line 4 of the statement"
        );
        let found = find_near_text(sql, statement_start, "form o", Some(2)).unwrap();
        assert_eq!(found.start, sql.find("form o").unwrap());
        let found = find_near_text(sql, 0, "form o\nunion all select 9", None).unwrap();
        assert_eq!(
            found,
            sql.find("form o").unwrap()..sql.find("form o").unwrap() + 6
        );
        assert_eq!(find_near_text(sql, 0, "", Some(1)), None);
    }
}
