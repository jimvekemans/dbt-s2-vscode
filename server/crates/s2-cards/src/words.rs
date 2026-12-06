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

pub const WORDS: &[Word] = &[];

pub fn find_word(text: &str) -> Option<&'static Word> {
    let _ = text;
    None
}
