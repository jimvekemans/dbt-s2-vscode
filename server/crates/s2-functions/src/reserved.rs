//! Words the engine refuses as a name, measured per place a name can stand.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordUse {
    /// `select word from t`
    Column,
    /// `select 1 as word`
    AliasAfterAs,
    /// `select 1 word`
    BareAlias,
    /// `from t word`
    TableAlias,
    /// `select t.word from t`
    Qualified,
}

impl WordUse {
    pub const ALL: [WordUse; 5] = [
        WordUse::Column,
        WordUse::AliasAfterAs,
        WordUse::BareAlias,
        WordUse::TableAlias,
        WordUse::Qualified,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservedWord {
    Reserved,
    Free,
}

/// `data/reserved-words.json`: for each refused word, where it was refused.
#[derive(Debug, Serialize, Deserialize)]
pub struct ReservedWordsFile {
    pub engine: String,
    pub words_tried: usize,
    pub refused: BTreeMap<String, Vec<WordUse>>,
}

fn reserved_words() -> &'static ReservedWordsFile {
    static WORDS: OnceLock<ReservedWordsFile> = OnceLock::new();
    WORDS.get_or_init(|| {
        serde_json::from_str(include_str!("../data/reserved-words.json"))
            .expect("data/reserved-words.json is valid")
    })
}

/// A word that was not tried, or tried and accepted, is free. Any letter case.
pub fn check_word(word: &str, used_as: WordUse) -> ReservedWord {
    let refused = reserved_words()
        .refused
        .get(&word.to_uppercase())
        .is_some_and(|uses| uses.contains(&used_as));
    match refused {
        true => ReservedWord::Reserved,
        false => ReservedWord::Free,
    }
}
