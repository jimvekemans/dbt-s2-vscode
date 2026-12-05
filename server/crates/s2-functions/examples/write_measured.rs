//! Writes `data/measured.json` and `data/reserved-words.json` from the probe results.
//!
//! cargo run -p s2-functions --example write_measured -- \
//!     <engine-functions.json> <result-types.json> <reserved-words.json>
//!
//! `engine-functions.json` holds what `plan_probes`/`read_probe_outcomes` measure per
//! name; `result-types.json` adds the counts seen accepted with literal arguments only.

use std::collections::BTreeMap;
use std::path::Path;

use s2_functions::{MeasuredFunction, MeasuredKind, ReservedWordsFile, WordUse};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct EngineFunctions {
    engine: String,
    arities_tried: Vec<usize>,
    functions: Vec<MeasuredFunction>,
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [functions_path, types_path, words_path] = arguments.as_slice() else {
        eprintln!(
            "usage: write_measured <engine-functions.json> <result-types.json> \
             <reserved-words.json>"
        );
        std::process::exit(2);
    };
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");

    let mut engine: EngineFunctions = serde_json::from_str(&read(functions_path))
        .expect("engine-functions.json is valid");
    let probes: Value = serde_json::from_str(&read(types_path)).expect("valid JSON");
    for function in &mut engine.functions {
        function.name = function.name.to_lowercase();
    }
    for (name, count) in gather_accepted_calls(&probes) {
        let Some(function) = engine.functions.iter_mut().find(|f| f.name == name)
        else {
            continue;
        };
        if function.kind == MeasuredKind::Function
            && !function.plain.contains(&count)
            && !function.also_accepted.contains(&count)
        {
            function.also_accepted.push(count);
            function.also_accepted.sort_unstable();
        }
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
        serde_json::to_string(&engine.arities_tried).expect("serializable"),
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

/// `(name, argument count)` of every plain call the type probes saw accepted.
fn gather_accepted_calls(probes: &Value) -> Vec<(String, usize)> {
    let empty = Vec::new();
    let probes = probes["probes"].as_array().unwrap_or(&empty);
    probes
        .iter()
        .filter(|probe| probe.get("type").is_some())
        .filter_map(|probe| probe["expression"].as_str())
        .filter_map(read_call)
        .collect()
}

/// `now(6)` is `("now", 1)`; a call with `over`, or anything else, is `None`.
fn read_call(expression: &str) -> Option<(String, usize)> {
    let open = expression.find('(')?;
    let name = &expression[..open];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let mut depth = 0;
    let mut commas = 0;
    let mut close = None;
    for (offset, character) in expression[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            ',' if depth == 1 => commas += 1,
            _ => {}
        }
    }
    let close = close?;
    if !expression[close + 1..].trim().is_empty() {
        return None;
    }
    let inside = expression[open + 1..close].trim();
    let count = match inside.is_empty() {
        true => 0,
        false => commas + 1,
    };
    Some((name.to_string(), count))
}
