use super::*;

fn describe_steps(text: &str, steps: &[TextSpan]) -> Vec<String> {
    steps.iter().map(|step| place(text, *step)).collect()
}

/// Each step strictly larger than, and around, the one before.
fn assert_steps_grow(text: &str, offset: usize, steps: &[TextSpan]) {
    for pair in steps.windows(2) {
        assert!(
            pair[1].contains(pair[0]) && pair[1] != pair[0],
            "at {offset}: {:?}",
            describe_steps(text, steps)
        );
    }
    if let Some(first) = steps.first() {
        assert!(first.start <= offset && offset <= first.end, "at {offset}");
    }
}

#[test]
fn selection_grows_as_the_golden_says() {
    // Line 34 is plain SQL, so the compiled form has the template's positions there.
    let compiled = compile_by_hand(&customer_orders());
    let golden: Vec<String> = golden_blocks("selection")[0]
        .lines()
        .map(|line| line.split_whitespace().next().unwrap().to_string())
        .collect();
    let in_the_name = span_at(&compiled, "34:30-34:30").start;
    let steps = gather_enclosing_spans(&compiled, in_the_name);
    assert_eq!(describe_steps(&compiled, &steps), golden);
}

#[test]
fn selection_steps_through_calls_casts_and_subqueries() {
    let sql = "select coalesce(max(a :> int), (select b from t)) over (partition by c) as d\nfrom t";
    let offset = sql.find("a :>").unwrap();
    let steps = gather_enclosing_spans(sql, offset);
    let texts: Vec<&str> = steps
        .iter()
        .map(|step| &sql[step.start..step.end])
        .collect();
    assert_eq!(
        texts,
        [
            "a",
            "a :> int",
            "max(a :> int)",
            "coalesce(max(a :> int), (select b from t)) over (partition by c)",
            "coalesce(max(a :> int), (select b from t)) over (partition by c) as d",
            "select coalesce(max(a :> int), (select b from t)) over (partition by c) as d",
            sql,
        ]
    );
    let offset = sql.find("b from").unwrap();
    let texts: Vec<String> = gather_enclosing_spans(sql, offset)
        .iter()
        .map(|step| sql[step.start..step.end].to_string())
        .collect();
    assert_eq!(
        texts[..4],
        ["b", "select b", "select b from t", "(select b from t)"]
    );
}

#[test]
fn selection_in_broken_sql_grows_by_brackets() {
    let sql = "select f(g(abc), 1) from t where (\nselect 2";
    let offset = sql.find("abc").unwrap() + 1;
    let expected = ["abc", "(abc)", "(g(abc), 1)", sql];
    for steps in [
        gather_enclosing_spans(sql, offset),
        gather_enclosing_spans_by_brackets(sql, offset),
    ] {
        let texts: Vec<&str> = steps
            .iter()
            .map(|step| &sql[step.start..step.end])
            .collect();
        assert_eq!(texts, expected);
    }
}

#[test]
fn selection_by_brackets_reads_a_template() {
    let template = "select * from {{ ref('hub_customer') }} where a = 1;\nselect 2";
    let offset = template.find("hub_").unwrap();
    let steps = gather_enclosing_spans_by_brackets(template, offset);
    let texts: Vec<&str> = steps
        .iter()
        .map(|step| &template[step.start..step.end])
        .collect();
    assert_eq!(
        texts,
        [
            "hub_customer",
            "'hub_customer'",
            "('hub_customer')",
            "{{ ref('hub_customer') }}",
            "select * from {{ ref('hub_customer') }} where a = 1",
        ]
    );
}

#[test]
fn no_selection_step_repeats() {
    let compiled = compile_by_hand(&customer_orders());
    for offset in (0..=compiled.len()).step_by(3) {
        assert_steps_grow(
            &compiled,
            offset,
            &gather_enclosing_spans(&compiled, offset),
        );
        assert_steps_grow(
            &compiled,
            offset,
            &gather_enclosing_spans_by_brackets(&compiled, offset),
        );
    }
    let template = customer_orders();
    for offset in 0..=template.len() {
        assert_steps_grow(
            &template,
            offset,
            &gather_enclosing_spans_by_brackets(&template, offset),
        );
    }
}
