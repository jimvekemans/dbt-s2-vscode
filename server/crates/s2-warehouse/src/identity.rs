//! What a new session reports about itself.

use arrow::array::{Array, AsArray};
use arrow::compute::cast;
use arrow::datatypes::DataType;
use s2_catalog::ConversionLevel;

use crate::{QueryResult, WarehouseError};

/// The answer to [`crate::identify_statement`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarehouseIdentity {
    /// As the server sees it, e.g. `dbt_s2_ro@%`.
    pub current_user: String,
    pub version: String,
    pub sql_mode: String,
    /// `None` when the server's answer is no level.
    pub conversion_level: Option<ConversionLevel>,
}

/// The answer to [`crate::session_details_statement`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDetails {
    pub connection_id: String,
    pub aggregator_id: String,
    pub time_zone: String,
}

impl WarehouseIdentity {
    pub fn read(result: &QueryResult) -> Result<WarehouseIdentity, WarehouseError> {
        let [current_user, version, sql_mode] = read_first_row(result, "identify")?;
        let conversion_level = read_first_row::<4>(result, "identify")
            .ok()
            .and_then(|[.., level]| ConversionLevel::read(&level));
        Ok(WarehouseIdentity {
            current_user,
            version,
            sql_mode,
            conversion_level,
        })
    }
}

impl SessionDetails {
    pub fn read(result: &QueryResult) -> Result<SessionDetails, WarehouseError> {
        let [connection_id, aggregator_id, time_zone] =
            read_first_row(result, "session details")?;
        Ok(SessionDetails {
            connection_id,
            aggregator_id,
            time_zone,
        })
    }
}

/// Under these modes the server ends string literals where the guard's parser does
/// not, so a literal could hide a second clause. `ANSI` implies `ANSI_QUOTES`.
pub fn check_string_rules(identity: &WarehouseIdentity) -> Result<(), WarehouseError> {
    let modes: Vec<String> = identity
        .sql_mode
        .split(',')
        .map(str::trim)
        .filter(|mode| {
            mode.eq_ignore_ascii_case("ANSI")
                || mode.eq_ignore_ascii_case("ANSI_QUOTES")
                || mode.eq_ignore_ascii_case("NO_BACKSLASH_ESCAPES")
        })
        .map(str::to_uppercase)
        .collect();
    match modes.is_empty() {
        true => Ok(()),
        false => Err(WarehouseError::StringRules {
            mode: modes.join(" and "),
        }),
    }
}

/// Column names and values the reading check must return.
const READING_ANSWER: [(&str, &str); 7] = [
    ("dash_comment", "5"),
    ("tab_comment", "5"),
    ("hash_comment", "5"),
    ("block_comment", "5"),
    ("single_quotes", "a'b'c"),
    ("double_quotes", "a\"b\"c"),
    ("a`b\\", "1"),
];

/// The answer to [`crate::reading_check_statement`]: anything but the expected row
/// refuses live mode, naming the first difference.
pub fn check_reading_answer(
    result: &QueryResult,
    address: &str,
) -> Result<(), WarehouseError> {
    let refuse = |difference: String| WarehouseError::ReadingRules {
        address: address.to_string(),
        difference,
    };
    if result.rows != 1 {
        return Err(refuse(format!("{} rows, expected 1", result.rows)));
    }
    let fields = result.schema.fields();
    if fields.len() != READING_ANSWER.len() {
        return Err(refuse(format!(
            "{} columns, expected {}",
            fields.len(),
            READING_ANSWER.len()
        )));
    }
    let values: [String; 7] = read_first_row(result, "the reading check")
        .map_err(|error| refuse(error.to_string()))?;
    for (index, (name, value)) in READING_ANSWER.iter().enumerate() {
        let found_name = fields[index].name();
        if found_name != name {
            return Err(refuse(format!(
                "column {} is named {found_name}, expected {name}",
                index + 1
            )));
        }
        if values[index] != *value {
            return Err(refuse(format!(
                "{name} is {}, expected {value}",
                values[index]
            )));
        }
    }
    Ok(())
}

fn read_first_row<const N: usize>(
    result: &QueryResult,
    what: &str,
) -> Result<[String; N], WarehouseError> {
    let unexpected = |problem: &str| WarehouseError::Rejected {
        code: 0,
        sqlstate: String::new(),
        message: format!("unexpected answer to {what}: {problem}"),
    };
    let batch = result
        .batches
        .iter()
        .find(|batch| batch.num_rows() > 0)
        .ok_or_else(|| unexpected("no row"))?;
    if batch.num_columns() < N {
        return Err(unexpected("too few columns"));
    }
    let mut values: [String; N] = std::array::from_fn(|_| String::new());
    for (index, value) in values.iter_mut().enumerate() {
        let column = cast(batch.column(index), &DataType::Utf8)
            .map_err(|error| unexpected(&error.to_string()))?;
        if !column.is_null(0) {
            *value = column.as_string::<i32>().value(0).to_string();
        }
    }
    Ok(values)
}
