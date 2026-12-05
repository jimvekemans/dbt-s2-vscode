//! Writes `data/measured.json` and `data/reserved-words.json` from the probe results.
//!
//! cargo run -p s2-functions --example write_measured -- \
//!     <engine-functions-v2.json> <reserved-words.json>
//!
//! `engine-functions-v2.json` holds what `plan_probes`/`read_probe_outcomes` measure per
//! name.

use std::collections::BTreeMap;
use std::path::Path;

use s2_functions::{MeasuredFunction, ReservedWordsFile, WordUse};
use serde::Deserialize;

#[derive(Deserialize)]
struct EngineFunctions {
    engine: String,
    counts_tried: Vec<usize>,
    functions: Vec<MeasuredFunction>,
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [functions_path, words_path] = arguments.as_slice() else {
        eprintln!(
            "usage: write_measured <engine-functions-v2.json> <reserved-words.json>"
        );
        std::process::exit(2);
    };
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");

    let mut engine: EngineFunctions = serde_json::from_str(&read(functions_path))
        .expect("engine-functions-v2.json is valid");
    for function in &mut engine.functions {
        function.name = function.name.to_lowercase();
    }
    engine.functions.sort_by(|a, b| a.name.cmp(&b.name));
    let lines: Vec<String> = engine
        .functions
        .iter()
        .map(|function| serde_json::to_string(function).expect("serializable"))
        .collect();
    let measured = format!(
        "{{\n\"engine\": {},\n\"counts_tried\": {},\n\"functions\": [\n{}\n]\n}}\n",
        serde_json::to_string(&engine.engine).expect("serializable"),
        serde_json::to_string(&engine.counts_tried).expect("serializable"),
        lines.join(",\n"),
    );
    std::fs::write(data.join("measured.json"), measured).expect("data/ is writable");

    let words: BTreeMap<String, BTreeMap<String, u32>> =
        serde_json::from_str(&read(words_path)).expect("reserved-words.json is valid");
    let refused: BTreeMap<String, Vec<WordUse>> = words
        .iter()
        .map(|(word, codes)| (word.to_uppercase(), read_refused_uses(codes)))
        .filter(|(_, uses)| !uses.is_empty())
        .collect();
    let file = ReservedWordsFile {
        engine: engine.engine.clone(),
        words_tried: words.len(),
        refused,
    };
    let lines: Vec<String> = file
        .refused
        .iter()
        .map(|(word, uses)| {
            format!(
                "{}: {}",
                serde_json::to_string(word).expect("serializable"),
                serde_json::to_string(uses).expect("serializable")
            )
        })
        .collect();
    let reserved = format!(
        "{{\n\"engine\": {},\n\"words_tried\": {},\n\"refused\": {{\n{}\n}}\n}}\n",
        serde_json::to_string(&file.engine).expect("serializable"),
        file.words_tried,
        lines.join(",\n"),
    );
    std::fs::write(data.join("reserved-words.json"), reserved)
        .expect("data/ is writable");
    println!(
        "{} names, {} refused words",
        engine.functions.len(),
        file.refused.len()
    );
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Error code per place; 0 is accepted.
fn read_refused_uses(codes: &BTreeMap<String, u32>) -> Vec<WordUse> {
    let place = |word_use: WordUse| match word_use {
        WordUse::Column => "column",
        WordUse::AliasAfterAs => "alias_as",
        WordUse::BareAlias => "alias_bare",
        WordUse::TableAlias => "table_alias",
        WordUse::Qualified => "qualified",
    };
    WordUse::ALL
        .into_iter()
        .filter(|word_use| codes.get(place(*word_use)).is_some_and(|code| *code != 0))
        .collect()
}
