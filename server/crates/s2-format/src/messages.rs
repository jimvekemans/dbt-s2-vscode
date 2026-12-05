//! The texts, in one place (golden: `fixtures/edit/goldens/format.md`).

use crate::NotFormatted;

/// The one line the user reads.
pub fn describe_refusal(reason: &NotFormatted) -> String {
    let _ = reason;
    String::new()
}
