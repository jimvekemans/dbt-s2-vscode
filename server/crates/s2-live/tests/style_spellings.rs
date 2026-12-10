//! Are the two spellings of each wording rule the same thing on SingleStore? Each pair
//! is asked of the engine over a matrix of types, and the result type and the value of
//! one spelling are compared with the other's. What the matrix showed is what the style
//! rules rewrite and what they leave: a pair that does not hold is asserted as such.
//!
//! Ignored unless run through `server/scripts/fixture-warehouse.sh run`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arrow::util::display::{ArrayFormatter, FormatOptions};
use s2_adbc::{AdbcWarehouse, locate_driver};
use s2_warehouse::{
    Channel, ConnectionDetails, QueryLimits, SessionSetup, SettingValue, Warehouse,
    prepare_read_only_statement,
};

fn live_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is not set: run through server/scripts/fixture-warehouse.sh run")
    })
}

fn connect_live() -> AdbcWarehouse {
    assert_eq!(live_env("DBT_S2_LIVE_TESTS"), "1");
    let text = |name: &str| SettingValue::Text(live_env(name));
    let details = ConnectionDetails::for_target("live_shop", "default")
        .with_setting("host", text("SINGLESTORE_HOST"))
        .with_setting("port", SettingValue::Number(live_env("SINGLESTORE_PORT")))
        .with_setting("user", text("SINGLESTORE_USER"))
        .with_setting("password", text("SINGLESTORE_PASS"))
        .with_setting("database", text("SINGLESTORE_DB"));
    let setting = PathBuf::from(live_env("DBT_S2_DRIVER"));
    let driver =
        locate_driver(Some(&setting), Path::new("/nonexistent/bin/x")).unwrap();
    AdbcWarehouse::connect(&details, &driver, &SessionSetup::default())
        .unwrap_or_else(|error| panic!("connect: {error}"))
}

/// What the engine says to a constant select of one column.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// It refuses; the first words of why.
    Refused(String),
    Returns {
        /// The Arrow type and the driver's `sql.*` facts: name, precision, scale.
        kind: String,
        value: String,
    },
}

impl Answer {
    fn is_refused(&self) -> bool {
        matches!(self, Answer::Refused(_))
    }
}

fn ask(warehouse: &AdbcWarehouse, expression: &str) -> Answer {
    let sql = format!("select {expression} as v");
    let statement = prepare_read_only_statement(&sql).unwrap();
    let limits = QueryLimits::preview().max_rows(2);
    let result = match warehouse.query(&statement, Channel::Interactive, &limits) {
        Ok(result) => result,
        Err(error) => {
            return Answer::Refused(error.to_string().chars().take(70).collect());
        }
    };
    let field = result.schema.field(0);
    let mut facts: Vec<String> = field
        .metadata()
        .iter()
        .filter(|(key, _)| key.starts_with("sql.") && *key != "sql.column_name")
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    facts.sort();
    let value = result
        .batches
        .first()
        .filter(|batch| batch.num_rows() > 0)
        .map(|batch| {
            let options = FormatOptions::default();
            let formatter = ArrayFormatter::try_new(batch.column(0), &options).unwrap();
            formatter.value(0).to_string()
        })
        .unwrap_or_default();
    Answer::Returns {
        kind: format!("{} {}", field.data_type(), facts.join(" ")),
        value,
    }
}

/// Whether the values are compared too: a clock gives another value each time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Compare {
    TypeAndValue,
    TypeOnly,
}

/// The cases, by name, whose spellings do not answer alike.
type Disagreements = BTreeMap<String, Vec<(String, Answer)>>;

fn compare(
    warehouse: &AdbcWarehouse,
    how: Compare,
    case: String,
    spellings: &[String],
    found: &mut Disagreements,
) {
    let answers: Vec<(String, Answer)> = spellings
        .iter()
        .map(|spelling| (spelling.clone(), ask(warehouse, spelling)))
        .collect();
    let alike = |left: &Answer, right: &Answer| match (left, right, how) {
        (Answer::Refused(_), Answer::Refused(_), _) => true,
        (
            Answer::Returns { kind: a, .. },
            Answer::Returns { kind: b, .. },
            Compare::TypeOnly,
        ) => a == b,
        (left, right, _) => left == right,
    };
    let first = &answers[0].1;
    if answers.iter().any(|(_, answer)| !alike(first, answer)) {
        found.insert(case, answers);
    }
}

/// One value of each type of the matrix.
const MATRIX: [(&str, &str); 11] = [
    ("integer", "(1 :> bigint)"),
    ("decimal", "(1.5 :> decimal(10,2))"),
    ("double", "(1.5 :> double)"),
    ("char", "('abc' :> char(10))"),
    ("varchar", "('abc' :> varchar(10))"),
    ("binary", "('abc' :> binary(10))"),
    ("date", "('2024-01-02' :> date)"),
    ("datetime", "('2024-01-02 03:04:05' :> datetime)"),
    (
        "datetime(6)",
        "('2024-01-02 03:04:05.123456' :> datetime(6))",
    ),
    ("time", "('03:04:05' :> time)"),
    ("null", "null"),
];

/// Values that a conversion treats with care: too big, not a number, not a date.
const ODD_VALUES: [&str; 12] = [
    "'1.555'",
    "'12abc'",
    "'999999999999'",
    "'2024-13-45'",
    "'0000-00-00'",
    "'24:61:61'",
    "1e30",
    "-1.555",
    "''",
    "'1.5'",
    "1.555",
    "99999999999.5",
];

fn describe_found(found: &Disagreements) -> String {
    let mut text = String::new();
    for (case, answers) in found {
        text.push_str(&format!("{case}\n"));
        for (spelling, answer) in answers {
            text.push_str(&format!("    {spelling}  =>  {answer:?}\n"));
        }
    }
    text
}

fn spell_cast(value: &str, target: &str) -> [String; 3] {
    [
        format!("cast({value} as {target})"),
        format!("convert({value}, {target})"),
        format!("({value} :> {target})"),
    ]
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn nvl_ifnull_and_coalesce_return_the_same_type_and_value_for_every_pair_of_the_matrix()
{
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    for (left, a) in MATRIX {
        for (right, b) in MATRIX {
            let spellings =
                ["nvl", "ifnull", "coalesce"].map(|name| format!("{name}({a}, {b})"));
            let case = format!("coalesce: {left}, {right}");
            compare(
                &warehouse,
                Compare::TypeAndValue,
                case,
                &spellings,
                &mut found,
            );
        }
    }
    let _ = warehouse.close();
    assert!(found.is_empty(), "{}", describe_found(&found));
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn not_equal_and_bang_equal_return_the_same_for_every_pair_of_the_matrix() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    for (left, a) in MATRIX {
        for (right, b) in MATRIX {
            let spellings = [format!("({a} <> {b})"), format!("({a} != {b})")];
            let case = format!("not-equal: {left}, {right}");
            compare(
                &warehouse,
                Compare::TypeAndValue,
                case,
                &spellings,
                &mut found,
            );
        }
    }
    let _ = warehouse.close();
    assert!(found.is_empty(), "{}", describe_found(&found));
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn the_function_names_return_the_same_type_as_the_names_they_become() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    for (kind, value) in MATRIX {
        for (old, new) in [
            ("lcase", "lower"),
            ("ucase", "upper"),
            ("character_length", "char_length"),
        ] {
            let spellings = [format!("{old}({value})"), format!("{new}({value})")];
            let case = format!("function-names: {old} of {kind}");
            compare(
                &warehouse,
                Compare::TypeAndValue,
                case,
                &spellings,
                &mut found,
            );
        }
    }
    let clocks = [
        ("now()", "current_timestamp()"),
        ("now(6)", "current_timestamp(6)"),
        ("curdate()", "current_date()"),
        ("curtime()", "current_time()"),
        ("curtime(6)", "current_time(6)"),
        ("current_timestamp", "current_timestamp()"),
        ("current_date", "current_date()"),
        ("current_time", "current_time()"),
    ];
    for (old, new) in clocks {
        let spellings = [old.to_string(), new.to_string()];
        compare(
            &warehouse,
            Compare::TypeOnly,
            format!("function-names: {old}"),
            &spellings,
            &mut found,
        );
    }
    let _ = warehouse.close();
    assert!(found.is_empty(), "{}", describe_found(&found));
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn dec_and_real_are_decimal_and_double_but_a_cast_refuses_numeric_and_fixed() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    let renamed = [
        ("dec(10,2)", "decimal(10,2)"),
        ("dec", "decimal"),
        ("real", "double"),
    ];
    for (kind, value) in MATRIX {
        for (old, new) in renamed {
            let spellings = [
                format!("cast({value} as {old})"),
                format!("cast({value} as {new})"),
            ];
            compare(
                &warehouse,
                Compare::TypeAndValue,
                format!("cast {kind} as {old}"),
                &spellings,
                &mut found,
            );
            let spellings =
                [format!("({value} :> {old})"), format!("({value} :> {new})")];
            compare(
                &warehouse,
                Compare::TypeAndValue,
                format!("{kind} :> {old}"),
                &spellings,
                &mut found,
            );
        }
        for (old, new) in [
            ("numeric(10,2)", "decimal(10,2)"),
            ("fixed(10,2)", "decimal(10,2)"),
            ("numeric", "decimal"),
            ("fixed", "decimal"),
        ] {
            let spellings =
                [format!("({value} :> {old})"), format!("({value} :> {new})")];
            compare(
                &warehouse,
                Compare::TypeAndValue,
                format!("{kind} :> {old}"),
                &spellings,
                &mut found,
            );
        }
    }
    assert!(found.is_empty(), "{}", describe_found(&found));
    for word in ["numeric(10,2)", "fixed(10,2)", "numeric", "fixed"] {
        let refused = ask(&warehouse, &format!("cast(1 as {word})"));
        assert!(refused.is_refused(), "cast(1 as {word}) is {refused:?}");
        let converted = ask(&warehouse, &format!("convert(1, {word})"));
        assert!(
            converted.is_refused(),
            "convert(1, {word}) is {converted:?}"
        );
    }
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_convert_and_the_cast_operator_are_the_same_thing_for_date_datetime_and_time_only()
 {
    let warehouse = connect_live();
    let same = ["date", "datetime", "datetime(6)", "time", "time(6)"];
    let mut found = Disagreements::new();
    for (kind, value) in MATRIX {
        for target in same {
            let case = format!("{kind} to {target}");
            compare(
                &warehouse,
                Compare::TypeAndValue,
                case,
                &spell_cast(value, target),
                &mut found,
            );
        }
    }
    for value in ODD_VALUES {
        for target in same {
            let case = format!("{value} to {target}");
            compare(
                &warehouse,
                Compare::TypeAndValue,
                case,
                &spell_cast(value, target),
                &mut found,
            );
        }
    }
    assert!(found.is_empty(), "{}", describe_found(&found));

    // Where the cast operator is another thing: the type it returns, or that it refuses.
    for target in [
        "char",
        "char(10)",
        "binary",
        "binary(10)",
        "signed",
        "unsigned",
        "signed integer",
        "double",
        "float",
        "json",
    ] {
        let mut differing = Disagreements::new();
        for (kind, value) in MATRIX {
            let case = format!("{kind} to {target}");
            compare(
                &warehouse,
                Compare::TypeAndValue,
                case,
                &spell_cast(value, target),
                &mut differing,
            );
        }
        assert!(
            !differing.is_empty(),
            "`:>` is the same as `cast` for {target}"
        );
        let converted_alike = differing
            .values()
            .all(|answers| answers[0].1 == answers[1].1);
        assert!(
            converted_alike,
            "convert is not cast for {target}:\n{}",
            describe_found(&differing)
        );
    }
    assert_eq!(
        ask(&warehouse, "cast(1 as char(10))"),
        Answer::Returns {
            kind: "Utf8 sql.database_type_name=VARCHAR".to_string(),
            value: "1".to_string()
        }
    );
    assert_eq!(
        ask(&warehouse, "(1 :> char(10))"),
        Answer::Returns {
            kind: "Utf8 sql.database_type_name=CHAR".to_string(),
            value: "1".to_string()
        }
    );
    // A value too big for the decimal: the cast keeps what the type holds, the operator stops.
    for value in ["'999999999999'", "1e30", "99999999999.5"] {
        let cast = ask(&warehouse, &format!("cast({value} as decimal(10,2))"));
        let operator = ask(&warehouse, &format!("({value} :> decimal(10,2))"));
        assert!(!cast.is_refused(), "{cast:?}");
        assert!(operator.is_refused(), "{operator:?}");
    }
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn if_and_case_return_the_same_type_except_for_the_precision_of_a_decimal_and_an_integer()
 {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    for (left, a) in MATRIX {
        for (right, b) in MATRIX {
            let spellings = [
                format!("if({a} is null, {b}, {a})"),
                format!("case when {a} is null then {b} else {a} end"),
            ];
            let case = format!("case-over-if: {left}, {right}");
            compare(
                &warehouse,
                Compare::TypeAndValue,
                case,
                &spellings,
                &mut found,
            );
        }
    }
    let _ = warehouse.close();
    let cases: Vec<&String> = found.keys().collect();
    assert_eq!(
        cases,
        [
            "case-over-if: decimal, integer",
            "case-over-if: integer, decimal"
        ],
        "{}",
        describe_found(&found)
    );
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn the_cast_operator_binds_tighter_than_plus() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    let spellings = [
        "(1 + 2 :> char)".to_string(),
        "(1 + (2 :> char))".to_string(),
    ];
    compare(
        &warehouse,
        Compare::TypeAndValue,
        "binds tighter".to_string(),
        &spellings,
        &mut found,
    );
    assert!(found.is_empty(), "{}", describe_found(&found));
    let spellings = [
        "(1 + 2 :> char)".to_string(),
        "((1 + 2) :> char)".to_string(),
    ];
    compare(
        &warehouse,
        Compare::TypeAndValue,
        "binds looser".to_string(),
        &spellings,
        &mut found,
    );
    assert_eq!(found.len(), 1);
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn join_and_inner_join_return_the_same_and_so_does_an_alias_with_as() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    let from = "(select 1 as a, 'x' as c) t";
    let other = "(select 1 as b) u";
    let spellings = [
        format!("(select count(*) from {from} join {other} on t.a = u.b)"),
        format!("(select count(*) from {from} inner join {other} on t.a = u.b)"),
    ];
    compare(
        &warehouse,
        Compare::TypeAndValue,
        "join".to_string(),
        &spellings,
        &mut found,
    );
    let spellings = [
        "(select t.a from (select 1 as a) t)".to_string(),
        "(select t.a from (select 1 as a) as t)".to_string(),
    ];
    compare(
        &warehouse,
        Compare::TypeAndValue,
        "table alias".to_string(),
        &spellings,
        &mut found,
    );
    // A column alias names the column as the one with `as` does.
    let spellings = [
        "(select t.x from (select 1 x) t)".to_string(),
        "(select t.x from (select 1 as x) t)".to_string(),
    ];
    compare(
        &warehouse,
        Compare::TypeAndValue,
        "column alias".to_string(),
        &spellings,
        &mut found,
    );
    let _ = warehouse.close();
    assert!(found.is_empty(), "{}", describe_found(&found));
}
