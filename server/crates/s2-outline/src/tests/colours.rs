use super::*;

const BUILTINS: &[&str] = &["row_number", "max", "count", "sum", "coalesce", "date"];

/// Names the server would find, at their golden places.
type GivenNames<'n> = &'n [(&'n str, NameKind, NameRole)];

fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name)
}

fn is_project_macro(name: &str) -> bool {
    name == "import_chunked"
}

/// Colours as the server would gather them: Jinja first, then the names it found, then
/// the calls of the SQL around the tags.
fn gather_all(template: &str, names: &[(&str, NameKind, NameRole)]) -> Vec<Colour> {
    let mut colours = gather_jinja_colours(template, &is_project_macro);
    colours.extend(names.iter().map(|(at, kind, role)| {
        let (kind, marks) = colour_of_name(*kind, *role);
        Colour {
            at: span_at(template, at),
            kind,
            marks,
        }
    }));
    colours.extend(gather_call_colours(&blank_jinja(template), &is_builtin));
    colours
}

/// Decoded back to absolute `line:column-line:column  kind  marks`, 1-based.
fn describe_encoded(encoded: &[u32]) -> Vec<(u32, String)> {
    let mut line = 0;
    let mut start = 0;
    encoded
        .chunks(5)
        .map(|token| {
            if token[0] > 0 {
                start = 0;
            }
            line += token[0];
            start += token[1];
            let marks: Vec<&str> = TOKEN_MARKS
                .iter()
                .enumerate()
                .filter(|(bit, _)| token[4] & (1 << bit) != 0)
                .map(|(_, mark)| *mark)
                .collect();
            let described = format!(
                "{}:{}-{}:{} {} {}",
                line + 1,
                start + 1,
                line + 1,
                start + token[2] + 1,
                TOKEN_KINDS[token[3] as usize],
                marks.join(" ")
            );
            (line + 1, described.trim_end().to_string())
        })
        .collect()
}

fn describe_lines(template: &str, colours: &[Colour], lines: &[u32]) -> Vec<String> {
    describe_encoded(&encode_colours(colours, &SqlText::new(template)))
        .into_iter()
        .filter(|(line, _)| lines.contains(line))
        .map(|(_, described)| described)
        .collect()
}

#[test]
fn every_name_gets_the_kind_of_the_golden() {
    use NameKind::*;
    use NameRole::*;
    let blocks = golden_blocks("colours");
    let customer_orders = customer_orders();
    let customer_orders_names = [
        ("1:6-1:15", Cte, Defined),
        ("22:9-22:18", Cte, Used),
        ("22:19-22:36", Column, Used),
        ("31:14-31:24", ColumnAlias, Defined),
        ("45:19-45:29", Column, Used),
        ("45:39-45:47", Column, Used),
        ("45:56-45:69", ColumnAlias, Defined),
    ];
    let dim_customer = read_fixture("lint_vault/models/marts/dim_customer.sql");
    let dim_customer_names = [("6:35-6:44", TableAlias, Defined)];
    let cases: [(&str, GivenNames, &[u32]); 7] = [
        (&customer_orders, &customer_orders_names, &[1]),
        (&customer_orders, &customer_orders_names, &[2]),
        (&customer_orders, &customer_orders_names, &[3]),
        (&customer_orders, &customer_orders_names, &[22]),
        (&customer_orders, &customer_orders_names, &[28, 31]),
        (&customer_orders, &customer_orders_names, &[45]),
        (&dim_customer, &dim_customer_names, &[6]),
    ];
    for (index, (template, names, lines)) in cases.iter().enumerate() {
        let colours = gather_all(template, names);
        assert_eq!(
            describe_lines(template, &colours, lines),
            squeeze(&blocks[index + 1]),
            "lines {lines:?}"
        );
    }
}

#[test]
fn a_keyword_named_column_is_a_property() {
    let sql = "select date, key, value, status, date(created_at) from t";
    assert_eq!(
        colour_of_name(NameKind::Column, NameRole::Used),
        (TokenKind::Property, Marks::NONE)
    );
    let calls = gather_call_colours(sql, &is_builtin);
    let words: Vec<&str> = calls
        .iter()
        .map(|colour| &sql[colour.at.start..colour.at.end])
        .collect();
    assert_eq!(words, ["date"]);
    assert_eq!(calls[0].at.start, sql.find("date(").unwrap());
}

#[test]
fn the_table_of_names_is_the_goldens() {
    use NameKind::*;
    use NameRole::*;
    let cases = [
        (Cte, Defined, TokenKind::Class, Marks::DECLARATION),
        (TableAlias, Defined, TokenKind::Class, Marks::DECLARATION),
        (Cte, Used, TokenKind::Class, Marks::NONE),
        (Relation, Used, TokenKind::Class, Marks::NONE),
        (TableAlias, Used, TokenKind::Class, Marks::NONE),
        (Column, Used, TokenKind::Property, Marks::NONE),
        (
            ColumnAlias,
            Defined,
            TokenKind::Property,
            Marks::DECLARATION,
        ),
        (ColumnAlias, Used, TokenKind::Property, Marks::NONE),
    ];
    for (kind, role, token_kind, marks) in cases {
        assert_eq!(
            colour_of_name(kind, role),
            (token_kind, marks),
            "{kind:?} {role:?}"
        );
    }
}

#[test]
fn a_string_in_a_jinja_tag_has_no_kind() {
    let template = "{{ chunk_where('hub_customer_hkey') }} {{ var('start', '2020') }}\n\
                    {% set label = 'orders' %}{{ config(alias='x') }}";
    let colours = gather_jinja_colours(template, &is_project_macro);
    for string in ["hub_customer_hkey", "start", "2020", "orders", "'x'"] {
        let at = template.find(string).unwrap();
        assert!(
            colours
                .iter()
                .all(|colour| colour.at.end <= at
                    || colour.at.start >= at + string.len()),
            "{string} got {colours:?}"
        );
    }
}

#[test]
fn jinja_variables_parameters_and_calls_get_their_kinds() {
    let template = "{% set cols = ['a'] %}{% for col in cols %}{{ col.name.upper() }}{% endfor %}\n\
                    {{ config(materialized='table') }}{{ this }}{{ adapter.dispatch('x')() }}{{ unknown }}";
    let colours = gather_jinja_colours(template, &is_project_macro);
    let described: Vec<String> = colours
        .iter()
        .map(|colour| {
            format!(
                "{} {:?} {}",
                &template[colour.at.start..colour.at.end],
                colour.kind,
                colour.marks.bits()
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            "cols Variable 1",
            "col Variable 1",
            "cols Variable 0",
            "col Variable 0",
            "config Macro 2",
            "materialized Parameter 0",
            "this Variable 0",
            "adapter Variable 0",
            "dispatch Macro 2",
        ]
    );
}

#[test]
fn a_macro_of_the_project_has_no_library_mark() {
    let template =
        "{{ import_chunked('customers', 'hub_customer_hkey') }} {{ ref('x') }}";
    let colours = gather_jinja_colours(template, &is_project_macro);
    assert_eq!(colours[0].kind, TokenKind::Macro);
    assert_eq!(colours[0].marks, Marks::NONE);
    assert_eq!(
        &template[colours[0].at.start..colours[0].at.end],
        "import_chunked"
    );
    let reference = colours
        .iter()
        .find(|colour| &template[colour.at.start..colour.at.end] == "ref");
    assert_eq!(reference.unwrap().marks, Marks::DEFAULT_LIBRARY);
}

#[test]
fn a_function_is_coloured_in_sql_that_does_not_parse() {
    let sql = "select coalesce(a, 'x' from t where my_udf(b) >";
    let colours = gather_call_colours(sql, &is_builtin);
    let found: Vec<(&str, Marks)> = colours
        .iter()
        .map(|colour| (&sql[colour.at.start..colour.at.end], colour.marks))
        .collect();
    assert_eq!(
        found,
        [
            ("coalesce", Marks::DEFAULT_LIBRARY),
            ("my_udf", Marks::NONE)
        ]
    );
    assert!(
        colours
            .iter()
            .all(|colour| colour.kind == TokenKind::Function)
    );
}

#[test]
fn in_and_values_are_no_functions() {
    let sqls = [
        "select * from t where a in (1, 2) and not exists (select 1) union all (select 2)",
        "insert into t (a, b) values (1, 2)",
        "with x (a) as (select 1), y as (select 2) select * from x join y using (a) join z on (true)",
        "select count(*) over (partition by a) from t option (materialize = off)",
    ];
    for sql in sqls {
        let functions: Vec<&str> = gather_call_colours(sql, &is_builtin)
            .iter()
            .filter(|colour| colour.kind == TokenKind::Function)
            .map(|colour| &sql[colour.at.start..colour.at.end])
            .collect();
        let expected: &[&str] = match sql.contains("count") {
            true => &["count"],
            false => &[],
        };
        assert_eq!(functions, expected, "{sql}");
    }
}

#[test]
fn a_type_in_a_cast_is_a_type() {
    let sql =
        "select cast(a as decimal(10, 2)), b :> bigint unsigned, c !:> date, d from t";
    let found: Vec<(&str, TokenKind)> = gather_call_colours(sql, &is_builtin)
        .iter()
        .map(|colour| (&sql[colour.at.start..colour.at.end], colour.kind))
        .collect();
    assert_eq!(
        found,
        [
            ("cast", TokenKind::Function),
            ("decimal", TokenKind::Type),
            ("bigint", TokenKind::Type),
            ("unsigned", TokenKind::Type),
            ("date", TokenKind::Type),
        ]
    );
}

#[test]
fn colours_encode_relative_and_in_utf16() {
    let sql = "select '😀é', f(x), g(y)\nfrom h(z)";
    let colours = gather_call_colours(sql, &is_builtin);
    let encoded = encode_colours(&colours, &SqlText::new(sql));
    // `'😀é'` is 4 UTF-16 units inside 2 quotes: f starts at unit 14.
    assert_eq!(encoded, [0, 14, 1, 2, 0, 0, 6, 1, 2, 0, 1, 5, 1, 2, 0]);
}

#[test]
fn a_colour_over_two_lines_is_split() {
    let text = "ab\r\ncd\nef";
    let colour = Colour {
        at: TextSpan::new(1, 6),
        kind: TokenKind::Variable,
        marks: Marks::NONE,
    };
    let encoded = encode_colours(&[colour], &SqlText::new(text));
    assert_eq!(encoded, [0, 1, 1, 4, 0, 1, 0, 2, 4, 0]);
}

#[test]
fn of_two_overlapping_colours_the_one_given_first_wins() {
    let text = "select customers.amount";
    let first = Colour {
        at: TextSpan::new(7, 16),
        kind: TokenKind::Class,
        marks: Marks::NONE,
    };
    let second = Colour {
        at: TextSpan::new(7, 23),
        kind: TokenKind::Property,
        marks: Marks::NONE,
    };
    let third = Colour {
        at: TextSpan::new(17, 23),
        kind: TokenKind::Property,
        marks: Marks::NONE,
    };
    let encoded = encode_colours(&[third, first, second], &SqlText::new(text));
    assert_eq!(encoded, [0, 7, 9, 0, 0, 0, 10, 6, 1, 0]);
}
