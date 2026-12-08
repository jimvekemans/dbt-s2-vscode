//! The texts, in one place (golden: `fixtures/edit/goldens/format.md`).

use std::time::Duration;

use crate::sqlfmt::DEFAULT_TIME_LIMIT;
use crate::{Change, NotFormatted, Side, TriedPlace};

const UNCHANGED: &str = "The file is unchanged.";

const SQLFMT_PATH_SETTING: &str = "dbtS2.format.sqlfmtPath";

/// The one line the user reads.
pub fn describe_refusal(reason: &NotFormatted) -> String {
    match reason {
        NotFormatted::MoreThanLayout { line, change } => format!(
            "Not formatted: sqlfmt's result would change more than the layout (line {line}: {}). {UNCHANGED}",
            describe_change(change)
        ),
        NotFormatted::TableCase {
            written,
            sqlfmt_writes,
        } => format!(
            "Not formatted: sqlfmt would write the table {} as {}, and SingleStore tells the two apart. Put the name in backticks to keep it. {UNCHANGED}",
            quote(written),
            quote(sqlfmt_writes)
        ),
        NotFormatted::CteTakesTable { cte, sqlfmt_writes } => format!(
            "Not formatted: sqlfmt would write the CTE {} as {}, the name of a table this file reads, and SingleStore tells the two apart. {UNCHANGED}",
            quote(cte),
            quote(sqlfmt_writes)
        ),
        NotFormatted::JinjaSpellsOldName {
            written,
            sqlfmt_writes,
            tag_line,
        } => format!(
            "Not formatted: sqlfmt would write {} as {}, but a Jinja tag on line {tag_line} still says {}, and SingleStore tells the two apart. {UNCHANGED}",
            quote(written),
            quote(sqlfmt_writes),
            quote(written)
        ),
        NotFormatted::SqlfmtRefused { message } => describe_sqlfmt_refusal(message),
        NotFormatted::SqlfmtNotFound { tried } => {
            let places: Vec<String> = tried.iter().map(describe_place).collect();
            let advice = match tried
                .iter()
                .any(|place| matches!(place, TriedPlace::Setting(_)))
            {
                true => format!("Install it, or correct {SQLFMT_PATH_SETTING}."),
                false => format!("Install it, or set {SQLFMT_PATH_SETTING}."),
            };
            format!(
                "Not formatted: dbt S2 formats with sqlfmt and found none (tried: {}). {advice}",
                places.join(", ")
            )
        }
        NotFormatted::CouldNotStart { program, reason } => format!(
            "Not formatted: dbt S2 could not start {program}: {reason}. {UNCHANGED}"
        ),
        NotFormatted::NoAnswer { limit } if *limit < DEFAULT_TIME_LIMIT => format!(
            "Not formatted: sqlfmt did not answer within {}. Format Document gives it {}.",
            describe_duration(*limit),
            DEFAULT_TIME_LIMIT.as_secs()
        ),
        NotFormatted::NoAnswer { limit } => format!(
            "Not formatted: sqlfmt did not answer within {}.",
            describe_duration(*limit)
        ),
        NotFormatted::JinjaIncomplete => {
            format!(
                "Not formatted: the Jinja of this file is not complete. {UNCHANGED}"
            )
        }
        NotFormatted::Unreadable(Side::Text) => format!(
            "Not formatted: dbt S2 cannot read the SQL of this file, so it cannot check sqlfmt's result. {UNCHANGED}"
        ),
        NotFormatted::Unreadable(Side::Result) => format!(
            "Not formatted: dbt S2 cannot read sqlfmt's result, so it cannot check it. {UNCHANGED}"
        ),
    }
}

fn describe_change(change: &Change) -> String {
    match change {
        Change::Became {
            written,
            sqlfmt_writes,
        } => format!("{} became {}", quote(written), quote(sqlfmt_writes)),
        Change::IsGone(gone) => format!("{} is gone", quote(gone)),
        Change::IsNew(new) => format!("{} is new", quote(new)),
        Change::Moved { moved, past } => {
            format!("{} moved past {}", quote(moved), quote(past))
        }
    }
}

/// What sqlfmt writes for a file too big or too nested, and for text it cannot read, says
/// nothing a person can act on: a reason of ours comes first, its first line after.
fn describe_sqlfmt_refusal(message: &str) -> String {
    let first_line = message.lines().next().unwrap_or_default();
    let reason = if first_line.starts_with("RecursionError") {
        "sqlfmt gave up on this file, which is too big or too deeply nested for it."
    } else if first_line.starts_with("Could not parse SQL at position") {
        "sqlfmt cannot read some of the text in this file."
    } else {
        return format!("Not formatted: sqlfmt could not read this file: {message}");
    };
    format!("Not formatted: {reason} {UNCHANGED} sqlfmt said: {first_line}")
}

fn describe_place(place: &TriedPlace) -> String {
    match place {
        TriedPlace::Setting(path) => {
            format!(
                "{} from {SQLFMT_PATH_SETTING}",
                quote(&path.display().to_string())
            )
        }
        TriedPlace::PathVariable => "sqlfmt on your PATH".to_string(),
    }
}

/// In backticks; text that holds one is set off with two and a space, as Markdown does.
fn quote(text: &str) -> String {
    match text.contains('`') {
        true => format!("`` {text} ``"),
        false => format!("`{text}`"),
    }
}

fn describe_duration(limit: Duration) -> String {
    match (limit.subsec_millis(), limit.as_secs()) {
        (0, 1) => "1 second".to_string(),
        (0, seconds) => format!("{seconds} seconds"),
        _ => format!("{} milliseconds", limit.as_millis()),
    }
}
