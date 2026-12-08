//! The dialect corpus of `fixtures/dialect`: what SingleStore read, measured on the engine,
//! against what the parser reads. Every difference stands in `differences.txt`, and the
//! number of statements per family and verdict in `counts.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use sqlparser::ast::{
    AssignmentTarget, Expr, FunctionArg, FunctionArgExpr, FunctionArguments,
    SelectItem, SetExpr, Spanned, Statement, TableFactor, UnaryOperator, Value,
    visit_expressions,
};
use sqlparser::dialect::SingleStoreDialect;
use sqlparser::parser::Parser;

use crate::{RECURSION_LIMIT, SqlText, locate_span, run_with_large_stack};

const FAMILIES: [(&str, &str); 7] = [
    ("queries", "query"),
    ("dml", "dml"),
    ("tables", "table"),
    ("routines", "routine"),
    ("pipelines", "pipeline"),
    ("session", "session"),
    ("show", "show"),
];

const VERDICTS: [&str; 7] = [
    "ran",
    "denied",
    "unread",
    "refused",
    "syntax",
    "unsupported",
    "documented",
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

struct Entry {
    id: String,
    verdict: String,
    road: String,
    code: Option<u32>,
    detail: String,
    text: String,
}

/// Every `--@` line must be a whole header, so that no entry falls into the one before it.
fn read_family(family: &str, prefix: &str) -> Vec<Entry> {
    let path = fixtures().join("dialect").join(format!("{family}.sql"));
    let text = std::fs::read_to_string(&path).unwrap();
    let mut entries: Vec<Entry> = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let finish = |entries: &mut Vec<Entry>, lines: &mut Vec<&str>| {
        if let Some(entry) = entries.last_mut() {
            entry.text = lines.join("\n").trim_matches('\n').to_string();
        }
        lines.clear();
    };
    for line in text.split('\n') {
        if line.starts_with("--@") {
            finish(&mut entries, &mut lines);
            entries.push(read_header(line, prefix));
        } else if !entries.is_empty() {
            lines.push(line);
        }
    }
    finish(&mut entries, &mut lines);
    entries
}

fn read_header(line: &str, prefix: &str) -> Entry {
    let header = line
        .strip_prefix("--@ ")
        .unwrap_or_else(|| panic!("not a header: {line}"));
    let fields: Vec<&str> = header.splitn(4, " | ").collect();
    assert!(fields.len() >= 3, "not a header: {line}");
    let id = fields[0];
    let number = id
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('-'))
        .unwrap_or_else(|| panic!("{id}: not an id of this family"));
    assert!(
        number.len() == 3 && number.chars().all(|c| c.is_ascii_digit()),
        "{id}: not an id of this family"
    );
    let verdict = fields[1];
    assert!(VERDICTS.contains(&verdict), "{id}: verdict {verdict:?}");
    let road = fields[2];
    let detail = fields.get(3).copied().unwrap_or_default();
    let code = detail
        .split_whitespace()
        .next()
        .and_then(|word| word.parse().ok());
    let entry = Entry {
        id: id.to_string(),
        verdict: verdict.to_string(),
        road: road.to_string(),
        code,
        detail: detail.to_string(),
        text: String::new(),
    };
    check_verdict_against_detail(&entry);
    entry
}

/// The verdict word follows from the engine's code; the road from the verdict.
fn check_verdict_against_detail(entry: &Entry) {
    let id = &entry.id;
    let denial = entry.detail.to_lowercase().contains("denied");
    let well_formed = match entry.verdict.as_str() {
        "ran" => entry.detail.is_empty(),
        "documented" => entry.detail.starts_with("https://docs.singlestore.com/"),
        "syntax" => matches!(entry.code, Some(1064 | 1149)),
        "denied" => {
            denial || matches!(entry.code, Some(1044 | 1045 | 1142 | 1143 | 1227))
        }
        "unread" => {
            denial
                || matches!(entry.code, Some(1044 | 1045 | 1142 | 1143 | 1149 | 1227))
        }
        "unsupported" => {
            entry.code.is_some()
                && (matches!(entry.code, Some(1235 | 1706))
                    || entry.detail.contains("not supported"))
        }
        "refused" => entry.code.is_some_and(|code| code != 1064) && !denial,
        _ => false,
    };
    assert!(
        well_formed,
        "{id}: verdict {} does not fit {:?}",
        entry.verdict, entry.detail
    );
    let road_fits = match entry.verdict.as_str() {
        "documented" => entry.road == "none",
        _ => entry.road == "http" || entry.road.starts_with("session "),
    };
    assert!(road_fits, "{id}: road {:?}", entry.road);
    if entry.verdict == "unread" {
        assert!(
            entry.detail.contains("its twin"),
            "{id}: no twin in the detail"
        );
    }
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
    /// Both read it, as different things: the engine names a column, table or function
    /// that the parser's tree does not have.
    ReadAsOther,
    /// Both refuse it as syntax, at different places.
    SyntaxElsewhere,
    /// Never sent: the parser reads it.
    DocumentedRead,
    /// Never sent: the parser does not read it.
    DocumentedNotRead,
    /// Denied before the engine read all of it: the parser reads it.
    UnreadRead,
    /// Denied before the engine read all of it: the parser does not read it.
    UnreadNotRead,
    /// A reading case: the parser reads other strings, names, comments or statements.
    ReadDifferently,
}

impl Difference {
    fn name(self) -> &'static str {
        match self {
            Difference::NotRead => "not-read",
            Difference::NoRoundTrip => "no-round-trip",
            Difference::ReadButRefused => "read-but-refused",
            Difference::ReadAsOther => "read-as-other",
            Difference::SyntaxElsewhere => "syntax-elsewhere",
            Difference::DocumentedRead => "documented-read",
            Difference::DocumentedNotRead => "documented-not-read",
            Difference::UnreadRead => "unread-read",
            Difference::UnreadNotRead => "unread-not-read",
            Difference::ReadDifferently => "read-differently",
        }
    }
}

enum Reading {
    RoundTrips(Box<Statement>),
    NoRoundTrip(String),
    NotRead(String),
}

fn read_and_print(sql: &str) -> Reading {
    match read_statements(sql) {
        Ok(mut statements) if statements.len() == 1 => {
            let statement = statements.remove(0);
            let printed = statement.to_string();
            match read_statements(&printed) {
                Ok(again) if again.len() == 1 && again[0] == statement => {
                    Reading::RoundTrips(Box::new(statement))
                }
                Ok(_) => Reading::NoRoundTrip(printed),
                Err(error) => Reading::NoRoundTrip(format!("{printed}: {error}")),
            }
        }
        Ok(statements) => Reading::NotRead(format!("{} statements", statements.len())),
        Err(error) => Reading::NotRead(error),
    }
}

type Found = Vec<(String, Difference, String)>;

fn find_corpus_differences() -> (Found, BTreeMap<String, usize>) {
    let mut found = Vec::new();
    let mut counts = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for (family, prefix) in FAMILIES {
        for entry in read_family(family, prefix) {
            assert!(ids.insert(entry.id.clone()), "{} is used twice", entry.id);
            *counts
                .entry(format!("{family} {}", entry.verdict))
                .or_insert(0) += 1;
            if let Some(difference) = compare(&entry) {
                found.push(difference);
            }
        }
    }
    (found, counts)
}

fn compare(entry: &Entry) -> Option<(String, Difference, String)> {
    let reading = read_and_print(&entry.text);
    let id = entry.id.clone();
    let (kind, why) = match (entry.verdict.as_str(), reading) {
        ("documented", Reading::NotRead(error)) => {
            (Difference::DocumentedNotRead, error)
        }
        ("documented", _) => (Difference::DocumentedRead, String::new()),
        ("unread", Reading::NotRead(error)) => (Difference::UnreadNotRead, error),
        ("unread", _) => (Difference::UnreadRead, String::new()),
        ("syntax" | "unsupported", Reading::NotRead(error)) => {
            return find_syntax_elsewhere(entry, &error)
                .map(|why| (id, Difference::SyntaxElsewhere, why));
        }
        ("syntax" | "unsupported", _) => {
            (Difference::ReadButRefused, entry.verdict.clone())
        }
        (_, Reading::NotRead(error)) => (Difference::NotRead, error),
        (_, Reading::NoRoundTrip(printed)) => (Difference::NoRoundTrip, printed),
        (_, Reading::RoundTrips(statement)) => {
            return find_other_reading(entry, &statement)
                .map(|why| (id, Difference::ReadAsOther, why));
        }
    };
    Some((id, kind, why))
}

/// The engine says which column, table or function it did not find; the parser's tree
/// must hold that name, or it read the text as something else. In a query or a data change
/// the name must be a column of the tree; elsewhere a word of what the tree prints.
fn find_other_reading(entry: &Entry, statement: &Statement) -> Option<String> {
    let quoted = entry.detail.split('\'').nth(1)?;
    let name = quoted.rsplit('.').next()?.to_lowercase();
    let holds = match entry.code? {
        1054 if is_query_or_data_change(statement) => holds_column(statement, &name),
        1054 | 1146 | 1128 => prints_word(statement, &name),
        _ => return None,
    };
    (!holds).then(|| format!("the engine looked for {quoted}"))
}

fn is_query_or_data_change(statement: &Statement) -> bool {
    matches!(
        statement,
        Statement::Query(_)
            | Statement::Insert(_)
            | Statement::Update(_)
            | Statement::Delete(_)
    )
}

fn prints_word(statement: &Statement, name: &str) -> bool {
    statement
        .to_string()
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$' || c == '@'))
        .any(|word| word == name)
}

fn is_named(name: &sqlparser::ast::ObjectName, wanted: &str) -> bool {
    name.0
        .last()
        .and_then(|part| part.as_ident())
        .is_some_and(|ident| ident.value.to_lowercase() == wanted)
}

fn holds_column(statement: &Statement, name: &str) -> bool {
    let targeted = match statement {
        Statement::Insert(insert) => insert.columns.iter().any(|column| is_named(column, name)),
        Statement::Update(update) => update.assignments.iter().any(|assignment| {
            matches!(&assignment.target, AssignmentTarget::ColumnName(column) if is_named(column, name))
        }),
        _ => false,
    };
    targeted
        || visit_expressions(statement, |expr| {
            let found = match expr {
                Expr::Identifier(ident) => ident.value.to_lowercase() == name,
                Expr::CompoundIdentifier(idents) => idents
                    .last()
                    .is_some_and(|ident| ident.value.to_lowercase() == name),
                _ => false,
            };
            match found {
                true => ControlFlow::Break(()),
                false => ControlFlow::Continue(()),
            }
        })
        .is_break()
}

/// The engine's "near '…'" starts at the token it refused; the parser names the token it
/// refused after "found:". Both must be the same token.
fn find_syntax_elsewhere(entry: &Entry, error: &str) -> Option<String> {
    if entry.code != Some(1064) {
        return None;
    }
    let near = entry.detail.split(" near '").nth(1)?;
    let near = near
        .rsplit_once("' at line")
        .map_or(near, |(text, _)| text)
        .trim_start();
    let found = error.split("found: ").nth(1)?;
    let found = found.split(" at Line: ").next().unwrap_or(found).trim();
    let same = match found {
        "EOF" => near.is_empty(),
        token => near.to_lowercase().starts_with(&token.to_lowercase()),
    };
    (!same).then(|| format!("the engine stops near {near:?}, the parser at {found:?}"))
}

// --- the reading cases, against the engine's own answers ---------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Datum {
    Int(i64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Datum {
    fn as_int(&self) -> Option<i64> {
        match self {
            Datum::Int(value) => Some(*value),
            Datum::Bytes(bytes) => Some(
                bytes
                    .iter()
                    .fold(0, |sum, byte| sum * 256 + i64::from(*byte)),
            ),
            Datum::Text(text) => text.parse().ok(),
        }
    }

    fn to_json(&self) -> serde_json::Value {
        match self {
            Datum::Int(value) => serde_json::Value::from(*value),
            Datum::Text(text) => serde_json::Value::from(text.clone()),
            Datum::Bytes(bytes) => {
                serde_json::Value::from(String::from_utf8_lossy(bytes).into_owned())
            }
        }
    }
}

/// The one row the statement returns, named and computed as the engine does; `Err` when
/// the text holds something this small evaluator does not know.
fn evaluate_case(
    sql: &str,
    statement: &Statement,
) -> Result<serde_json::Value, String> {
    let Statement::Query(query) = statement else {
        return Err("not a query".into());
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        return Err("not a select".into());
    };
    let mut columns: BTreeMap<String, Datum> = BTreeMap::new();
    for table in &select.from {
        if let TableFactor::Derived { subquery, .. } = &table.relation
            && let SetExpr::Select(inner) = subquery.body.as_ref()
        {
            for item in &inner.projection {
                if let SelectItem::ExprWithAlias { expr, alias } = item {
                    columns
                        .insert(alias.value.clone(), evaluate(expr, &BTreeMap::new())?);
                }
            }
        }
    }
    let text = SqlText::new(sql);
    let mut row = serde_json::Map::new();
    for item in &select.projection {
        let (name, expr) = match item {
            SelectItem::ExprWithAlias { expr, alias } => (alias.value.clone(), expr),
            SelectItem::UnnamedExpr(expr) => {
                let span = locate_span(&text, expr.span()).ok_or("no span")?;
                (text.slice(span).to_string(), expr)
            }
            other => return Err(format!("select item {other}")),
        };
        row.insert(name, evaluate(expr, &columns)?.to_json());
    }
    Ok(serde_json::Value::Array(vec![serde_json::Value::Object(
        row,
    )]))
}

fn evaluate(expr: &Expr, columns: &BTreeMap<String, Datum>) -> Result<Datum, String> {
    let column = |name: &str| {
        columns
            .get(name)
            .cloned()
            .ok_or_else(|| format!("no column {name:?}"))
    };
    match expr {
        Expr::Value(value) => match &value.value {
            Value::Number(number, _) => number
                .parse()
                .map(Datum::Int)
                .map_err(|_| format!("number {number}")),
            Value::SingleQuotedString(text)
            | Value::DoubleQuotedString(text)
            | Value::NationalStringLiteral(text) => Ok(Datum::Text(text.clone())),
            Value::HexStringLiteral(hex) => (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(hex.get(at..at + 2).unwrap_or("x"), 16))
                .collect::<Result<Vec<u8>, _>>()
                .map(Datum::Bytes)
                .map_err(|_| format!("hex {hex}")),
            Value::SingleQuotedByteStringLiteral(bits) => i64::from_str_radix(bits, 2)
                .map(Datum::Int)
                .map_err(|_| format!("bits {bits}")),
            other => Err(format!("value {other}")),
        },
        Expr::Identifier(ident) => column(&ident.value),
        Expr::CompoundIdentifier(idents) => column(
            &idents
                .last()
                .map(|ident| ident.value.clone())
                .unwrap_or_default(),
        ),
        Expr::Nested(inner) => evaluate(inner, columns),
        Expr::Cast { expr, .. } => evaluate(expr, columns),
        Expr::UnaryOp {
            op: UnaryOperator::Minus,
            expr,
        } => Ok(Datum::Int(-integer(expr, columns)?)),
        Expr::BinaryOp { left, op, right } => {
            let (left, right) = (integer(left, columns)?, integer(right, columns)?);
            match op.to_string().as_str() {
                "+" => Ok(Datum::Int(left + right)),
                "-" => Ok(Datum::Int(left - right)),
                other => Err(format!("operator {other}")),
            }
        }
        Expr::Function(function)
            if function.name.to_string().eq_ignore_ascii_case("hex") =>
        {
            let FunctionArguments::List(list) = &function.args else {
                return Err("hex without arguments".into());
            };
            let Some(FunctionArg::Unnamed(FunctionArgExpr::Expr(argument))) =
                list.args.first()
            else {
                return Err("hex of something else".into());
            };
            match evaluate(argument, columns)? {
                Datum::Bytes(bytes) => Ok(Datum::Text(
                    bytes.iter().map(|byte| format!("{byte:02X}")).collect(),
                )),
                other => Err(format!("hex of {other:?}")),
            }
        }
        other => Err(format!("expression {other}")),
    }
}

fn integer(expr: &Expr, columns: &BTreeMap<String, Datum>) -> Result<i64, String> {
    evaluate(expr, columns)?
        .as_int()
        .ok_or_else(|| format!("not a number: {expr}"))
}

fn find_reading_differences() -> Found {
    let path = fixtures().join("live/guard/engine_reading.json");
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = recorded["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 39, "cases");
    let mut found = Vec::new();
    for (number, case) in cases.iter().enumerate() {
        let id = format!("reading-{:02}", number + 1);
        let sql = case["sql"].as_str().unwrap();
        let answer = &case["answer"];
        let differs = match (answer.as_str(), read_statements(sql)) {
            (Some(_), Err(_)) => None,
            (Some(_), Ok(statements)) => Some(format!(
                "the parser reads {} statement(s)",
                statements.len()
            )),
            (None, Err(error)) => Some(error),
            (None, Ok(statements)) if statements.len() != 1 => {
                Some(format!("the parser reads {} statements", statements.len()))
            }
            (None, Ok(statements)) => match evaluate_case(sql, &statements[0]) {
                Ok(row) if row == *answer => None,
                Ok(row) => Some(format!("the parser's reading gives {row}")),
                Err(unknown) => panic!("{id}: the evaluator does not know {unknown}"),
            },
        };
        if let Some(why) = differs {
            found.push((id, Difference::ReadDifferently, why));
        }
    }
    found
}

/// Forms that no corpus entry holds whole. The engine's answers to query-190 and query-194
/// stop right after `qualify` and `top`: it reads them as names. Neither form was sent.
const NAME_FORMS: [(&str, &str); 2] = [
    ("name-01", "select * from t qualify"),
    ("name-02", "select a top from t"),
];

fn find_name_form_differences() -> Found {
    NAME_FORMS
        .into_iter()
        .filter_map(|(id, sql)| match read_statements(sql) {
            Ok(_) => None,
            Err(error) => Some((id.to_string(), Difference::NotRead, error)),
        })
        .collect()
}

#[test]
fn parser_reads_the_dialect_corpus_as_listed() {
    let (found, counts) = run_with_large_stack(|| {
        let (mut found, counts) = find_corpus_differences();
        found.extend(find_reading_differences());
        found.extend(find_name_form_differences());
        (found, counts)
    });
    let mut wrong = Vec::new();
    let listed: BTreeMap<String, (String, String)> =
        read_listed_differences().into_iter().collect();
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
    let pinned = read_counts();
    if pinned != counts {
        wrong.push(format!(
            "counts.txt says {pinned:?}, the corpus holds {counts:?}"
        ));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn measuring_script_never_sends_what_it_must_not() {
    let script = fixtures().join("../scripts/measure-dialect.py");
    let done = std::process::Command::new("python3")
        .arg("-I")
        .arg(&script)
        .arg("--self-check")
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{}{}",
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr)
    );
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

/// `<family> <verdict> <count>` per line; `--` lines are comments.
fn read_counts() -> BTreeMap<String, usize> {
    let path = fixtures().join("dialect/counts.txt");
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with("--"))
        .map(|line| {
            let (key, count) = line.rsplit_once(' ').unwrap();
            (key.to_string(), count.parse().unwrap())
        })
        .collect()
}

#[test]
fn what_the_parser_does_not_close_says_so() {
    const NOT_CLOSED: [&str; 6] = [
        "not-read",
        "read-as-other",
        "read-differently",
        "syntax-elsewhere",
        "unread-read",
        "unread-not-read",
    ];
    let wrong: Vec<String> = read_listed_differences()
        .into_iter()
        .filter(|(_, (kind, reason))| {
            NOT_CLOSED.contains(&kind.as_str())
                && !reason.starts_with("not closed in the alpha")
        })
        .map(|(id, (kind, _))| format!("{id} ({kind})"))
        .collect();
    assert!(
        wrong.is_empty(),
        "not marked as not closed in the alpha: {}",
        wrong.join(", ")
    );
}
