//! Reading column lists from `information_schema.columns`.

use std::collections::BTreeMap;
use std::time::SystemTime;

use arrow::array::{Array, AsArray};
use arrow::compute::cast;
use arrow::datatypes::DataType;
use arrow::record_batch::RecordBatch;
use s2_catalog::RelationKey;
use s2_warehouse::{
    Channel, QueryLimits, StoppedBy, Warehouse, WarehouseError, list_columns_statement,
};

use crate::{NotFoundReason, WarehouseColumn, WarehouseRelation, WarehouseSnapshot};

/// The columns the statement lists, in its select order.
const TABLE_SCHEMA: usize = 0;
const TABLE_NAME: usize = 1;
const COLUMN_NAME: usize = 2;
const ORDINAL_POSITION: usize = 3;
const COLUMN_TYPE: usize = 4;
const IS_NULLABLE: usize = 5;

/// Column lists of `relations`, on the metadata channel, in lists of 500 names per
/// database. A relation that returns no columns is not found; one whose name holds a
/// control character is not sent and also reported as not found.
pub fn sync_catalog(
    warehouse: &dyn Warehouse,
    relations: &[RelationKey],
) -> Result<WarehouseSnapshot, WarehouseError> {
    let read_at = SystemTime::now();
    let (sendable, unsendable): (Vec<RelationKey>, Vec<RelationKey>) =
        relations.iter().cloned().partition(is_sendable);
    let mut found: BTreeMap<RelationKey, Vec<(u64, WarehouseColumn)>> = BTreeMap::new();
    for statement in list_columns_statement(&sendable) {
        let result =
            warehouse.query(&statement, Channel::Metadata, &QueryLimits::catalog())?;
        if result.stopped_by != StoppedBy::EndOfResult {
            return Err(WarehouseError::Rejected {
                code: 0,
                sqlstate: String::new(),
                message: "the column list was larger than dbt S2 reads at once"
                    .to_string(),
            });
        }
        for batch in &result.batches {
            for (relation, ordinal, column) in read_column_rows(batch)? {
                found.entry(relation).or_default().push((ordinal, column));
            }
        }
    }
    let mut snapshot = WarehouseSnapshot {
        read_at,
        relations: BTreeMap::new(),
        conversion_level: warehouse.conversion_level(),
    };
    for relation in sendable {
        let columns = found.remove(&fold(&relation)).map(|mut columns| {
            columns.sort_by_key(|(ordinal, _)| *ordinal);
            columns.into_iter().map(|(_, column)| column).collect()
        });
        let state = match columns {
            Some(columns) => WarehouseRelation::Found(columns),
            None => WarehouseRelation::NotFound(NotFoundReason::NoColumns),
        };
        snapshot.relations.insert(relation, state);
    }
    for relation in unsendable {
        let state = WarehouseRelation::NotFound(NotFoundReason::NameNotSent);
        snapshot.relations.insert(relation, state);
    }
    Ok(snapshot)
}

fn is_sendable(relation: &RelationKey) -> bool {
    let clean = |name: &str| !name.chars().any(char::is_control);
    clean(&relation.database) && clean(&relation.table)
}

/// Answers come back in the server's spelling; matched without case to what was
/// asked, whose spelling is kept.
fn fold(relation: &RelationKey) -> RelationKey {
    RelationKey::new(
        &relation.database.to_lowercase(),
        &relation.table.to_lowercase(),
    )
}

fn read_column_rows(
    batch: &RecordBatch,
) -> Result<Vec<(RelationKey, u64, WarehouseColumn)>, WarehouseError> {
    let unexpected = |problem: String| WarehouseError::Rejected {
        code: 0,
        sqlstate: String::new(),
        message: format!("unexpected answer to the column list: {problem}"),
    };
    if batch.num_columns() <= IS_NULLABLE {
        return Err(unexpected("too few columns".to_string()));
    }
    let mut text_columns = Vec::with_capacity(IS_NULLABLE + 1);
    for index in 0..=IS_NULLABLE {
        let column = cast(batch.column(index), &DataType::Utf8)
            .map_err(|error| unexpected(error.to_string()))?;
        text_columns.push(column);
    }
    let text = |column: usize, row: usize| -> String {
        let array = text_columns[column].as_string::<i32>();
        match array.is_null(row) {
            true => String::new(),
            false => array.value(row).to_string(),
        }
    };
    let mut rows = Vec::with_capacity(batch.num_rows());
    for row in 0..batch.num_rows() {
        let relation = RelationKey::new(
            &text(TABLE_SCHEMA, row).to_lowercase(),
            &text(TABLE_NAME, row).to_lowercase(),
        );
        let ordinal = text(ORDINAL_POSITION, row).parse().unwrap_or(u64::MAX);
        let column = WarehouseColumn {
            name: text(COLUMN_NAME, row),
            column_type: text(COLUMN_TYPE, row),
            nullable: text(IS_NULLABLE, row).eq_ignore_ascii_case("YES"),
        };
        rows.push((relation, ordinal, column));
    }
    Ok(rows)
}

/// The `(table_schema, table_name)` rows of a table list, lowercased.
pub(crate) fn read_table_rows(
    batches: &[RecordBatch],
) -> Result<Vec<RelationKey>, WarehouseError> {
    let mut relations = Vec::new();
    for batch in batches {
        if batch.num_columns() <= TABLE_NAME {
            return Err(WarehouseError::Rejected {
                code: 0,
                sqlstate: String::new(),
                message: "unexpected answer to the table list: too few columns"
                    .to_string(),
            });
        }
        let schemas = text_column(batch, TABLE_SCHEMA)?;
        let names = text_column(batch, TABLE_NAME)?;
        for row in 0..batch.num_rows() {
            relations.push(RelationKey::new(
                &schemas.as_string::<i32>().value(row).to_lowercase(),
                &names.as_string::<i32>().value(row).to_lowercase(),
            ));
        }
    }
    Ok(relations)
}

fn text_column(
    batch: &RecordBatch,
    index: usize,
) -> Result<arrow::array::ArrayRef, WarehouseError> {
    cast(batch.column(index), &DataType::Utf8).map_err(|error| {
        WarehouseError::Rejected {
            code: 0,
            sqlstate: String::new(),
            message: format!("unexpected answer to the table list: {error}"),
        }
    })
}
