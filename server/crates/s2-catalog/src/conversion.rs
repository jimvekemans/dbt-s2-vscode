//! How the warehouse converts a value to another type: its
//! `data_conversion_compatibility_level`, e.g. `8.0`.

use std::fmt;

/// Levels order as numbers do: `6.5` is below `7.0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConversionLevel {
    pub major: u16,
    pub minor: u16,
}

impl ConversionLevel {
    pub const fn new(major: u16, minor: u16) -> ConversionLevel {
        ConversionLevel { major, minor }
    }

    /// `8.0`: two numbers with a point between. Any other text is not a level.
    pub fn read(text: &str) -> Option<ConversionLevel> {
        let (major, minor) = text.trim().split_once('.')?;
        let number = |part: &str| {
            let is_number =
                !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
            is_number.then(|| part.parse().ok()).flatten()
        };
        Some(ConversionLevel::new(number(major)?, number(minor)?))
    }
}

impl fmt::Display for ConversionLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}
