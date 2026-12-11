use std::collections::BTreeMap;
use std::path::Path;

use s2_sql::sqlparser::ast::{Expr, Ident};
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::parser::Parser;
use serde::Deserialize;

use super::*;

fn parse(expression: &str) -> Expr {
    Parser::new(&SingleStoreDialect {})
        .try_with_sql(expression)
        .and_then(|mut parser| parser.parse_expr())
        .unwrap_or_else(|error| panic!("{expression}: {error}"))
}

/// Columns by their last name part; any letter case.
struct Columns(Vec<(&'static str, SqlType)>);

impl ColumnTypes for Columns {
    fn find_column_type(&self, name: &[Ident]) -> Option<SqlType> {
        let last = name.last()?.value.to_lowercase();
        self.0
            .iter()
            .find(|(column, _)| *column == last)
            .map(|(_, sql_type)| sql_type.clone())
    }
}

fn fixture_columns() -> Columns {
    Columns(vec![
        ("amount", read_column_type("decimal(18,2)")),
        ("order_ts", read_column_type("datetime(6)")),
        ("customer_bk", read_column_type("varchar(40)")),
        ("country_code", read_column_type("char(2)")),
        ("quantity", read_column_type("int(11)")),
    ])
}

fn infer_text(expression: &str) -> TypeAnswer {
    infer_expression_type(&parse(expression), &fixture_columns())
}

fn known(spelling: &str) -> TypeAnswer {
    TypeAnswer::Known(read_column_type(spelling))
}

#[test]
fn column_types_of_every_kind_are_read() {
    let cases = [
        ("decimal(18,2)", "decimal(18,2)"),
        ("DECIMAL(10, 0)", "decimal(10,0)"),
        ("tinyint(1)", "tinyint"),
        ("bool", "tinyint"),
        ("smallint(6)", "smallint"),
        ("int(11)", "int"),
        ("bigint(20)", "bigint"),
        ("bigint(20) unsigned", "bigint unsigned"),
        ("float", "float"),
        ("double", "double"),
        ("date", "date"),
        ("time", "time"),
        ("time(6)", "time(6)"),
        ("datetime", "datetime"),
        ("datetime(6)", "datetime(6)"),
        ("timestamp", "timestamp"),
        ("timestamp(6)", "timestamp(6)"),
        ("year", "year"),
        ("char(32)", "char(32)"),
        ("varchar(40)", "varchar(40)"),
        ("text", "text"),
        ("longtext", "longtext"),
        ("binary(16)", "binary(16)"),
        ("varbinary(40)", "varbinary(40)"),
        ("blob", "blob"),
        ("json", "json"),
        ("JSON", "json"),
        ("bit(8)", "bit(8)"),
    ];
    for (text, spelling) in cases {
        let sql_type = read_column_type(text);
        assert!(!matches!(sql_type, SqlType::Other(_)), "{text}");
        assert_eq!(sql_type.to_string(), spelling, "{text}");
    }
}

#[test]
fn a_type_it_cannot_read_is_kept_as_written() {
    let texts = [
        "enum('a','b')",
        "mediumtext",
        "decimal(70,2)",
        "decimal(18)",
        "datetime(3)",
        "varchar",
        "int(11) zerofill",
        "Geography",
        "vector(4, F32)",
    ];
    for text in texts {
        assert_eq!(read_column_type(text), SqlType::Other(text.to_string()));
        assert_eq!(read_column_type(text).to_string(), text);
    }
}

#[derive(Debug, Deserialize)]
struct ResultTypes {
    probes: Vec<Probe>,
}

#[derive(Debug, Deserialize)]
struct Probe {
    function: String,
    arguments: Vec<String>,
    expression: String,
    #[serde(rename = "type")]
    wire_name: Option<String>,
    collation: Option<String>,
    length: Option<String>,
    decimals: Option<String>,
    flags: Option<String>,
}

impl Probe {
    /// The engine's answer in SingleStore's spelling; `None` when it refused the probe.
    fn read_answer(&self) -> Option<SqlType> {
        let number = |text: &Option<String>| -> u64 {
            text.as_deref()
                .expect("a number")
                .parse()
                .expect("a number")
        };
        let collation = self.collation.as_deref().unwrap_or("binary");
        Some(read_wire_type(
            self.wire_name.as_deref()?,
            number(&self.length),
            u32::try_from(number(&self.decimals)).expect("small"),
            self.flags.as_deref().unwrap_or(""),
            !collation.starts_with("binary"),
        ))
    }
}

fn read_probes() -> Vec<Probe> {
    read_probe_file("result-types.json")
}

fn read_probe_file(name: &str) -> Vec<Probe> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let text = std::fs::read_to_string(path).expect("fixture");
    serde_json::from_str::<ResultTypes>(&text)
        .expect("valid fixture")
        .probes
}

#[test]
fn wire_answers_become_singlestore_spelling() {
    let probes = read_probes();
    let constants: Vec<&Probe> = probes
        .iter()
        .filter(|probe| probe.function == "typed constant")
        .collect();
    assert_eq!(constants.len(), 28);
    for probe in constants {
        let written = probe.arguments[0].as_str();
        let spelling = match written {
            "bool" => "tinyint",
            other => other,
        };
        let answer = probe.read_answer().expect("an answer");
        assert_eq!(answer.to_string(), spelling, "{}", probe.expression);
        assert_eq!(answer, read_column_type(written), "{}", probe.expression);
    }
}

/// How many probes the rules answer, each answer checked against the engine's; the
/// JSON probes read the column `payload`, which is `json`.
fn answer_probes(probes: &[Probe]) -> (usize, BTreeMap<String, usize>) {
    let columns = Columns(vec![("payload", SqlType::Json)]);
    let mut answered = 0;
    let mut not_known: BTreeMap<String, usize> = BTreeMap::new();
    for probe in probes {
        let parsed = Parser::new(&SingleStoreDialect {})
            .try_with_sql(&probe.expression)
            .and_then(|mut parser| parser.parse_expr());
        let Ok(expression) = parsed else {
            assert_eq!(probe.read_answer(), None, "{}", probe.expression);
            continue;
        };
        match infer_expression_type(&expression, &columns) {
            TypeAnswer::Known(sql_type) => {
                let answer = probe.read_answer();
                assert_eq!(Some(sql_type), answer, "{}", probe.expression);
                answered += 1;
            }
            TypeAnswer::NotKnown(why) => {
                let key = format!("{} {why:?}", probe.function);
                *not_known.entry(key).or_default() += 1;
            }
        }
    }
    (answered, not_known)
}

#[test]
fn every_claimed_rule_matches_the_engine() {
    let (answered, not_known) = answer_probes(&read_probes());
    assert_eq!(answered, 315, "of 341; not known: {not_known:#?}");
}

#[test]
fn both_measurement_files_are_answered_or_not_known() {
    let mut probes = read_probes();
    probes.extend(read_probe_file("result-types-more.json"));
    assert_eq!(probes.len(), 509);
    let (answered, not_known) = answer_probes(&probes);
    assert_eq!(answered, 473, "of 509; not known: {not_known:#?}");
}

#[test]
fn a_copy_keeps_its_type_and_a_cast_sets_it() {
    assert_eq!(infer_text("amount"), known("decimal(18,2)"));
    assert_eq!(infer_text("orders.amount"), known("decimal(18,2)"));
    assert_eq!(infer_text("(`Order_TS`)"), known("datetime(6)"));
    assert_eq!(
        infer_text("cast(amount as decimal(10,2))"),
        known("decimal(10,2)")
    );
    assert_eq!(infer_text("customer_bk :> int"), known("int"));
    assert_eq!(
        infer_text("customer_bk !:> varchar(20)"),
        known("varchar(20)")
    );
    assert_eq!(infer_text("quantity :> bool"), known("tinyint"));
    assert_eq!(
        infer_text("cast(quantity as char(10))"),
        known("varchar(10)")
    );
    assert_eq!(infer_text("cast(customer_bk as signed)"), known("bigint"));
}

#[test]
fn sum_of_decimal_18_2_is_decimal_40_2() {
    assert_eq!(infer_text("sum(amount)"), known("decimal(40,2)"));
    assert_eq!(
        infer_text("sum(amount :> decimal(60,4))"),
        known("decimal(65,4)")
    );
    assert_eq!(infer_text("count(*)"), known("bigint"));
    assert_eq!(
        infer_text("row_number() over (partition by customer_bk order by order_ts)"),
        known("bigint")
    );
}

#[test]
fn max_of_a_case_keeps_the_branch_type() {
    assert_eq!(
        infer_text("max(case when order_rank = 1 then order_ts end)"),
        known("datetime(6)")
    );
    assert_eq!(
        infer_text("case when amount > 0 then amount else amount end"),
        known("decimal(18,2)")
    );
}

#[test]
fn an_unknown_type_says_why() {
    let cases = [
        ("order_rank", WhyNot::ColumnTypeNotKnown),
        ("null", WhyNot::LiteralNotMeasured),
        ("1.5", WhyNot::LiteralNotMeasured),
        ("no_such_function(amount)", WhyNot::NotAFunction),
        ("reverse(customer_bk)", WhyNot::NoRuleForFunction),
        ("sum(customer_bk)", WhyNot::ArgumentsNotMeasured),
        ("round(amount, 5)", WhyNot::ArgumentsNotMeasured),
        ("now(3)", WhyNot::ArgumentsNotMeasured),
        ("sum(order_rank)", WhyNot::ArgumentNotKnown),
        ("min(amount) over ()", WhyNot::WindowNotMeasured),
        (
            "case when 1 = 1 then amount else 1 end",
            WhyNot::BranchesDiffer,
        ),
        ("cast(amount as time)", WhyNot::CastTargetNotMeasured),
        ("cast(amount as double)", WhyNot::CastTargetNotMeasured),
        ("amount :> mediumint", WhyNot::CastTargetNotMeasured),
        ("amount ^ amount", WhyNot::OperatorNotMeasured),
        ("quantity + order_ts", WhyNot::ArgumentsNotMeasured),
        ("customer_bk::$name", WhyNot::ArgumentsNotMeasured),
        ("exists (select 1)", WhyNot::ExpressionNotCovered),
    ];
    for (expression, why) in cases {
        assert_eq!(
            infer_text(expression),
            TypeAnswer::NotKnown(why),
            "{expression}"
        );
    }
}

#[test]
fn type_cards_read_as_the_goldens_show() {
    let golden = [
        (
            "decimal(18,2)",
            "**decimal(18,2)** · exact number\n\n18 digits in all, 2 of them after the point.",
        ),
        (
            "datetime(6)",
            "**datetime(6)** · date and time\n\n\
             To the microsecond. No time zone: the value is stored as written.",
        ),
        (
            "char(32)",
            "**char(32)** · text of a fixed length\n\n\
             Always 32 characters; shorter values are padded with spaces.",
        ),
    ];
    for (spelling, card) in golden {
        let sql_type = read_column_type(spelling);
        assert_eq!(describe_type(&sql_type).to_markdown(), card);
    }
    assert_eq!(
        describe_type(&read_column_type("enum('a')")).to_markdown(),
        "**enum('a')**"
    );
    assert_eq!(
        describe_type(&read_column_type("json")).to_markdown(),
        "**json** · JSON"
    );
}

#[test]
fn every_kind_of_type_has_a_card() {
    for probe in read_probes()
        .iter()
        .filter(|probe| probe.function == "typed constant")
    {
        let card = describe_type(&read_column_type(&probe.arguments[0]));
        assert!(card.what.is_some(), "{}", probe.arguments[0]);
    }
}

/// The live matrix of `s2-live/tests/style_spellings.rs` showed each pair returns the same
/// type and value.
#[test]
fn nvl_lcase_ucase_and_character_length_have_the_types_of_the_names_they_are_synonyms_of()
 {
    for (synonym, name) in [
        ("nvl(amount, amount)", "ifnull(amount, amount)"),
        (
            "nvl(customer_bk, customer_bk)",
            "ifnull(customer_bk, customer_bk)",
        ),
        ("lcase(customer_bk)", "lower(customer_bk)"),
        ("ucase(country_code)", "upper(country_code)"),
        ("character_length(customer_bk)", "char_length(customer_bk)"),
    ] {
        let expected = infer_text(name);
        assert!(
            matches!(expected, TypeAnswer::Known(_)),
            "{name}: {expected:?}"
        );
        assert_eq!(infer_text(synonym), expected, "{synonym}");
    }
}
