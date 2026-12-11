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
    Channel, ConnectionDetails, ConversionLevel, QueryLimits, SessionSetup,
    SettingValue, Warehouse, WarehouseError, prepare_read_only_statement,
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
    /// The engine refuses; its error number is in the first words of why.
    Refused(String),
    /// The engine answers and the driver cannot read the value (a date such as
    /// `2010-00-00`): its type from the plain expression, and its value asked as text.
    Unreadable { kind: String, text: String },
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

/// The Arrow type and the driver's `sql.*` facts of a column.
fn describe_kind(field: &arrow::datatypes::Field) -> String {
    let mut facts: Vec<String> = field
        .metadata()
        .iter()
        .filter(|(key, _)| key.starts_with("sql.") && *key != "sql.column_name")
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    facts.sort();
    format!("{} {}", field.data_type(), facts.join(" "))
}

/// A driver that fails to read an answer says no engine error number (`code` 0).
fn is_unreadable(error: &WarehouseError) -> bool {
    matches!(error, WarehouseError::Rejected { code: 0, .. })
}

fn ask(warehouse: &AdbcWarehouse, expression: &str) -> Answer {
    let sql = format!("select {expression} as v");
    let statement = match prepare_read_only_statement(&sql) {
        Ok(statement) => statement,
        Err(error) => {
            let reason = format!("not read by dbt S2: {error:?}");
            return Answer::Refused(reason.chars().take(70).collect());
        }
    };
    let limits = QueryLimits::preview().max_rows(2);
    let result = match warehouse.query(&statement, Channel::Interactive, &limits) {
        Ok(result) => result,
        Err(error) if is_unreadable(&error) => {
            return ask_as_text(warehouse, expression, &statement);
        }
        Err(error) => {
            return Answer::Refused(error.to_string().chars().take(70).collect());
        }
    };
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
        kind: describe_kind(result.schema.field(0)),
        value,
    }
}

/// The type from the plain expression, as the driver describes it, and the value
/// as the text `concat` makes of it.
fn ask_as_text(
    warehouse: &AdbcWarehouse,
    expression: &str,
    plain: &s2_warehouse::ReadOnlySql,
) -> Answer {
    let kind = match warehouse.describe(plain, Channel::Interactive) {
        Ok(shape) => describe_kind(shape.schema.field(0)),
        Err(error) => format!("not described: {error}"),
    };
    let as_text = format!("select concat('', {expression}) as v");
    let text = prepare_read_only_statement(&as_text)
        .ok()
        .and_then(|statement| {
            let limits = QueryLimits::preview().max_rows(2);
            warehouse
                .query(&statement, Channel::Interactive, &limits)
                .ok()
        })
        .and_then(|result| {
            let batch = result.batches.into_iter().find(|b| b.num_rows() > 0)?;
            let options = FormatOptions::default();
            let formatter = ArrayFormatter::try_new(batch.column(0), &options).ok()?;
            Some(formatter.value(0).to_string())
        })
        .unwrap_or_else(|| "(not read as text either)".to_string());
    Answer::Unreadable { kind, text }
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

/// Values that a text, a number or a date cast has to treat with care, besides the matrix
/// and `ODD_VALUES`: a text too long for a small `char`, a text of 2^63 or more, a negative
/// number, a number with no room in an integer, a text of accents.
const MORE_ODD_VALUES: [&str; 14] = [
    "'abcdefghijklmnop'",
    "'  padded  '",
    "123456789012345678901234567890",
    "'-5'",
    "-5",
    "'18446744073709551616'",
    "9223372036854775807",
    "'9223372036854775808'",
    "'abc'",
    "'1e3'",
    "'0x1F'",
    "1.9",
    "-1.9",
    "'\u{e9}t\u{e9}'",
];

/// Operand types besides the matrix, for what `cast(x as char(n))` is asked of.
const MORE_TYPES: [(&str, &str); 12] = [
    ("tinyint", "(1 :> tinyint)"),
    ("smallint", "(300 :> smallint)"),
    ("int", "(70000 :> int)"),
    (
        "bigint unsigned",
        "(18446744073709551615 :> bigint unsigned)",
    ),
    ("decimal(30,10)", "(1.5 :> decimal(30,10))"),
    ("float", "(1.1 :> float)"),
    ("year", "(2024 :> year)"),
    ("text", "('abc' :> text)"),
    ("longtext", "('abc' :> longtext)"),
    ("blob", "('abc' :> blob)"),
    ("json", "('{\"a\": 1}' :> json)"),
    (
        "datetime(6) fraction",
        "('2024-01-02 03:04:05.5' :> datetime(6))",
    ),
];

/// Every value the casts are asked about, with the name the report gives it.
fn cast_values() -> Vec<(String, String)> {
    let mut values: Vec<(String, String)> = MATRIX
        .iter()
        .chain(MORE_TYPES.iter())
        .map(|(kind, value)| (kind.to_string(), value.to_string()))
        .collect();
    for odd in ODD_VALUES.iter().chain(MORE_ODD_VALUES.iter()) {
        values.push((odd.to_string(), odd.to_string()));
    }
    values
}

/// The values for which `cast(value as target)` and `(value :> partner)` answer alike or
/// not, as the cases of `Disagreements`, and how many of them were answered with a value.
fn compare_cast_with_operator(
    warehouse: &AdbcWarehouse,
    target: &str,
    partner: &str,
) -> (Disagreements, usize) {
    let mut found = Disagreements::new();
    let mut returned = 0;
    for (kind, value) in cast_values() {
        let spellings = [
            format!("cast({value} as {target})"),
            format!("convert({value}, {target})"),
            format!("({value} :> {partner})"),
        ];
        if !ask(warehouse, &spellings[0]).is_refused() {
            returned += 1;
        }
        compare(
            warehouse,
            Compare::TypeAndValue,
            kind,
            &spellings,
            &mut found,
        );
    }
    (found, returned)
}

fn names_of(found: &Disagreements) -> Vec<&str> {
    found.keys().map(String::as_str).collect()
}

fn returns_type(answer: &Answer, database_type: &str) -> bool {
    let named = format!("sql.database_type_name={database_type}");
    matches!(answer, Answer::Returns { kind, .. }
        if kind.ends_with(&named) || kind.contains(&format!("{named} sql.")))
}

/// The conversion level of the local engine, which the tests below are about: how a
/// cast reads a value that is no date or time depends on it.
fn assert_local_level(warehouse: &AdbcWarehouse) {
    assert_eq!(
        warehouse.conversion_level(),
        Some(ConversionLevel::new(8, 0)),
        "these cases pin what the local engine does at conversion level 8.0"
    );
}

fn value_of(answer: &Answer) -> String {
    match answer {
        Answer::Returns { value, .. } => value.replace('T', " "),
        other => panic!("not a value: {other:?}"),
    }
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_convert_and_the_cast_operator_are_the_same_thing_for_date_datetime_and_time() {
    let warehouse = connect_live();
    assert_local_level(&warehouse);
    for target in ["date", "datetime", "datetime(6)", "time", "time(6)"] {
        let (found, returned) = compare_cast_with_operator(&warehouse, target, target);
        // At level 8.0 only a decimal that no date can hold differs: `cast` makes a date
        // that does not exist, which the driver cannot read, where `:>` is refused.
        let differs: &[&str] = match target.starts_with("time") {
            true => &[],
            false => &["99999999999.5"],
        };
        assert_eq!(
            names_of(&found),
            differs,
            "{target}:\n{}",
            describe_found(&found)
        );
        assert!(returned >= 3, "{target} answered {returned} values");
    }
    let spellings = ["cast(99999999999.5 as date)", "(99999999999.5 :> date)"];
    let cast = ask(&warehouse, spellings[0]);
    assert!(
        matches!(&cast, Answer::Unreadable { text, .. } if text == "2010-00-00"),
        "{cast:?}"
    );
    let operator = ask(&warehouse, spellings[1]);
    assert!(
        matches!(&operator, Answer::Refused(why) if why.contains("2827")),
        "{operator:?}"
    );
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn at_the_local_level_a_cast_rounds_a_number_with_a_fraction_before_it_reads_a_date_and_the_operator_cuts_it_off()
 {
    let warehouse = connect_live();
    assert_local_level(&warehouse);
    for (cast, operator, rounded, cut_off) in [
        (
            "cast((20240102.5 :> decimal(12,1)) as date)",
            "((20240102.5 :> decimal(12,1)) :> date)",
            "2024-01-03",
            "2024-01-02",
        ),
        (
            "cast((20240102030405.5 :> double) as datetime)",
            "((20240102030405.5 :> double) :> datetime)",
            "2024-01-02 03:04:06",
            "2024-01-02 03:04:05",
        ),
        (
            "cast((20240102030405.5 :> double) as datetime(6))",
            "((20240102030405.5 :> double) :> datetime(6))",
            "2024-01-02 03:04:06",
            "2024-01-02 03:04:05.500",
        ),
    ] {
        assert_eq!(value_of(&ask(&warehouse, cast)), rounded, "{cast}");
        assert_eq!(value_of(&ask(&warehouse, operator)), cut_off, "{operator}");
    }
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn at_the_local_level_a_bit_to_a_time_is_an_error_with_cast_and_a_time_with_the_operator()
 {
    let warehouse = connect_live();
    assert_local_level(&warehouse);
    for (target, value, time) in [
        ("time", 1, "00:00:01"),
        ("time", 12, "00:00:12"),
        ("time(6)", 12, "00:00:12"),
    ] {
        let cast = ask(
            &warehouse,
            &format!("cast(({value} :> bit(8)) as {target})"),
        );
        assert!(
            matches!(&cast, Answer::Refused(why) if why.contains("2827")),
            "{target} {value}: {cast:?}"
        );
        let operator = ask(&warehouse, &format!("(({value} :> bit(8)) :> {target})"));
        assert_eq!(value_of(&operator), time, "{target} {value}");
    }
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn at_the_local_level_the_types_of_the_list_answer_alike_for_a_date_a_datetime_and_a_time()
 {
    let warehouse = connect_live();
    assert_local_level(&warehouse);
    let texts = [
        "'2024-01-02'",
        "'2024-01-02 03:04:05.5'",
        "'03:04:05'",
        "'abc'",
    ];
    let numbers = ["1", "12", "20240102", "20240102030405", "30405"];
    let list: [(&str, &[&str]); 21] = [
        ("char(32)", &texts),
        ("varchar(64)", &texts),
        ("text", &texts),
        ("longtext", &texts),
        ("binary(32)", &texts),
        ("varbinary(32)", &texts),
        ("blob", &texts),
        ("tinyint", &numbers),
        ("smallint", &numbers),
        ("int", &numbers),
        ("bigint", &numbers),
        ("bigint unsigned", &numbers),
        ("decimal(14,0)", &numbers),
        ("year", &["'2024'", "'1999'"]),
        ("date", &["'2024-01-02'"]),
        ("datetime", &["'2024-01-02 03:04:05'"]),
        ("timestamp", &["'2024-01-02 03:04:05'"]),
        ("timestamp(6)", &["'2024-01-02 03:04:05.123456'"]),
        ("time", &["'03:04:05'", "'838:59:59'"]),
        ("time(6)", &["'03:04:05.123456'"]),
        ("json", &["'\"2024-01-02\"'", "'12'"]),
    ];
    let mut found = Disagreements::new();
    let mut returned = 0;
    for (kind, values) in list {
        for value in values {
            let operand = format!("({value} :> {kind})");
            for target in ["date", "datetime", "datetime(6)", "time", "time(6)"] {
                let spellings = [
                    format!("cast({operand} as {target})"),
                    format!("convert({operand}, {target})"),
                    format!("({operand} :> {target})"),
                ];
                if !ask(&warehouse, &spellings[0]).is_refused() {
                    returned += 1;
                }
                let case = format!("{kind} {value} to {target}");
                compare(
                    &warehouse,
                    Compare::TypeAndValue,
                    case,
                    &spellings,
                    &mut found,
                );
            }
        }
    }
    let _ = warehouse.close();
    assert!(found.is_empty(), "{}", describe_found(&found));
    assert!(returned >= 60, "only {returned} values were answered");
}

/// The cases of `compare_cast_with_operator` with a floating-point operand: a `double`
/// or a `float`, whatever the name says.
fn is_floating(case: &str) -> bool {
    case == "double" || case == "float"
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_as_char_n_and_the_cast_operator_to_varchar_n_are_the_same_thing_for_every_operand_but_a_float()
 {
    let warehouse = connect_live();
    for n in ["0", "1", "5", "10", "255", "256", "4000", "8191", "8192"] {
        let (found, returned) = compare_cast_with_operator(
            &warehouse,
            &format!("char({n})"),
            &format!("varchar({n})"),
        );
        let others: Vec<&str> = names_of(&found)
            .into_iter()
            .filter(|case| !is_floating(case))
            .collect();
        assert!(
            others.is_empty(),
            "char({n}): {others:?}\n{}",
            describe_found(&found)
        );
        assert!(returned > 30, "char({n}) answered {returned} values");
    }
    // The type is a varchar for both, and the operator to a char is another thing.
    assert!(returns_type(
        &ask(&warehouse, "cast(1 as char(10))"),
        "VARCHAR"
    ));
    assert!(returns_type(
        &ask(&warehouse, "(1 :> varchar(10))"),
        "VARCHAR"
    ));
    assert!(returns_type(&ask(&warehouse, "(1 :> char(10))"), "CHAR"));
    // A text too long for the type is cut to it by both.
    for spelling in [
        "cast('abcdefghijklmnop' as char(5))",
        "('abcdefghijklmnop' :> varchar(5))",
    ] {
        let Answer::Returns { value, .. } = ask(&warehouse, spelling) else {
            panic!("{spelling} was refused");
        };
        assert_eq!(value, "abcde", "{spelling}");
    }
    let (found, _) = compare_cast_with_operator(&warehouse, "char(10)", "char(10)");
    assert_eq!(
        found.len(),
        cast_values().len(),
        "`:> char(10)` is another thing"
    );
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_as_char_n_and_the_cast_operator_to_varchar_n_differ_for_a_float_or_a_double_operand()
 {
    let warehouse = connect_live();
    // A float is written from its single-precision value by `cast` and from the double
    // it is widened to by the operator, whatever the length.
    assert_eq!(
        ask(&warehouse, "cast((1.1 :> float) as char(30))"),
        Answer::Returns {
            kind: "Utf8 sql.database_type_name=VARCHAR".to_string(),
            value: "1.1".to_string()
        }
    );
    assert_eq!(
        ask(&warehouse, "((1.1 :> float) :> varchar(30))"),
        Answer::Returns {
            kind: "Utf8 sql.database_type_name=VARCHAR".to_string(),
            value: "1.100000023841858".to_string()
        }
    );
    // A double longer than the length: `cast` cuts the text, the operator rounds the number.
    assert_eq!(
        ask(&warehouse, "cast((123456.789 :> double) as char(7))"),
        Answer::Returns {
            kind: "Utf8 sql.database_type_name=VARCHAR".to_string(),
            value: "123456.".to_string()
        }
    );
    assert_eq!(
        ask(&warehouse, "((123456.789 :> double) :> varchar(7))"),
        Answer::Returns {
            kind: "Utf8 sql.database_type_name=VARCHAR".to_string(),
            value: "123457".to_string()
        }
    );
    // The two agree for a double that fits.
    let (found, _) = compare_cast_with_operator(&warehouse, "char(40)", "varchar(40)");
    assert_eq!(names_of(&found), ["float"], "{}", describe_found(&found));
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_refuses_a_char_above_8192_and_the_operator_takes_a_varchar_up_to_21844() {
    let warehouse = connect_live();
    for n in ["8193", "10000", "21844"] {
        assert!(
            ask(&warehouse, &format!("cast('x' as char({n}))")).is_refused(),
            "char({n})"
        );
        assert!(
            !ask(&warehouse, &format!("('x' :> varchar({n}))")).is_refused(),
            "varchar({n})"
        );
    }
    assert!(ask(&warehouse, "('x' :> varchar(21846))").is_refused());
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_as_char_without_a_length_returns_a_longtext_for_a_text_and_no_type_after_the_operator_does()
 {
    let warehouse = connect_live();
    assert!(returns_type(
        &ask(&warehouse, "cast('abc' as char)"),
        "LONGTEXT"
    ));
    assert!(returns_type(
        &ask(&warehouse, "cast(12 as char)"),
        "VARCHAR"
    ));
    for partner in [
        "char",
        "char(1)",
        "varchar(255)",
        "varchar(8192)",
        "text",
        "longtext",
    ] {
        let (found, _) = compare_cast_with_operator(&warehouse, "char", partner);
        assert!(
            !found.is_empty(),
            "`:> {partner}` is the same thing as `cast(… as char)`"
        );
    }
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_as_binary_n_pads_to_n_bytes_and_no_type_after_the_operator_does_the_same() {
    let warehouse = connect_live();
    let Answer::Returns { kind, value } = ask(&warehouse, "cast('abc' as binary(5))")
    else {
        panic!("refused");
    };
    assert!(kind.ends_with("VARBINARY"), "{kind}");
    assert_eq!(value, "6162630000");
    assert_eq!(
        ask(&warehouse, "('abc' :> varbinary(5))"),
        Answer::Returns {
            kind: "Binary sql.database_type_name=VARBINARY".to_string(),
            value: "616263".to_string()
        }
    );
    assert!(returns_type(
        &ask(&warehouse, "('abc' :> binary(5))"),
        "BINARY"
    ));
    for partner in ["varbinary(5)", "binary(5)"] {
        let (found, _) = compare_cast_with_operator(&warehouse, "binary(5)", partner);
        assert!(!found.is_empty(), "`:> {partner}` is the same thing");
    }
    // Without a length: a longblob, and the operator's binary is one byte.
    assert!(returns_type(
        &ask(&warehouse, "cast('abc' as binary)"),
        "LONGBLOB"
    ));
    assert_eq!(
        ask(&warehouse, "('abc' :> binary)"),
        Answer::Returns {
            kind: "Binary sql.database_type_name=BINARY".to_string(),
            value: "61".to_string()
        }
    );
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_as_signed_and_unsigned_differ_from_bigint_for_a_value_that_does_not_fit() {
    let warehouse = connect_live();
    for target in ["signed", "signed integer"] {
        let (found, _) = compare_cast_with_operator(&warehouse, target, "bigint");
        assert_eq!(
            names_of(&found),
            [
                "'18446744073709551616'",
                "'9223372036854775808'",
                "bigint unsigned"
            ],
            "{target}:\n{}",
            describe_found(&found)
        );
    }
    assert_eq!(
        ask(&warehouse, "cast('9223372036854775808' as signed)"),
        Answer::Returns {
            kind: "Int64 sql.database_type_name=BIGINT".to_string(),
            value: "-9223372036854775808".to_string()
        }
    );
    assert_eq!(
        ask(&warehouse, "('9223372036854775808' :> bigint)"),
        Answer::Returns {
            kind: "Int64 sql.database_type_name=BIGINT".to_string(),
            value: "9223372036854775807".to_string()
        }
    );
    for target in ["unsigned", "unsigned integer"] {
        let (found, _) =
            compare_cast_with_operator(&warehouse, target, "bigint unsigned");
        assert_eq!(
            names_of(&found),
            ["'-5'", "-5", "1e30"],
            "{target}:\n{}",
            describe_found(&found)
        );
    }
    assert_eq!(
        ask(&warehouse, "cast(-5 as unsigned)"),
        Answer::Returns {
            kind: "UInt64 sql.database_type_name=BIGINT UNSIGNED".to_string(),
            value: "18446744073709551611".to_string()
        }
    );
    // The operator has no word for them.
    for word in ["signed", "unsigned", "signed integer", "unsigned integer"] {
        assert!(
            ask(&warehouse, &format!("(1 :> {word})")).is_refused(),
            "{word}"
        );
    }
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_as_decimal_differs_from_the_operator_only_for_a_value_that_is_too_large() {
    let warehouse = connect_live();
    let too_large = [
        "'18446744073709551616'",
        "'9223372036854775808'",
        "'999999999999'",
        "123456789012345678901234567890",
        "1e30",
        "9223372036854775807",
        "99999999999.5",
        "bigint unsigned",
        "datetime",
        "datetime(6)",
        "datetime(6) fraction",
    ];
    for target in ["decimal(10,2)", "decimal(10)", "decimal", "dec(10,2)"] {
        let (found, _) = compare_cast_with_operator(&warehouse, target, target);
        let mut names = names_of(&found);
        names.sort_unstable();
        let mut wanted = too_large.to_vec();
        wanted.sort_unstable();
        assert_eq!(names, wanted, "{target}:\n{}", describe_found(&found));
        for answers in found.values() {
            assert!(!answers[0].1.is_refused(), "{answers:?}");
            assert!(answers[2].1.is_refused(), "{answers:?}");
        }
    }
    assert_eq!(
        ask(&warehouse, "cast(1e30 as decimal(10,2))"),
        Answer::Returns {
            kind: "Decimal64(10, 2) sql.database_type_name=DECIMAL sql.precision=10 sql.scale=2"
                .to_string(),
            value: "99999999.99".to_string()
        }
    );
    let _ = warehouse.close();
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn cast_refuses_every_other_type_that_the_operator_takes() {
    let warehouse = connect_live();
    for (target, database_type) in [
        ("double", "DOUBLE"),
        ("float", "FLOAT"),
        ("real", "DOUBLE"),
        ("json", "JSON"),
        ("int", "INT"),
        ("integer", "INT"),
        ("bigint", "BIGINT"),
        ("smallint", "SMALLINT"),
        ("tinyint", "TINYINT"),
        ("varchar(5)", "VARCHAR"),
        ("varbinary(5)", "VARBINARY"),
        ("text", "TEXT"),
        ("tinytext", "TINYTEXT"),
        ("mediumtext", "MEDIUMTEXT"),
        ("longtext", "LONGTEXT"),
        ("blob", "BLOB"),
        ("year", "YEAR"),
        ("bool", "TINYINT"),
        ("boolean", "TINYINT"),
        ("numeric(10,2)", "DECIMAL"),
        ("fixed(10,2)", "DECIMAL"),
    ] {
        assert!(
            ask(&warehouse, &format!("cast('12' as {target})")).is_refused(),
            "cast as {target}"
        );
        assert!(
            ask(&warehouse, &format!("convert('12', {target})")).is_refused(),
            "convert to {target}"
        );
        let operator = ask(&warehouse, &format!("('12' :> {target})"));
        assert!(
            returns_type(&operator, database_type),
            "{target}: {operator:?}"
        );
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

/// The kinds of `MATRIX` and `MORE_TYPES` that the precision of `if` and `case` tells apart.
fn is_decimal_kind(kind: &str) -> bool {
    kind.starts_with("decimal")
}

fn is_integer_kind(kind: &str) -> bool {
    ["integer", "tinyint", "smallint", "int", "bigint unsigned"].contains(&kind)
}

/// Over every pair of the 22 types: the pairs that differ are a decimal and an integer.
#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn if_and_case_differ_only_for_a_decimal_and_an_integer_over_every_pair_of_the_more_types()
 {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    let results: Vec<(&str, &str)> =
        MATRIX.iter().chain(MORE_TYPES.iter()).copied().collect();
    for (left, a) in &results {
        for (right, b) in &results {
            let spellings = [
                format!("if({a} is null, {b}, {a})"),
                format!("case when {a} is null then {b} else {a} end"),
            ];
            compare(
                &warehouse,
                Compare::TypeAndValue,
                format!("{left}|{right}"),
                &spellings,
                &mut found,
            );
        }
    }
    let _ = warehouse.close();
    let others: Vec<&String> = found
        .keys()
        .filter(|case| {
            let (left, right) = case.split_once('|').unwrap();
            let mixed = (is_decimal_kind(left) && is_integer_kind(right))
                || (is_integer_kind(left) && is_decimal_kind(right));
            !mixed
        })
        .collect();
    assert!(others.is_empty(), "{others:?}\n{}", describe_found(&found));
    assert!(found.contains_key("decimal|integer"));
}

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn decode_matches_null_with_null_where_case_does_not() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    for (value, search) in [("null", "null"), ("null", "'a'"), ("'a'", "null")] {
        let spellings = [
            format!("decode({value}, {search}, 'matched', 'other')"),
            format!("case {value} when {search} then 'matched' else 'other' end"),
        ];
        compare(
            &warehouse,
            Compare::TypeAndValue,
            format!("decode: {value}, {search}"),
            &spellings,
            &mut found,
        );
    }
    let _ = warehouse.close();
    assert_eq!(
        names_of(&found),
        ["decode: null, null"],
        "{}",
        describe_found(&found)
    );
    let answers = &found["decode: null, null"];
    assert!(
        matches!(&answers[0].1, Answer::Returns { value, .. } if value == "matched"),
        "{answers:?}"
    );
    assert!(
        matches!(&answers[1].1, Answer::Returns { value, .. } if value == "other"),
        "{answers:?}"
    );
}

/// `decode(x, s, r, d)` and `case x when s then r else d end`, for every pair of results
/// of the matrix, once matched and once not.
#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn decode_and_case_return_the_same_type_and_value_for_every_pair_of_results() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    let results: Vec<(&str, &str)> =
        MATRIX.iter().chain(MORE_TYPES.iter()).copied().collect();
    for (left, a) in &results {
        for (right, b) in &results {
            for value in ["1", "2"] {
                let spellings = [
                    format!("decode({value}, 1, {a}, {b})"),
                    format!("case {value} when 1 then {a} else {b} end"),
                ];
                let case = format!("decode {value}: {left}, {right}");
                compare(
                    &warehouse,
                    Compare::TypeAndValue,
                    case,
                    &spellings,
                    &mut found,
                );
            }
        }
    }
    let _ = warehouse.close();
    assert!(found.is_empty(), "{}", describe_found(&found));
}

/// The value compared with each search literal: does `decode` match where `=` does?
#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn decode_matches_a_literal_where_case_does_for_every_value_of_the_matrix() {
    let warehouse = connect_live();
    let mut found = Disagreements::new();
    let searches = [
        "'abc'",
        "'ABC'",
        "'abc  '",
        "1",
        "-5",
        "1.5",
        "'1'",
        "'1.5'",
        "1e0",
        "'2024-01-02'",
        "'2024-01-02 03:04:05'",
        "'03:04:05'",
        "''",
    ];
    for (kind, value) in cast_values() {
        for search in searches {
            let spellings = [
                format!("decode({value}, {search}, 'matched', 'other')"),
                format!("case {value} when {search} then 'matched' else 'other' end"),
            ];
            compare(
                &warehouse,
                Compare::TypeAndValue,
                format!("decode: {kind} against {search}"),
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

#[test]
#[ignore = "needs the local warehouse: server/scripts/fixture-warehouse.sh run"]
fn a_comma_and_a_cross_join_before_a_right_join_do_not_return_the_same_rows() {
    let warehouse = connect_live();
    // A comma groups after the joins of the tables behind it, `cross join` with them:
    // `a, b right join c` is `a x (b right join c)`, `a cross join b right join c` is
    // `(a x b) right join c`.
    let none = "(select k from (select 1 as k) t where 1 = 0) as a";
    let two = "(select 1 as k union all select 2 as k) as a";
    let b = "(select 1 as k) as b";
    let matched = "(select 1 as k) as c";
    let unmatched = "(select 2 as k) as c";
    let count = |a: &str, c: &str, between: &str, kind: &str| {
        let sql = format!(
            "(select count(*) from {a}{between}{b} {kind} join {c} on b.k = c.k)"
        );
        value_of(&ask(&warehouse, &sql))
    };
    for (a, c, comma, cross) in [(none, matched, "0", "1"), (two, unmatched, "2", "1")]
    {
        assert_eq!(count(a, c, ", ", "right"), comma, "{a}, {c}");
        assert_eq!(count(a, c, " cross join ", "right"), cross, "{a}, {c}");
    }
    // After the comma, `inner … on`, `left … on` and `cross` give the same rows either way.
    for (a, c) in [(none, matched), (two, unmatched), (two, matched)] {
        for kind in ["inner", "left"] {
            assert_eq!(
                count(a, c, ", ", kind),
                count(a, c, " cross join ", kind),
                "{a}, {kind} join {c}"
            );
        }
        let commas = format!("(select count(*) from {a}, {b} cross join {c})");
        let crosses =
            format!("(select count(*) from {a} cross join {b} cross join {c})");
        assert_eq!(
            value_of(&ask(&warehouse, &commas)),
            value_of(&ask(&warehouse, &crosses))
        );
    }
    let _ = warehouse.close();
}
