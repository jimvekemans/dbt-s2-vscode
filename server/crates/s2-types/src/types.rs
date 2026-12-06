//! SQL types as SingleStore spells them, read from `information_schema` text and from the
//! result metadata a client receives.

use std::fmt;

/// Only the kinds of type the engine was probed with; anything else is `Other`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SqlType {
    Decimal {
        precision: u32,
        scale: u32,
    },
    Integer {
        size: IntegerSize,
        sign: Sign,
    },
    Float,
    Double,
    Date,
    Time(Fraction),
    DateTime(Fraction),
    Timestamp(Fraction),
    Year,
    Char(u32),
    VarChar(u32),
    Text,
    LongText,
    Binary(u32),
    VarBinary(u32),
    Blob,
    Json,
    Bit(u32),
    /// Kept as written.
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntegerSize {
    Tiny,
    Small,
    Int,
    Big,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sign {
    Signed,
    Unsigned,
}

/// Fractions of a second: SingleStore stores none or six digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fraction {
    Seconds,
    Microseconds,
}

const MAX_DECIMAL_PRECISION: u32 = 65;
const MAX_DECIMAL_SCALE: u32 = 30;

impl SqlType {
    pub const BIGINT: SqlType = SqlType::Integer {
        size: IntegerSize::Big,
        sign: Sign::Signed,
    };

    /// `None` past SingleStore's limits of 65 digits, 30 after the point.
    pub fn decimal(precision: u32, scale: u32) -> Option<SqlType> {
        let fits = (1..=MAX_DECIMAL_PRECISION).contains(&precision)
            && scale <= MAX_DECIMAL_SCALE
            && scale <= precision;
        fits.then_some(SqlType::Decimal { precision, scale })
    }
}

impl fmt::Display for SqlType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SqlType::Decimal { precision, scale } => {
                write!(f, "decimal({precision},{scale})")
            }
            SqlType::Integer { size, sign } => {
                let name = match size {
                    IntegerSize::Tiny => "tinyint",
                    IntegerSize::Small => "smallint",
                    IntegerSize::Int => "int",
                    IntegerSize::Big => "bigint",
                };
                match sign {
                    Sign::Signed => write!(f, "{name}"),
                    Sign::Unsigned => write!(f, "{name} unsigned"),
                }
            }
            SqlType::Float => write!(f, "float"),
            SqlType::Double => write!(f, "double"),
            SqlType::Date => write!(f, "date"),
            SqlType::Time(Fraction::Seconds) => write!(f, "time"),
            SqlType::Time(Fraction::Microseconds) => write!(f, "time(6)"),
            SqlType::DateTime(Fraction::Seconds) => write!(f, "datetime"),
            SqlType::DateTime(Fraction::Microseconds) => write!(f, "datetime(6)"),
            SqlType::Timestamp(Fraction::Seconds) => write!(f, "timestamp"),
            SqlType::Timestamp(Fraction::Microseconds) => write!(f, "timestamp(6)"),
            SqlType::Year => write!(f, "year"),
            SqlType::Char(length) => write!(f, "char({length})"),
            SqlType::VarChar(length) => write!(f, "varchar({length})"),
            SqlType::Text => write!(f, "text"),
            SqlType::LongText => write!(f, "longtext"),
            SqlType::Binary(length) => write!(f, "binary({length})"),
            SqlType::VarBinary(length) => write!(f, "varbinary({length})"),
            SqlType::Blob => write!(f, "blob"),
            SqlType::Json => write!(f, "json"),
            SqlType::Bit(width) => write!(f, "bit({width})"),
            SqlType::Other(text) => write!(f, "{text}"),
        }
    }
}

/// What `information_schema.columns.column_type` holds, or a type written in a cast:
/// `decimal(18,2)`, `bigint(20) unsigned`, `datetime(6)`. Any letter case.
pub fn read_column_type(text: &str) -> SqlType {
    read_known_type(text).unwrap_or_else(|| SqlType::Other(text.to_string()))
}

fn read_known_type(text: &str) -> Option<SqlType> {
    let lower = text.trim().to_lowercase();
    let (lower, sign) = match lower.strip_suffix(" unsigned") {
        Some(rest) => (rest.trim_end().to_string(), Sign::Unsigned),
        None => (lower, Sign::Signed),
    };
    let (name, arguments) = match lower.split_once('(') {
        Some((name, rest)) => (name.trim(), Some(rest.strip_suffix(')')?)),
        None => (lower.as_str(), None),
    };
    let numbers: Option<Vec<u32>> = match arguments {
        Some(arguments) => Some(
            arguments
                .split(',')
                .map(|number| number.trim().parse().ok())
                .collect::<Option<Vec<u32>>>()?,
        ),
        None => None,
    };
    let integer = |size| Some(SqlType::Integer { size, sign });
    match (name, numbers.as_deref()) {
        // A display width, as in `int(11)`, changes nothing.
        ("tinyint", None | Some([_])) => integer(IntegerSize::Tiny),
        ("smallint", None | Some([_])) => integer(IntegerSize::Small),
        ("int", None | Some([_])) => integer(IntegerSize::Int),
        ("bigint", None | Some([_])) => integer(IntegerSize::Big),
        _ if sign == Sign::Unsigned => None,
        ("bool", None) => integer(IntegerSize::Tiny),
        ("decimal", Some([precision, scale])) => SqlType::decimal(*precision, *scale),
        ("float", None) => Some(SqlType::Float),
        ("double", None) => Some(SqlType::Double),
        ("date", None) => Some(SqlType::Date),
        ("time", None) => Some(SqlType::Time(Fraction::Seconds)),
        ("time", Some([6])) => Some(SqlType::Time(Fraction::Microseconds)),
        ("datetime", None) => Some(SqlType::DateTime(Fraction::Seconds)),
        ("datetime", Some([6])) => Some(SqlType::DateTime(Fraction::Microseconds)),
        ("timestamp", None) => Some(SqlType::Timestamp(Fraction::Seconds)),
        ("timestamp", Some([6])) => Some(SqlType::Timestamp(Fraction::Microseconds)),
        ("year", None) => Some(SqlType::Year),
        ("char", Some([length])) => Some(SqlType::Char(*length)),
        ("varchar", Some([length])) => Some(SqlType::VarChar(*length)),
        ("text", None) => Some(SqlType::Text),
        ("longtext", None) => Some(SqlType::LongText),
        ("binary", Some([length])) => Some(SqlType::Binary(*length)),
        ("varbinary", Some([length])) => Some(SqlType::VarBinary(*length)),
        ("blob", None) => Some(SqlType::Blob),
        ("json", None) => Some(SqlType::Json),
        ("bit", Some([width])) if (1..=64).contains(width) => {
            Some(SqlType::Bit(*width))
        }
        _ => None,
    }
}

/// Text in utf8mb4: the wire length counts four bytes per character.
const BYTES_PER_CHARACTER: u64 = 4;
const LONGEST: u64 = 4_294_967_295;
const BLOB_LENGTH: u64 = 65_535;

/// A result column's type as a client receives it: the wire name (`NEWDECIMAL`,
/// `VAR_STRING`), its length, decimals and flags, and whether its collation is a text
/// collation rather than `binary`.
pub fn read_wire_type(
    name: &str,
    length: u64,
    decimals: u32,
    flags: &str,
    text_collation: bool,
) -> SqlType {
    let sign = match flags.split_whitespace().any(|flag| flag == "UNSIGNED") {
        true => Sign::Unsigned,
        false => Sign::Signed,
    };
    let integer = |size| Some(SqlType::Integer { size, sign });
    let fraction = match decimals {
        0 => Some(Fraction::Seconds),
        6 => Some(Fraction::Microseconds),
        _ => None,
    };
    let characters = length
        .is_multiple_of(BYTES_PER_CHARACTER)
        .then(|| u32::try_from(length / BYTES_PER_CHARACTER).ok())
        .flatten();
    let bytes = u32::try_from(length).ok();
    let read_type = match (name, text_collation) {
        ("TINY", _) => integer(IntegerSize::Tiny),
        ("SHORT", _) => integer(IntegerSize::Small),
        ("LONG", _) => integer(IntegerSize::Int),
        ("LONGLONG", _) => integer(IntegerSize::Big),
        // The length counts a sign and, when there are decimals, a point.
        ("NEWDECIMAL", _) if sign == Sign::Signed => {
            let point = u64::from(decimals > 0);
            length
                .checked_sub(1 + point)
                .and_then(|precision| u32::try_from(precision).ok())
                .and_then(|precision| SqlType::decimal(precision, decimals))
        }
        ("FLOAT", _) => Some(SqlType::Float),
        ("DOUBLE", _) => Some(SqlType::Double),
        ("DATE", _) => Some(SqlType::Date),
        ("TIME", _) => fraction.map(SqlType::Time),
        ("DATETIME", _) => fraction.map(SqlType::DateTime),
        ("TIMESTAMP", _) => fraction.map(SqlType::Timestamp),
        ("YEAR", _) => Some(SqlType::Year),
        ("VAR_STRING", true) if length == LONGEST => Some(SqlType::LongText),
        ("VAR_STRING", true) => characters.map(SqlType::VarChar),
        ("VAR_STRING", false) if length < LONGEST => bytes.map(SqlType::VarBinary),
        ("STRING", true) => characters.map(SqlType::Char),
        ("STRING", false) => bytes.map(SqlType::Binary),
        ("BLOB", true) if length == BLOB_LENGTH => Some(SqlType::Text),
        ("BLOB", false) if length == BLOB_LENGTH => Some(SqlType::Blob),
        ("LONG_BLOB", true) if length == LONGEST => Some(SqlType::LongText),
        ("JSON", _) => Some(SqlType::Json),
        ("BIT", _) if (1..=64).contains(&length) => bytes.map(SqlType::Bit),
        _ => None,
    };
    read_type.unwrap_or_else(|| {
        SqlType::Other(format!("{name} length {length} decimals {decimals}"))
    })
}
