//! Words and signs whose meaning is SingleStore's own (measured on SingleStore 10.10).

#[derive(Debug, PartialEq, Eq)]
pub struct Word {
    /// As written, in lower case.
    pub signs: &'static [&'static str],
    /// The first line after the sign.
    pub what: &'static str,
    pub body: &'static [&'static str],
    /// The label of SingleStore's page, for the server to look up.
    pub docs_label: Option<&'static str>,
}

const JSON_KEYS: &str = "`::key` gives JSON, `::$key` text, `::%key` a number.";
const JSON_PAGE: &str = "JSON_EXTRACT_<type>";

pub const WORDS: &[Word] = &[
    Word {
        signs: &[":>"],
        what: "cast",
        body: &[
            "`value :> type` converts like `cast(value as type)`.",
            "A number with decimals is rounded, not cut.",
            "`value !:> type` gives the type's default instead of an error when the value does not fit.",
        ],
        docs_label: Some("CAST or CONVERT"),
    },
    Word {
        signs: &["!:>"],
        what: "cast that never fails",
        body: &[
            "`value !:> type` converts like `:>`; a value that does not fit gives the type's default instead of an error.",
        ],
        docs_label: Some("CAST or CONVERT"),
    },
    Word {
        signs: &["::"],
        what: "read a key of a JSON value as JSON",
        body: &[
            JSON_KEYS,
            "A key that is not there gives NULL.",
            "An element of an array is read by its place, counted from 0, in backticks.",
        ],
        docs_label: Some(JSON_PAGE),
    },
    Word {
        signs: &["::$"],
        what: "read a key of a JSON value as text",
        body: &[JSON_KEYS, "A text comes without its quotes."],
        docs_label: Some(JSON_PAGE),
    },
    Word {
        signs: &["::%"],
        what: "read a key of a JSON value as a number",
        body: &[JSON_KEYS, "A value that is no number gives 0."],
        docs_label: Some(JSON_PAGE),
    },
    Word {
        signs: &["<=>"],
        what: "equal, also for NULL",
        body: &[
            "Like `=`, but NULL `<=>` NULL is true and a value `<=>` NULL is false, where `=` gives NULL.",
        ],
        docs_label: None,
    },
    Word {
        signs: &["||"],
        what: "OR, or joins two texts",
        body: &[
            "SingleStore reads `a || b` as `a or b`, unless `PIPES_AS_CONCAT` is in the session's `sql_mode`; then it joins the texts.",
            "`concat(a, b)` always joins.",
        ],
        docs_label: None,
    },
    Word {
        signs: &["<*>"],
        what: "dot product of two vectors",
        body: &[
            "`a <*> b` multiplies the two vectors element by element and adds up the products.",
        ],
        docs_label: Some("DOT_PRODUCT"),
    },
    Word {
        signs: &["<->"],
        what: "Euclidean distance between two vectors",
        body: &[
            "`a <-> b` is the straight-line distance between the points the two vectors stand for.",
        ],
        docs_label: Some("EUCLIDEAN_DISTANCE"),
    },
    Word {
        signs: &["rlike", "regexp"],
        what: "matches a regular expression",
        body: &[
            "`text rlike pattern` is 1 when a part of the text matches.",
            "Upper and lower case differ when the collation ends in `_bin`.",
        ],
        docs_label: Some("RLIKE and REGEXP"),
    },
    Word {
        signs: &["div"],
        what: "division without the remainder",
        body: &["`7 div 2` is 3, where `7 / 2` is 3.5000."],
        docs_label: None,
    },
];

/// The sign or word as written; words in any case.
pub fn find_word(text: &str) -> Option<&'static Word> {
    let lowered = text.trim().to_ascii_lowercase();
    WORDS
        .iter()
        .find(|word| word.signs.contains(&lowered.as_str()))
}
