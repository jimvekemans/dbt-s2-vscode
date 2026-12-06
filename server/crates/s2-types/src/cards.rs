//! The hover card of a type: what it is, and what it holds.

use crate::types::{Fraction, IntegerSize, Sign, SqlType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeCard {
    /// SingleStore's spelling: `decimal(18,2)`.
    pub name: String,
    /// At most four words: `exact number`. None for a type that could not be read.
    pub what: Option<&'static str>,
    /// One or two sentences; none where nothing is sure.
    pub detail: Option<String>,
}

impl TypeCard {
    /// As the hover shows it: `**decimal(18,2)** · exact number`, a blank line, the detail.
    pub fn to_markdown(&self) -> String {
        let headline = match self.what {
            Some(what) => format!("**{}** · {what}", self.name),
            None => format!("**{}**", self.name),
        };
        match &self.detail {
            Some(detail) => format!("{headline}\n\n{detail}"),
            None => headline,
        }
    }
}

pub fn describe_type(sql_type: &SqlType) -> TypeCard {
    let (what, detail) = match sql_type {
        SqlType::Decimal { precision, scale } => {
            let after_point = match scale {
                0 => "none of them after the point".to_string(),
                _ => format!("{scale} of them after the point"),
            };
            (
                Some("exact number"),
                Some(format!("{precision} digits in all, {after_point}.")),
            )
        }
        SqlType::Integer { size, sign } => (
            Some("whole number"),
            Some(format!("From {}.", describe_integer_range(*size, *sign))),
        ),
        SqlType::Float => (
            Some("approximate number"),
            Some(
                "Stored in 4 bytes and not exact: sums and comparisons can be off."
                    .into(),
            ),
        ),
        SqlType::Double => (
            Some("approximate number"),
            Some(
                "Stored in 8 bytes and not exact: sums and comparisons can be off."
                    .into(),
            ),
        ),
        SqlType::Date => (Some("date"), Some("A day, without a time of day.".into())),
        SqlType::Time(_) => (Some("hours, minutes and seconds"), None),
        SqlType::DateTime(fraction) => (
            Some("date and time"),
            Some(format!(
                "{} No time zone: the value is stored as written.",
                describe_fraction(*fraction)
            )),
        ),
        SqlType::Timestamp(fraction) => (
            Some("date and time"),
            Some(describe_fraction(*fraction).to_string()),
        ),
        SqlType::Year => (Some("year"), None),
        SqlType::Char(length) => (
            Some("text of a fixed length"),
            Some(format!(
                "Always {length} characters; shorter values are padded with spaces."
            )),
        ),
        SqlType::VarChar(length) => {
            (Some("text"), Some(format!("At most {length} characters.")))
        }
        SqlType::Text => (Some("text"), Some("At most 65,535 bytes.".into())),
        SqlType::LongText => (Some("long text"), None),
        SqlType::Binary(length) => (
            Some("bytes of a fixed length"),
            Some(format!("Always {length} bytes.")),
        ),
        SqlType::VarBinary(length) => {
            (Some("bytes"), Some(format!("At most {length} bytes.")))
        }
        SqlType::Blob => (Some("bytes"), Some("At most 65,535 bytes.".into())),
        SqlType::Json => (Some("JSON"), None),
        SqlType::Bit(_) => (Some("bits"), None),
        SqlType::Other(_) => (None, None),
    };
    TypeCard {
        name: sql_type.to_string(),
        what,
        detail,
    }
}

fn describe_fraction(fraction: Fraction) -> &'static str {
    match fraction {
        Fraction::Seconds => "To the second.",
        Fraction::Microseconds => "To the microsecond.",
    }
}

fn describe_integer_range(size: IntegerSize, sign: Sign) -> &'static str {
    match (size, sign) {
        (IntegerSize::Tiny, Sign::Signed) => "-128 to 127",
        (IntegerSize::Tiny, Sign::Unsigned) => "0 to 255",
        (IntegerSize::Small, Sign::Signed) => "-32,768 to 32,767",
        (IntegerSize::Small, Sign::Unsigned) => "0 to 65,535",
        (IntegerSize::Int, Sign::Signed) => "-2,147,483,648 to 2,147,483,647",
        (IntegerSize::Int, Sign::Unsigned) => "0 to 4,294,967,295",
        (IntegerSize::Big, Sign::Signed) => {
            "-9,223,372,036,854,775,808 to 9,223,372,036,854,775,807"
        }
        (IntegerSize::Big, Sign::Unsigned) => "0 to 18,446,744,073,709,551,615",
    }
}
