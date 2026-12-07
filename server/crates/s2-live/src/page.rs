//! Result pages: every cell as exact text, never through a float.

use arrow::array::{
    Array, ArrayRef, AsArray, BinaryArray, BinaryViewArray, FixedSizeBinaryArray,
    LargeBinaryArray,
};
use arrow::datatypes::{
    DataType, Date32Type, Date64Type, Field, Float32Type, Float64Type, Int8Type,
    Int16Type, Int32Type, Int64Type, Time32MillisecondType, Time32SecondType,
    Time64MicrosecondType, Time64NanosecondType, TimeUnit, UInt8Type, UInt16Type,
    UInt32Type, UInt64Type,
};
use arrow::util::display::{ArrayFormatter, FormatOptions};
use s2_warehouse::QueryResult;
use serde::{Deserialize, Serialize};

/// Characters of a cell a page holds; the rest is fetched by `read_cell_text`.
pub const CELL_TEXT_LIMIT: usize = 2_000;

/// The shape of `fixtures/live/goldens/result_page_type_probe.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultPage {
    pub columns: Vec<ResultColumn>,
    pub rows: Vec<Vec<ResultCell>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultColumn {
    pub name: String,
    /// SingleStore's name of the type.
    #[serde(rename = "type")]
    pub type_name: String,
    pub kind: CellKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CellKind {
    Number,
    Text,
    Time,
    Json,
    Binary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ResultCell {
    Null,
    Text(String),
    /// The first 2,000 characters, and the whole length in characters.
    Long {
        text: String,
        length: u32,
    },
}

/// At most `max_rows` rows of the result.
pub fn shape_result_page(result: &QueryResult, max_rows: usize) -> ResultPage {
    let columns = result
        .schema
        .fields()
        .iter()
        .map(|field| describe_column(field))
        .collect();
    let mut rows = Vec::new();
    'batches: for batch in &result.batches {
        for row in 0..batch.num_rows() {
            if rows.len() >= max_rows {
                break 'batches;
            }
            let cells = batch
                .columns()
                .iter()
                .map(|column| shorten_cell(format_cell(column, row)))
                .collect();
            rows.push(cells);
        }
    }
    ResultPage { columns, rows }
}

/// The whole text of one cell; `None` outside the result, `Some(None)` for null.
pub fn read_cell_text(
    result: &QueryResult,
    row: usize,
    column: usize,
) -> Option<Option<String>> {
    let mut skipped = 0;
    for batch in &result.batches {
        if row < skipped + batch.num_rows() {
            let array = batch.columns().get(column)?;
            return Some(format_cell(array, row - skipped));
        }
        skipped += batch.num_rows();
    }
    None
}

/// Pretty JSON with one space per level, as the golden file is written.
pub fn render_page_json<T: Serialize>(page: &T) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    let _ = page.serialize(&mut serializer);
    let mut text = String::from_utf8(out).unwrap_or_default();
    text.push('\n');
    text
}

fn describe_column(field: &Field) -> ResultColumn {
    ResultColumn {
        name: field.name().clone(),
        type_name: describe_type(field),
        kind: classify_kind(field),
    }
}

/// The driver's `sql.database_type_name`, lowercased, with precision and scale of a
/// decimal and the fractional seconds of a time type.
pub(crate) fn describe_type(field: &Field) -> String {
    let metadata = field.metadata();
    let Some(name) = metadata.get("sql.database_type_name") else {
        return field.data_type().to_string().to_lowercase();
    };
    let name = name.to_lowercase();
    let precision = metadata.get("sql.precision");
    let scale = metadata.get("sql.scale");
    let fraction = metadata
        .get("sql.fractional_seconds_precision")
        .filter(|digits| digits.as_str() != "0");
    match (precision, scale, fraction) {
        (Some(precision), Some(scale), _) => format!("{name}({precision},{scale})"),
        (_, _, Some(digits)) => format!("{name}({digits})"),
        _ => name,
    }
}

fn classify_kind(field: &Field) -> CellKind {
    let metadata = field.metadata();
    let is_json = metadata
        .get("ARROW:extension:name")
        .is_some_and(|name| name == "arrow.json")
        || metadata
            .get("sql.database_type_name")
            .is_some_and(|name| name.eq_ignore_ascii_case("json"));
    if is_json {
        return CellKind::Json;
    }
    match field.data_type() {
        data_type if data_type.is_numeric() => CellKind::Number,
        DataType::Date32
        | DataType::Date64
        | DataType::Time32(_)
        | DataType::Time64(_)
        | DataType::Timestamp(_, _) => CellKind::Time,
        DataType::Binary
        | DataType::LargeBinary
        | DataType::BinaryView
        | DataType::FixedSizeBinary(_) => CellKind::Binary,
        _ => CellKind::Text,
    }
}

fn shorten_cell(text: Option<String>) -> ResultCell {
    let Some(text) = text else {
        return ResultCell::Null;
    };
    let length = text.chars().count();
    if length <= CELL_TEXT_LIMIT {
        return ResultCell::Text(text);
    }
    ResultCell::Long {
        text: text.chars().take(CELL_TEXT_LIMIT).collect(),
        length: length as u32,
    }
}

/// `None` for null.
fn format_cell(array: &ArrayRef, row: usize) -> Option<String> {
    if array.is_null(row) {
        return None;
    }
    let text = match array.data_type() {
        DataType::Int8 => array.as_primitive::<Int8Type>().value(row).to_string(),
        DataType::Int16 => array.as_primitive::<Int16Type>().value(row).to_string(),
        DataType::Int32 => array.as_primitive::<Int32Type>().value(row).to_string(),
        DataType::Int64 => array.as_primitive::<Int64Type>().value(row).to_string(),
        DataType::UInt8 => array.as_primitive::<UInt8Type>().value(row).to_string(),
        DataType::UInt16 => array.as_primitive::<UInt16Type>().value(row).to_string(),
        DataType::UInt32 => array.as_primitive::<UInt32Type>().value(row).to_string(),
        DataType::UInt64 => array.as_primitive::<UInt64Type>().value(row).to_string(),
        DataType::Float32 => format_float(format!(
            "{:?}",
            array.as_primitive::<Float32Type>().value(row)
        )),
        DataType::Float64 => format_float(format!(
            "{:?}",
            array.as_primitive::<Float64Type>().value(row)
        )),
        DataType::Utf8 => array.as_string::<i32>().value(row).to_string(),
        DataType::LargeUtf8 => array.as_string::<i64>().value(row).to_string(),
        DataType::Utf8View => array.as_string_view().value(row).to_string(),
        DataType::Binary => format_bytes(array_as::<BinaryArray>(array)?.value(row)),
        DataType::LargeBinary => {
            format_bytes(array_as::<LargeBinaryArray>(array)?.value(row))
        }
        DataType::BinaryView => {
            format_bytes(array_as::<BinaryViewArray>(array)?.value(row))
        }
        DataType::FixedSizeBinary(_) => {
            format_bytes(array_as::<FixedSizeBinaryArray>(array)?.value(row))
        }
        DataType::Date32 => {
            format_date(i64::from(array.as_primitive::<Date32Type>().value(row)))
        }
        DataType::Date64 => format_date(
            array
                .as_primitive::<Date64Type>()
                .value(row)
                .div_euclid(86_400_000),
        ),
        DataType::Time32(TimeUnit::Second) => format_time(
            i64::from(array.as_primitive::<Time32SecondType>().value(row)),
            TimeUnit::Second,
        ),
        DataType::Time32(_) => format_time(
            i64::from(array.as_primitive::<Time32MillisecondType>().value(row)),
            TimeUnit::Millisecond,
        ),
        DataType::Time64(TimeUnit::Nanosecond) => format_time(
            array.as_primitive::<Time64NanosecondType>().value(row),
            TimeUnit::Nanosecond,
        ),
        DataType::Time64(_) => format_time(
            array.as_primitive::<Time64MicrosecondType>().value(row),
            TimeUnit::Microsecond,
        ),
        // The driver labels a TIMESTAMP as UTC, but SingleStore ignores the session
        // time zone the driver sets: the value is in the server's own zone.
        DataType::Timestamp(unit, _) => {
            format_timestamp(read_timestamp(array, row, *unit), *unit)
        }
        _ => format_any(array, row),
    };
    Some(text)
}

fn array_as<T: 'static>(array: &ArrayRef) -> Option<&T> {
    array.as_any().downcast_ref::<T>()
}

/// Rust's shortest round-trip form, exponent for very large or small values, and no
/// `.0` on whole numbers.
fn format_float(text: String) -> String {
    match text.strip_suffix(".0") {
        Some(whole) => whole.to_string(),
        None => text,
    }
}

fn format_bytes(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(2 + bytes.len() * 2);
    text.push_str("0x");
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// Decimals and anything without its own rule: Arrow's display, which keeps every
/// digit.
fn format_any(array: &ArrayRef, row: usize) -> String {
    let options = FormatOptions::default();
    match ArrayFormatter::try_new(array.as_ref(), &options) {
        Ok(formatter) => formatter.value(row).to_string(),
        Err(_) => String::new(),
    }
}

fn read_timestamp(array: &ArrayRef, row: usize, unit: TimeUnit) -> i64 {
    use arrow::datatypes::{
        TimestampMicrosecondType, TimestampMillisecondType, TimestampNanosecondType,
        TimestampSecondType,
    };
    match unit {
        TimeUnit::Second => array.as_primitive::<TimestampSecondType>().value(row),
        TimeUnit::Millisecond => {
            array.as_primitive::<TimestampMillisecondType>().value(row)
        }
        TimeUnit::Microsecond => {
            array.as_primitive::<TimestampMicrosecondType>().value(row)
        }
        TimeUnit::Nanosecond => {
            array.as_primitive::<TimestampNanosecondType>().value(row)
        }
    }
}

fn ticks_per_second(unit: TimeUnit) -> (i64, usize) {
    match unit {
        TimeUnit::Second => (1, 0),
        TimeUnit::Millisecond => (1_000, 3),
        TimeUnit::Microsecond => (1_000_000, 6),
        TimeUnit::Nanosecond => (1_000_000_000, 9),
    }
}

/// `2026-12-04 10:14:03.123456`, as many fraction digits as the unit has.
fn format_timestamp(ticks: i64, unit: TimeUnit) -> String {
    let (per_second, digits) = ticks_per_second(unit);
    let seconds = ticks.div_euclid(per_second);
    let fraction = ticks.rem_euclid(per_second);
    let date = format_date(seconds.div_euclid(86_400));
    let in_day = seconds.rem_euclid(86_400);
    let clock = format!(
        "{:02}:{:02}:{:02}",
        in_day / 3600,
        in_day % 3600 / 60,
        in_day % 60
    );
    match digits {
        0 => format!("{date} {clock}"),
        _ => format!("{date} {clock}.{fraction:0digits$}"),
    }
}

/// `23:59:58.123456`; a TIME can be negative or longer than a day.
fn format_time(ticks: i64, unit: TimeUnit) -> String {
    let (per_second, digits) = ticks_per_second(unit);
    let sign = if ticks < 0 { "-" } else { "" };
    let ticks = ticks.unsigned_abs();
    let per_second = per_second as u64;
    let seconds = ticks / per_second;
    let fraction = ticks % per_second;
    let clock = format!(
        "{sign}{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    );
    match digits {
        0 => clock,
        _ => format!("{clock}.{fraction:0digits$}"),
    }
}

/// Days since 1970-01-01 as `YYYY-MM-DD` (Howard Hinnant's algorithm).
fn format_date(days: i64) -> String {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}
