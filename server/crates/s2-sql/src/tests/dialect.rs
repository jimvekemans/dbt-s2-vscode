//! The dialect corpus of `fixtures/dialect`: what SingleStore read, measured on the engine,
//! against what the parser reads. Every difference stands in `differences.txt`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sqlparser::ast::Statement;
use sqlparser::dialect::SingleStoreDialect;
use sqlparser::parser::Parser;

use crate::{RECURSION_LIMIT, run_with_large_stack};

const FAMILIES: [&str; 7] = [
    "queries",
    "dml",
    "tables",
    "routines",
    "pipelines",
    "session",
    "show",
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

struct Entry {
    id: String,
    fields: Vec<String>,
    text: String,
}

/// `--@ <id> | <fields...>` starts an entry; its text runs to the next `--@` line.
fn read_entries(path: &Path) -> Vec<Entry> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut entries: Vec<Entry> = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    for line in text.split('\n').chain(std::iter::once("--@ end")) {
        if let Some(header) = line.strip_prefix("--@ ") {
            if let Some(entry) = entries.last_mut() {
                entry.text = spell_out_characters(lines.join("\n").trim_matches('\n'));
            }
            lines.clear();
            let mut fields = header.split(" | ").map(|field| field.trim().to_string());
            let id = fields.next().unwrap();
            entries.push(Entry {
                id,
                fields: fields.collect(),
                text: String::new(),
            });
        } else if !entries.is_empty() {
            lines.push(line);
        }
    }
    entries.pop();
    entries
}

/// `<U+00A0>` becomes that character.
fn spell_out_characters(text: &str) -> String {
    let mut spelled = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("<U+") {
        let (before, marker) = rest.split_at(at);
        let end = marker.find('>').unwrap();
        let code = u32::from_str_radix(&marker[3..end], 16).unwrap();
        spelled.push_str(before);
        spelled.push(char::from_u32(code).unwrap());
        rest = &marker[end + 1..];
    }
    spelled + rest
}

fn read_statements(sql: &str) -> Result<Vec<Statement>, String> {
    let dialect = SingleStoreDialect {};
    Parser::new(&dialect)
        .with_recursion_limit(RECURSION_LIMIT)
        .try_with_sql(sql)
        .and_then(|mut parser| parser.parse_statements())
        .map_err(|error| error.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Difference {
    /// The engine reads it; the parser does not, or reads several statements.
    NotRead,
    /// The parser reads it, but what the tree prints reads as another tree.
    NoRoundTrip,
    /// The engine refuses it as syntax or as not supported; the parser reads it.
    ReadButRefused,
    /// A reading case: the parser finds other strings, names or comments than the engine.
    ReadDifferently,
}

impl Difference {
    fn name(self) -> &'static str {
        match self {
            Difference::NotRead => "not-read",
            Difference::NoRoundTrip => "no-round-trip",
            Difference::ReadButRefused => "read-but-refused",
            Difference::ReadDifferently => "read-differently",
        }
    }
}

enum Reading {
    RoundTrips,
    NoRoundTrip(String),
    NotRead(String),
}

fn read_and_print(sql: &str) -> Reading {
    match read_statements(sql) {
        Ok(statements) if statements.len() == 1 => {
            let printed = statements[0].to_string();
            match read_statements(&printed) {
                Ok(again) if again == statements => Reading::RoundTrips,
                Ok(_) => Reading::NoRoundTrip(printed),
                Err(error) => Reading::NoRoundTrip(format!("{printed}: {error}")),
            }
        }
        Ok(statements) => Reading::NotRead(format!("{} statements", statements.len())),
        Err(error) => Reading::NotRead(error),
    }
}

fn find_corpus_differences() -> Vec<(String, Difference, String)> {
    let mut found = Vec::new();
    let mut measured = 0;
    for family in FAMILIES {
        let path = fixtures().join("dialect").join(format!("{family}.sql"));
        for entry in read_entries(&path) {
            let verdict = entry.fields.first().map(String::as_str).unwrap_or("?");
            let engine_reads = match verdict {
                "ran" | "denied" | "refused" | "documented" => true,
                "syntax" | "unsupported" => false,
                other => panic!("{}: verdict {other:?} is not measured", entry.id),
            };
            measured += 1;
            let reading = read_and_print(&entry.text);
            let difference = match (engine_reads, reading) {
                (true, Reading::RoundTrips) | (false, Reading::NotRead(_)) => None,
                (true, Reading::NotRead(error)) => Some((Difference::NotRead, error)),
                (true, Reading::NoRoundTrip(printed)) => {
                    Some((Difference::NoRoundTrip, printed))
                }
                (false, _) => Some((Difference::ReadButRefused, verdict.to_string())),
            };
            if let Some((kind, why)) = difference {
                found.push((entry.id, kind, why));
            }
        }
    }
    assert!(measured > 700, "{measured} statements in the corpus");
    found
}

fn find_reading_differences() -> Vec<(String, Difference, String)> {
    let path = fixtures().join("live/guard/engine_reading.json");
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = recorded["cases"].as_array().unwrap();
    let readings = read_entries(&fixtures().join("dialect/reading.txt"));
    assert_eq!(readings.len(), cases.len(), "one reading per case");
    let mut found = Vec::new();
    for (reading, case) in readings.iter().zip(cases) {
        assert_eq!(
            reading.fields.first().map(String::as_str),
            case["what"].as_str(),
            "{}",
            reading.id
        );
        let sql = case["sql"].as_str().unwrap();
        let parsed = read_statements(sql);
        let differs = match reading.text.as_str() {
            "error" => parsed.is_ok().then(|| "the parser reads it".to_string()),
            "same" => parsed.err(),
            engine => match (parsed, read_statements(engine)) {
                (Ok(statements), Ok(expected)) if statements == expected => None,
                (Ok(statements), Ok(_)) => Some(format!(
                    "reads {}",
                    statements
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("; ")
                )),
                (Err(error), Ok(_)) => Some(error),
                (_, Err(error)) => {
                    panic!("{}: the engine's reading: {error}", reading.id)
                }
            },
        };
        if let Some(why) = differs {
            found.push((reading.id.clone(), Difference::ReadDifferently, why));
        }
    }
    found
}

#[test]
fn parser_reads_the_dialect_corpus_as_listed() {
    let found = run_with_large_stack(|| {
        let mut found = find_corpus_differences();
        found.extend(find_reading_differences());
        found
    });
    let listed: BTreeMap<String, (String, String)> =
        read_listed_differences().into_iter().collect();
    let mut wrong = Vec::new();
    for (id, kind, why) in &found {
        match listed.get(id) {
            Some((listed_kind, _)) if listed_kind == kind.name() => {}
            Some((listed_kind, _)) => wrong.push(format!(
                "{id}: listed as {listed_kind}, found {} ({why})",
                kind.name()
            )),
            None => wrong.push(format!("{id}: {} is not listed ({why})", kind.name())),
        }
    }
    for (id, (kind, _)) in &listed {
        if !found.iter().any(|(found_id, _, _)| found_id == id) {
            wrong.push(format!(
                "{id}: listed as {kind}, but parser and engine agree"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `<id> | <kind> | <reason>` per line; `--` lines are comments.
fn read_listed_differences() -> Vec<(String, (String, String))> {
    let path = fixtures().join("dialect/differences.txt");
    let text = std::fs::read_to_string(path).unwrap();
    let mut listed = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() || line.starts_with("--") {
            continue;
        }
        let mut fields = line.splitn(3, " | ").map(str::trim);
        let (Some(id), Some(kind), Some(reason)) =
            (fields.next(), fields.next(), fields.next())
        else {
            panic!("not `<id> | <kind> | <reason>`: {line}");
        };
        assert!(!reason.is_empty(), "{id}: no reason");
        assert!(
            !listed.iter().any(|(seen, _)| seen == id),
            "{id} is listed twice"
        );
        listed.push((id.to_string(), (kind.to_string(), reason.to_string())));
    }
    listed
}
