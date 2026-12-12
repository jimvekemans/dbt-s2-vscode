//! The patterns of a project's own rules: what compiles, where they match, what they
//! write, and the form in which a rewrite is proven.

use s2_sql::{TextSpan, parse_statements};

use crate::style::pattern::{
    CompiledPattern, PatternCompiler, PatternError, PatternMatch, ReplacementKind,
};
use crate::style::{CaptureGuard, Likeness, WordCase};

fn compile(matching: &str, replacing: &str) -> CompiledPattern {
    PatternCompiler::match_sql(matching)
        .replace_with(replacing)
        .compile()
        .unwrap_or_else(|error| panic!("`{matching}` -> `{replacing}`: {error}"))
}

fn matches_in(pattern: &CompiledPattern, sql: &str) -> Vec<PatternMatch> {
    pattern.find_matches(&parse_statements(sql))
}

fn slice(sql: &str, span: TextSpan) -> &str {
    &sql[span.start..span.end]
}

fn captured<'a>(sql: &'a str, found: &PatternMatch, name: &str) -> &'a str {
    let (_, span) = found
        .captures
        .iter()
        .find(|(captured, _)| captured == name)
        .unwrap_or_else(|| panic!("no capture {name}"));
    slice(sql, *span)
}

fn spans(pattern: &CompiledPattern, sql: &str) -> Vec<String> {
    matches_in(pattern, sql)
        .iter()
        .map(|found| slice(sql, found.span).to_string())
        .collect()
}

fn error_of(
    matching: &str,
    replacing: Option<&str>,
    guards: &[(&str, CaptureGuard)],
) -> PatternError {
    let mut builder = PatternCompiler::match_sql(matching);
    if let Some(replacing) = replacing {
        builder = builder.replace_with(replacing);
    }
    for (variable, guard) in guards {
        builder = builder.guard(variable, *guard);
    }
    builder.compile().expect_err(matching)
}

#[test]
fn pattern_compiler_parses_single_capture_and_matches_expression_with_exact_span() {
    let pattern = compile("date_trunc('day', $x)", "date($x)");
    assert_eq!(pattern.replacement_kind(), Some(ReplacementKind::Sql));
    let sql = "select DATE_TRUNC('day', o.created_at) as d,\n  date_trunc('month', o.created_at) as m\nfrom t as o";
    let found = matches_in(&pattern, sql);
    assert_eq!(found.len(), 1);
    assert_eq!(slice(sql, found[0].span), "DATE_TRUNC('day', o.created_at)");
    assert_eq!(captured(sql, &found[0], "x"), "o.created_at");
    // A match inside another match is found too, outermost first.
    let nested = "select date_trunc('day', date_trunc('day', a))";
    let found = matches_in(&pattern, nested);
    let texts: Vec<&str> = found
        .iter()
        .map(|found| slice(nested, found.span))
        .collect();
    assert_eq!(
        texts,
        [
            "date_trunc('day', date_trunc('day', a))",
            "date_trunc('day', a)"
        ]
    );
    assert_eq!(captured(nested, &found[0], "x"), "date_trunc('day', a)");
}

#[test]
fn pattern_compiler_requires_repeated_variable_to_match_structurally_equal_subtrees() {
    let pattern = compile("$x - $x", "0");
    let sql =
        "select a - a, a - b, (a) - A, f(1) - f(1), f(1) - f(2), a.b - a.b from t";
    assert_eq!(
        spans(&pattern, sql),
        ["a - a", "(a) - A", "f(1) - f(1)", "a.b - a.b"]
    );
}

#[test]
fn pattern_compiler_matches_variadic_arguments_of_zero_one_and_many_items() {
    let pattern = compile("coalesce($first, $...rest)", "ifnull($first, $...rest)");
    let sql = "select coalesce(a), coalesce(a, b), coalesce(a, b, f(c, d)), nvl(a, b)";
    let found = matches_in(&pattern, sql);
    assert_eq!(found.len(), 3);
    assert_eq!(captured(sql, &found[0], "first"), "a");
    assert_eq!(captured(sql, &found[0], "rest"), "");
    assert_eq!(captured(sql, &found[1], "rest"), "b");
    assert_eq!(captured(sql, &found[2], "rest"), "b, f(c, d)");
    assert_eq!(slice(sql, found[2].span), "coalesce(a, b, f(c, d))");
    // A call with fewer arguments than the fixed ones does not match.
    assert!(matches_in(&pattern, "select coalesce()").is_empty());
}

#[test]
fn pattern_compiler_honors_literal_identifier_and_not_literal_guards() {
    let with = |guard: CaptureGuard| {
        PatternCompiler::match_sql("ifnull($x, $d)")
            .replace_with("coalesce($x, $d)")
            .guard("d", guard)
            .compile()
            .expect("compiles")
    };
    let sql = "select ifnull(a, 0), ifnull(a, null), ifnull(a, b), ifnull(a, t.b), ifnull(a, -1), ifnull(a, b + 1)";
    let defaults = |guard| spans(&with(guard), sql);
    assert_eq!(
        defaults(CaptureGuard::Literal),
        ["ifnull(a, 0)", "ifnull(a, null)", "ifnull(a, -1)"]
    );
    assert_eq!(
        defaults(CaptureGuard::NonNullLiteral),
        ["ifnull(a, 0)", "ifnull(a, -1)"]
    );
    assert_eq!(
        defaults(CaptureGuard::Identifier),
        ["ifnull(a, b)", "ifnull(a, t.b)"]
    );
    assert_eq!(
        defaults(CaptureGuard::NotLiteral),
        ["ifnull(a, b)", "ifnull(a, t.b)", "ifnull(a, b + 1)"]
    );
}

#[test]
fn pattern_compiler_ignores_dollar_signs_inside_string_literals_and_comments() {
    let pattern = compile("concat('$x', $y) /* $z is no variable */", "$y");
    let sql = "select concat('$x', a), concat('b', a)";
    assert_eq!(spans(&pattern, sql), ["concat('$x', a)"]);
    assert_eq!(
        error_of("f($y)", Some("g($z)"), &[]),
        PatternError::UnboundVariable { name: "z".into() }
    );
    // A quoted name and a line comment hide a `$` too.
    let pattern = compile("`$col` + $y -- $nothing\n", "$y");
    assert_eq!(
        spans(&pattern, "select `$col` + 1, `col` + 1"),
        ["`$col` + 1"]
    );
    // `a$b` is one name.
    let pattern = compile("a$b + $y", "$y");
    assert_eq!(spans(&pattern, "select a$b + 2"), ["a$b + 2"]);
}

#[test]
fn pattern_compiler_rejects_invalid_sql_unbound_variables_and_bad_variadic_placement() {
    assert_eq!(error_of("", None, &[]), PatternError::Empty);
    assert_eq!(error_of("  \n", None, &[]), PatternError::Empty);
    assert!(matches!(
        error_of("f($x", None, &[]),
        PatternError::NotSql { .. }
    ));
    assert!(matches!(
        error_of("select $x from t", None, &[]),
        PatternError::NotSql { .. }
    ));
    assert!(matches!(
        error_of("f({{ x }})", None, &[]),
        PatternError::NotSql { .. }
    ));
    let named = |name: &str| PatternError::UnboundVariable { name: name.into() };
    assert_eq!(error_of("f($x)", Some("g($y)"), &[]), named("y"));
    assert_eq!(error_of("f($_)", Some("g($_)"), &[]), named("_"));
    let misplaced = |name: &str| PatternError::MisplacedVariadic { name: name.into() };
    assert_eq!(error_of("f($...a, $b)", None, &[]), misplaced("a"));
    assert_eq!(error_of("$...a + 1", None, &[]), misplaced("a"));
    assert_eq!(error_of("f($...a, $...a)", None, &[]), misplaced("a"));
    assert_eq!(error_of("f($a, $...a)", None, &[]), misplaced("a"));
    assert_eq!(error_of("f($...a)", Some("g($a)"), &[]), misplaced("a"));
    assert_eq!(error_of("f($a)", Some("g($...a)"), &[]), misplaced("a"));
    assert_eq!(error_of("f($a)", Some("$...a + 1"), &[]), misplaced("a"));
}

#[test]
fn pattern_compiler_rejects_self_matching_rewrite_to_prevent_infinite_loops() {
    for (matching, replacing) in [
        ("f($x)", "f($x)"),
        ("$x + 0", "g($x + 0)"),
        ("f($x)", "f(g($x))"),
        ("f($x, $...r)", "f($x, g($...r))"),
    ] {
        assert_eq!(
            error_of(matching, Some(replacing), &[]),
            PatternError::SelfMatching,
            "{matching} -> {replacing}"
        );
    }
    // A rewrite that shrinks what it matches ends.
    compile("f(f($x))", "f($x)");
    compile("date_trunc('day', $x)", "date($x)");
}

#[test]
fn pattern_renderer_preserves_original_template_text_inside_captures() {
    let pattern = compile("date_trunc('day', $x)", "date($x)");
    let sql = "select date_trunc('day', o.created_at) from t as o";
    let found = &matches_in(&pattern, sql)[0];
    let template_text = |span: TextSpan| {
        (slice(sql, span) == "o.created_at").then(|| "{{ var('c') }}".to_string())
    };
    assert_eq!(
        pattern.render_replacement(found, template_text, WordCase::Lower),
        Some("date({{ var('c') }})".to_string())
    );
    // The words of the replacement follow the file; the capture is not touched.
    assert_eq!(
        pattern.render_replacement(found, template_text, WordCase::Upper),
        Some("DATE({{ var('c') }})".to_string())
    );
    // A capture that cannot be read is no rewrite.
    assert_eq!(
        pattern.render_replacement(found, |_| None, WordCase::Lower),
        None
    );
}

#[test]
fn pattern_renderer_wraps_compound_capture_in_parentheses_when_precedence_requires_it()
{
    let pattern = compile("div($a, $b)", "$a / $b");
    let sql = "select div(x + y, z) as p, div(x, z) as q, 2 * div(a, b) as r, div(f(a), -b) as s";
    let render = |found: &PatternMatch| {
        pattern
            .render_replacement(
                found,
                |span| Some(slice(sql, span).to_string()),
                WordCase::Lower,
            )
            .expect("renders")
    };
    let found = matches_in(&pattern, sql);
    let written: Vec<String> = found.iter().map(render).collect();
    assert_eq!(
        written,
        [
            "(x + y) / z",
            "x / z",
            // The whole replacement is an operand of `*`.
            "(a / b)",
            "f(a) / (-b)"
        ]
    );
}

#[test]
fn pattern_renderer_instantiates_jinja_macro_replacement_and_rejects_block_tags() {
    let pattern = compile(
        "$num / nullif($den, 0)",
        "{{ safe_divide('$num', '$den') }}",
    );
    assert_eq!(
        pattern.replacement_kind(),
        Some(ReplacementKind::JinjaMacro)
    );
    let sql = "select o.a / nullif(o.b, 0) as ratio from t as o";
    let found = &matches_in(&pattern, sql)[0];
    assert_eq!(
        pattern.render_replacement(
            found,
            |span| Some(slice(sql, span).to_string()),
            WordCase::Upper
        ),
        Some("{{ safe_divide('o.a', 'o.b') }}".to_string())
    );
    assert_eq!(
        error_of("f($x)", Some("{% if x %}$x{% endif %}"), &[]),
        PatternError::JinjaBlock
    );
    assert_eq!(
        error_of("f($x)", Some("{# note #} $x"), &[]),
        PatternError::JinjaBlock
    );
    for bad in [
        "{{ $x }}",
        "{{ g($x) }} + 1",
        "{{ g($x) }} {{ h($x) }}",
        "{{ g($x) + 1 }}",
        "{{ g($x)(1) }}",
    ] {
        assert!(
            matches!(
                error_of("f($x)", Some(bad), &[]),
                PatternError::BadReplacement { .. }
            ),
            "{bad}"
        );
    }
    assert_eq!(
        error_of("f($x)", Some("{{ g($y) }}"), &[]),
        PatternError::UnboundVariable { name: "y".into() }
    );
}

#[test]
fn synthesized_house_form_proves_valid_custom_rewrite_and_rejects_tampered_edit() {
    let pattern = compile("date_trunc('day', $x)", "date($x)");
    let before = "select date_trunc('day', o.created_at) as d, o.id\nfrom t as o";
    let same = |after: &str| pattern.compare_in_house_form(before, after);
    // The rewrite, in the case of the file.
    assert_eq!(
        same("select date(o.created_at) as d, o.id\nfrom t as o"),
        Likeness::Same
    );
    assert_eq!(
        same("SELECT DATE(o.created_at) AS d, o.id\nFROM t AS o"),
        Likeness::Same
    );
    // Not the rewrite: another capture, another alias, a stray edit, nothing written.
    for tampered in [
        "select date(o.updated_at) as d, o.id\nfrom t as o",
        "select date(o.created_at) as e, o.id\nfrom t as o",
        "select date(o.created_at) as d, o.id + 1\nfrom t as o",
        "select date(o.created_at) as d, o.id\nfrom t as o where o.id > 1",
        "select date_trunc('month', o.created_at) as d, o.id\nfrom t as o",
    ] {
        assert_eq!(same(tampered), Likeness::Differs, "{tampered}");
    }
    assert_eq!(same("select date("), Likeness::Unreadable);
    // One place of two rewritten, and a place that was there before.
    let before = "select date_trunc('day', a), date_trunc('day', b), date(c)";
    assert_eq!(
        pattern.compare_in_house_form(
            before,
            "select date(a), date_trunc('day', b), date(c)"
        ),
        Likeness::Same
    );
    // Precedence: parentheses where they are needed make the same tree, none do not.
    let pattern = compile("div($a, $b)", "$a / $b");
    assert_eq!(
        pattern.compare_in_house_form("select div(x + y, z)", "select (x + y) / z"),
        Likeness::Same
    );
    assert_eq!(
        pattern.compare_in_house_form("select div(x + y, z)", "select x + y / z"),
        Likeness::Differs
    );
    // A rewrite that writes a macro has no tree to prove it by.
    let pattern = compile("f($x)", "{{ g('$x') }}");
    assert_eq!(
        pattern.compare_in_house_form("select f(a)", "select a"),
        Likeness::Differs
    );
}

#[test]
fn a_pattern_in_a_name_or_on_its_own_is_refused_and_a_guard_needs_its_variable() {
    assert_eq!(error_of("$x", None, &[]), PatternError::OnlyVariables);
    assert_eq!(error_of("($x)", None, &[]), PatternError::OnlyVariables);
    assert_eq!(
        error_of("t.$x = 1", None, &[]),
        PatternError::VariableNotAnExpression { name: "x".into() }
    );
    assert_eq!(
        error_of("f($x)", None, &[("y", CaptureGuard::Literal)]),
        PatternError::GuardOnUnknownVariable { name: "y".into() }
    );
    assert!(matches!(
        error_of(&format!("f({})", "1 + ".repeat(2_000)), None, &[]),
        PatternError::TooLarge { .. }
    ));
}

#[test]
fn spans_are_byte_offsets_with_multibyte_text() {
    let pattern = compile("nvl($x, $y)", "coalesce($x, $y)");
    let sql = "select 'héllo😀', nvl(café, 'ü😀') as ü from t";
    let found = matches_in(&pattern, sql);
    assert_eq!(found.len(), 1);
    assert_eq!(slice(sql, found[0].span), "nvl(café, 'ü😀')");
    assert_eq!(captured(sql, &found[0], "x"), "café");
    assert_eq!(captured(sql, &found[0], "y"), "'ü😀'");
}

#[test]
fn a_hostile_expression_neither_overflows_the_stack_nor_hangs() {
    let pattern = compile("f($x)", "g($x)");
    let deep = format!("select {}1{}", "(".repeat(250), ")".repeat(250));
    assert!(matches_in(&pattern, &deep).is_empty());
    let calls = format!("select {}1{}", "f(".repeat(110), ")".repeat(110));
    // Past the depth a pattern is matched at, nothing is.
    assert!(matches_in(&pattern, &calls).len() <= 100);
    let unary = format!("select {}1", "- ".repeat(250));
    assert!(matches_in(&pattern, &unary).is_empty());
    let chain = format!("select {}", vec!["a"; 3_000].join(" + "));
    assert!(matches_in(&pattern, &chain).is_empty());
    let sql = format!("select {}1{}", "-(".repeat(240), ")".repeat(240));
    // Too deep for the parser, or the same: never a crash, never a difference.
    assert_ne!(pattern.compare_in_house_form(&sql, &sql), Likeness::Differs);
}

#[test]
fn a_hostile_pattern_is_an_error_not_a_crash() {
    let deep = format!("{}1{}", "(".repeat(1_000), ")".repeat(1_000));
    assert!(matches!(
        error_of(&deep, None, &[]),
        PatternError::TooLarge { .. }
    ));
    let chain = "1 + ".repeat(300) + "$x";
    assert!(matches!(
        error_of(&chain, None, &[]),
        PatternError::TooLarge { .. }
    ));
    let many = format!("f({})", vec!["$a"; 700].join(", "));
    assert!(matches!(
        error_of(&many, None, &[]),
        PatternError::TooLarge { .. } | PatternError::NotSql { .. }
    ));
    let variables = format!(
        "f({})",
        (0..40)
            .map(|at| format!("$v{at}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    assert!(matches!(
        error_of(&variables, None, &[]),
        PatternError::TooLarge { .. }
    ));
    // Where an error belongs, for the line of the project file.
    use crate::style::PatternField;
    assert_eq!(error_of("", None, &[]).field(), Some(PatternField::Match));
    assert_eq!(
        error_of("f($x)", Some("g($y)"), &[]).field(),
        Some(PatternField::Replace)
    );
    assert_eq!(
        error_of("f($x)", None, &[("y", CaptureGuard::Literal)]).field(),
        Some(PatternField::Where)
    );
}

#[test]
fn pattern_renderer_quotes_captures_as_jinja_strings_and_escapes_quotes_and_braces() {
    let pattern = compile(
        "f($x, $...rest)",
        "{{ m($x, \"$x\", '$x', $...rest, '$...rest') }}",
    );
    let sql = "select f(a, b, c), f(a)";
    let found = matches_in(&pattern, sql);
    let nasty = "it's \"q\" \\ }} {{\nend";
    let render = |found: &PatternMatch| {
        pattern.render_replacement(
            found,
            |span| {
                Some(match slice(sql, span) {
                    "a" => nasty.to_string(),
                    other => other.to_string(),
                })
            },
            WordCase::Lower,
        )
    };
    let escaped = "it\\'s \"q\" \\\\ \\x7d\\x7d \\x7b\\x7b\\nend";
    let in_double = escaped.replace("\\'", "'").replace('"', "\\\"");
    assert_eq!(
        render(&found[0]).expect("renders"),
        format!(
            "{{{{ m('{escaped}', \"{in_double}\", '{escaped}', 'b', 'c', 'b, c') }}}}"
        )
    );
    // No item: no list, and no stray comma is written by the pattern itself.
    assert_eq!(
        render(&found[1]).expect("renders"),
        format!("{{{{ m('{escaped}', \"{in_double}\", '{escaped}', '') }}}}")
    );
    // The bare form of the plan's example reads as written.
    let pattern = compile("$num / nullif($den, 0)", "{{ safe_divide($num, $den) }}");
    let sql = "select o.a / nullif(o.b, 0)";
    let found = &matches_in(&pattern, sql)[0];
    assert_eq!(
        pattern.render_replacement(
            found,
            |span| Some(slice(sql, span).to_string()),
            WordCase::Lower
        ),
        Some("{{ safe_divide('o.a', 'o.b') }}".to_string())
    );
}

#[test]
fn a_replacement_that_holds_the_reserved_word_of_the_holes_is_refused_like_a_pattern_is()
 {
    let error = error_of("dbl($x)", Some("g($x, __s2ph_0)"), &[]);
    assert!(
        matches!(&error, PatternError::NotSql { message } if message.contains("reserved")),
        "{error:?}"
    );
}

#[test]
fn a_model_that_holds_the_reserved_word_of_the_holes_is_not_matched_nor_put_in_a_form()
{
    let pattern = compile("dbl($x)", "g($x)");
    let sql = "select dbl(__s2ph_0 + 1)";
    assert_eq!(matches_in(&pattern, sql), []);
    assert_eq!(
        pattern.compare_in_house_form(sql, "select g(__s2ph_0 + 1)"),
        Likeness::Unreadable
    );
}
