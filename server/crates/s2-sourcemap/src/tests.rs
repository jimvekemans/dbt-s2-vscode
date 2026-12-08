use super::*;

/// Builds a template, its compiled SQL and the spans the renderer would record:
/// one literal run per line, one pair per macro call, and injected text that moves
/// macro spans but not literal runs (like ephemeral CTE injection in the fork).
#[derive(Default)]
struct Fixture {
    template: String,
    rendered: String,
    spans: RenderSpans,
    injections: Vec<(usize, String)>,
}

impl Fixture {
    fn tag(&mut self, text: &str) -> TextSpan {
        let start = self.template.len();
        self.template.push_str(text);
        TextSpan::new(start, self.template.len())
    }

    fn literal(&mut self, text: &str) -> TextSpan {
        let span = self.tag(text);
        self.repeat_literal(span);
        span
    }

    fn repeat_literal(&mut self, template: TextSpan) {
        let text = self.template[template.start..template.end].to_string();
        let mut line_start = 0;
        for line in text.split_inclusive('\n') {
            let start = template.start + line_start;
            self.push_literal_run(TextSpan::new(start, start + line.len()));
            line_start += line.len();
        }
    }

    fn push_literal_run(&mut self, template: TextSpan) {
        let text = self.template[template.start..template.end].to_string();
        let rendered = self.push_rendered(&text);
        self.spans
            .literal_runs
            .push(SpanPair { template, rendered });
    }

    fn macro_call(&mut self, call: &str, output: &str) -> TextSpan {
        let template = self.tag(call);
        self.repeat_macro(template, output);
        template
    }

    fn repeat_macro(&mut self, template: TextSpan, output: &str) {
        let rendered = self.push_rendered(output);
        self.spans.macro_calls.push(SpanPair { template, rendered });
    }

    fn push_rendered(&mut self, text: &str) -> TextSpan {
        let start = self.rendered.len();
        self.rendered.push_str(text);
        TextSpan::new(start, self.rendered.len())
    }

    fn inject(&mut self, at_rendered: usize, text: &str) {
        self.injections.push((at_rendered, text.to_string()));
    }

    /// (template, compiled, spans as the fork reports them)
    fn build(&self) -> (String, String, RenderSpans) {
        let mut compiled = self.rendered.clone();
        let mut spans = self.spans.clone();
        let mut injections = self.injections.clone();
        injections.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        for (at, text) in injections {
            compiled.insert_str(at, &text);
            for call in &mut spans.macro_calls {
                if call.rendered.start >= at {
                    call.rendered.start += text.len();
                    call.rendered.end += text.len();
                }
            }
        }
        (self.template.clone(), compiled, spans)
    }

    fn source_map(&self) -> (String, String, SourceMap) {
        let (template, compiled, spans) = self.build();
        let source_map = SourceMap::from_render_spans(&spans, &template, &compiled);
        (template, compiled, source_map)
    }
}

fn find(text: &str, needle: &str) -> TextSpan {
    let start = text
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in {text:?}"));
    TextSpan::new(start, start + needle.len())
}

fn find_last(text: &str, needle: &str) -> TextSpan {
    let start = text.rfind(needle).unwrap();
    TextSpan::new(start, start + needle.len())
}

fn exact_text<'a>(template: &'a str, location: &TemplateLocation) -> &'a str {
    match location {
        TemplateLocation::Exact(span) => &template[span.start..span.end],
        other => panic!("expected an exact location, got {other:?}"),
    }
}

fn model_with_ref() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select\n    customer_id,\n    customer_name\nfrom ");
    fixture.macro_call("{{ ref('stg_customer') }}", "analytics.stg_customer");
    fixture.literal("\nwhere customer_id > 0\n");
    fixture
}

fn model_with_for_loop() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select\n");
    fixture.tag("{% for c in ['a', 'b'] %}");
    let prefix = fixture.literal("    x_");
    let call = fixture.macro_call("{{ c }}", "a");
    let suffix = fixture.literal(",\n");
    fixture.tag("{% endfor %}");
    fixture.repeat_literal(prefix);
    fixture.repeat_macro(call, "b");
    fixture.repeat_literal(suffix);
    fixture.literal("    1 as one\nfrom t");
    fixture
}

fn model_with_injected_cte() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select\n    a,\n    b\nfrom ");
    fixture.macro_call("{{ ref('eph') }}", "__dbt__cte__eph");
    fixture.literal("\nwhere a > 0");
    fixture.inject(
        0,
        "with __dbt__cte__eph as (\nselect\n    1 as a,\n    2 as b\n)\n",
    );
    fixture
}

fn model_with_macro_arguments() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select\n    ");
    fixture.macro_call(
        "{{ hash_key(\"s.order_dt\", 'hub_customer') }}",
        "md5(s.order_dt) as hub_customer_hk, 'hub_customer' as src",
    );
    fixture.literal("\nfrom src as s");
    fixture
}

fn model_without_jinja() -> (String, RenderSpans) {
    let sql = "select a,\n    b\nfrom t\n".to_string();
    (sql, RenderSpans::default())
}

fn every_fixture() -> Vec<(String, String, SourceMap)> {
    let mut maps: Vec<_> = [
        model_with_ref(),
        model_with_for_loop(),
        model_with_injected_cte(),
        model_with_macro_arguments(),
    ]
    .iter()
    .map(Fixture::source_map)
    .collect();
    let (sql, spans) = model_without_jinja();
    maps.push((
        sql.clone(),
        sql.clone(),
        SourceMap::from_render_spans(&spans, &sql, &sql),
    ));
    maps
}

fn char_spans(text: &str) -> Vec<TextSpan> {
    text.char_indices()
        .map(|(start, character)| TextSpan::new(start, start + character.len_utf8()))
        .collect()
}

#[test]
fn literal_text_maps_to_the_same_template_text() {
    let (template, compiled, source_map) = model_with_ref().source_map();
    let location = source_map.locate_in_template(find(&compiled, "customer_name"));
    assert_eq!(
        location,
        TemplateLocation::Exact(find(&template, "customer_name"))
    );
    let location = source_map.locate_in_template(find(&compiled, "customer_id > 0"));
    assert_eq!(exact_text(&template, &location), "customer_id > 0");
}

#[test]
fn literal_text_spanning_several_lines_maps_as_one_span() {
    let (template, compiled, source_map) = model_with_ref().source_map();
    let location =
        source_map.locate_in_template(find(&compiled, "customer_id,\n    customer"));
    assert_eq!(
        exact_text(&template, &location),
        "customer_id,\n    customer"
    );
}

#[test]
fn position_inside_macro_output_maps_to_the_macro_call() {
    let (template, compiled, source_map) = model_with_ref().source_map();
    let location = source_map.locate_in_template(find(&compiled, "analytics"));
    let call = find(&template, "{{ ref('stg_customer') }}");
    assert_eq!(location, TemplateLocation::InsideMacroCall { call });
    // The ref argument reappears in the output, so it links to the argument.
    let location = source_map.locate_in_template(find(&compiled, "stg_customer"));
    assert_eq!(
        location,
        TemplateLocation::Exact(find(&template, "stg_customer"))
    );
}

#[test]
fn text_repeated_by_a_for_loop_maps_back_to_one_template_span() {
    let (template, compiled, source_map) = model_with_for_loop().source_map();
    let first_copy = find(&compiled, "x_a");
    let second_copy = find(&compiled, "x_b");
    let first = source_map
        .locate_in_template(TextSpan::new(first_copy.start, first_copy.start + 2));
    let second = source_map
        .locate_in_template(TextSpan::new(second_copy.start, second_copy.start + 2));
    assert_eq!(first, TemplateLocation::Exact(find(&template, "x_")));
    assert_eq!(first, second);
    let call = find(&template, "{{ c }}");
    let first_output = TextSpan::new(first_copy.start + 2, first_copy.end);
    let second_output = TextSpan::new(second_copy.start + 2, second_copy.end);
    assert_eq!(
        source_map.locate_in_template(first_output),
        TemplateLocation::InsideMacroCall { call }
    );
    assert_eq!(
        source_map.locate_in_template(second_output),
        TemplateLocation::InsideMacroCall { call }
    );

    let copies = source_map.locate_in_compiled(find(&template, "x_"));
    assert_eq!(copies.len(), 2);
    for copy in copies {
        assert_eq!(&compiled[copy.start..copy.end], "x_");
    }
}

#[test]
fn injected_ephemeral_cte_maps_to_no_template_location() {
    let (template, compiled, source_map) = model_with_injected_cte().source_map();
    let injected = find(&compiled, "1 as a");
    assert_eq!(
        source_map.locate_in_template(injected),
        TemplateLocation::Injected
    );
    // Literal text after the injection is re-anchored.
    let location = source_map.locate_in_template(find_last(&compiled, "a > 0"));
    assert_eq!(location, TemplateLocation::Exact(find(&template, "a > 0")));
    let location = source_map.locate_in_template(find_last(&compiled, "select\n"));
    assert_eq!(
        location,
        TemplateLocation::Exact(find(&template, "select\n"))
    );
    let location = source_map.locate_in_template(find_last(&compiled, "    b\n"));
    assert_eq!(exact_text(&template, &location), "    b\n");
    let call = find(&template, "{{ ref('eph') }}");
    let location =
        source_map.locate_in_template(find_last(&compiled, "__dbt__cte__eph"));
    assert_eq!(location, TemplateLocation::InsideMacroCall { call });
}

#[test]
fn macro_calls_behind_the_ephemeral_select_wrapper_are_moved_by_its_prefix() {
    let (template, rendered, raw_spans) = model_with_ref().build();
    let cte = "with __dbt__cte__eph as (\nselect 1 as a\n)\n";
    let wrapper = "-- EPHEMERAL-SELECT-WRAPPER-START\nselect * from (\n";
    let compiled =
        format!("{cte}{wrapper}{rendered}\n-- EPHEMERAL-SELECT-WRAPPER-END\n) as m");
    let call = find(&template, "{{ ref('stg_customer') }}");
    // Moved by the CTEs only, by the wrong amount (as the fork does), not at all.
    for moved_by in [cte.len(), cte.len() + 18, 0] {
        let mut spans = raw_spans.clone();
        for pair in &mut spans.macro_calls {
            pair.rendered = TextSpan::new(
                pair.rendered.start + moved_by,
                pair.rendered.end + moved_by,
            );
        }
        let source_map = SourceMap::from_render_spans(&spans, &template, &compiled);
        let output = find(&compiled, "analytics.stg_customer");
        let location = source_map.locate_in_template(output);
        assert_eq!(location, TemplateLocation::InsideMacroCall { call });
        let location = source_map.locate_in_template(find(&compiled, "customer_name"));
        assert_eq!(exact_text(&template, &location), "customer_name");
        let location = source_map.locate_in_template(find(&compiled, "1 as a"));
        assert_eq!(location, TemplateLocation::Injected);
    }
}

#[test]
fn template_without_jinja_maps_one_to_one() {
    let (sql, spans) = model_without_jinja();
    let source_map = SourceMap::from_render_spans(&spans, &sql, &sql);
    for span in char_spans(&sql) {
        assert_eq!(
            source_map.locate_in_template(span),
            TemplateLocation::Exact(span)
        );
        assert_eq!(source_map.locate_in_compiled(span), vec![span]);
    }
}

#[test]
fn every_exact_mapping_has_identical_text_on_both_sides() {
    for (template, compiled, source_map) in every_fixture() {
        let mut exact_count = 0;
        for span in char_spans(&compiled) {
            if let TemplateLocation::Exact(found) = source_map.locate_in_template(span)
            {
                assert_eq!(
                    &template[found.start..found.end],
                    &compiled[span.start..span.end]
                );
                exact_count += 1;
            }
        }
        for span in char_spans(&template) {
            for found in source_map.locate_in_compiled(span) {
                let same_text =
                    compiled[found.start..found.end] == template[span.start..span.end];
                let inside_call = source_map
                    .macro_calls
                    .iter()
                    .any(|call| call.template.contains(span) && call.rendered == found);
                assert!(
                    same_text || inside_call,
                    "{span:?} -> {found:?} in {template:?}"
                );
            }
        }
        assert!(exact_count > 0, "{template:?}");
    }
}

#[test]
fn literal_run_that_fails_verification_degrades_to_the_macro_call() {
    let mut fixture = Fixture::default();
    fixture.literal("select ");
    let call = fixture.macro_call("{{ cols() }}", "a, b");
    fixture.literal(" from t");
    let (template, compiled, mut spans) = fixture.build();
    // Raw text of the macro file, reported with offsets into that file.
    spans.literal_runs.push(SpanPair {
        template: TextSpan::new(10, 14),
        rendered: find(&compiled, "a, b"),
    });
    assert_ne!(&template[10..14], "a, b");
    let source_map = SourceMap::from_render_spans(&spans, &template, &compiled);
    let location = source_map.locate_in_template(TextSpan::new(
        find(&compiled, "b").start,
        find(&compiled, "b").end,
    ));
    assert_eq!(location, TemplateLocation::InsideMacroCall { call });
}

#[test]
fn literal_run_inside_macro_output_is_never_exact_even_when_text_matches() {
    let mut fixture = Fixture::default();
    fixture.literal("select a, ");
    let call = fixture.macro_call("{{ cols() }}", "a");
    fixture.literal(" from t");
    let (template, compiled, mut spans) = fixture.build();
    let output = find_last(&compiled, "a");
    spans.literal_runs.push(SpanPair {
        template: find(&template, "a"),
        rendered: output,
    });
    let source_map = SourceMap::from_render_spans(&spans, &template, &compiled);
    assert_eq!(
        source_map.locate_in_template(output),
        TemplateLocation::InsideMacroCall { call }
    );
}

#[test]
fn literal_run_whose_template_span_is_out_of_range_is_ignored() {
    let mut fixture = Fixture::default();
    fixture.literal("select 1");
    let (template, compiled, mut spans) = fixture.build();
    spans.literal_runs.push(SpanPair {
        template: TextSpan::new(500, 510),
        rendered: TextSpan::new(0, 10),
    });
    let source_map = SourceMap::from_render_spans(&spans, &template, &compiled);
    let location = source_map.locate_in_template(find(&compiled, "1"));
    assert_eq!(exact_text(&template, &location), "1");
}

#[test]
fn macro_string_argument_maps_to_its_occurrence_in_the_expansion() {
    let (template, compiled, source_map) = model_with_macro_arguments().source_map();
    let argument = find(&template, "s.order_dt");
    let location = source_map.locate_in_template(find(&compiled, "s.order_dt"));
    assert_eq!(location, TemplateLocation::Exact(argument));
    let location = source_map.locate_in_template(find(&compiled, "order_dt"));
    assert_eq!(exact_text(&template, &location), "order_dt");
    assert_eq!(
        source_map.locate_in_compiled(argument),
        vec![find(&compiled, "s.order_dt")]
    );
}

#[test]
fn macro_string_argument_links_only_whole_identifiers() {
    let (template, compiled, source_map) = model_with_macro_arguments().source_map();
    let partial = find(&compiled, "hub_customer_hk");
    let call = find(&template, "{{ hash_key(\"s.order_dt\", 'hub_customer') }}");
    assert_eq!(
        source_map.locate_in_template(partial),
        TemplateLocation::InsideMacroCall { call }
    );
    let whole = find(&compiled, "'hub_customer'");
    let whole = TextSpan::new(whole.start + 1, whole.end - 1);
    let location = source_map.locate_in_template(whole);
    assert_eq!(exact_text(&template, &location), "hub_customer");
}

#[test]
fn template_position_inside_a_macro_call_maps_to_each_of_its_outputs() {
    let (template, compiled, source_map) = model_with_for_loop().source_map();
    let outputs = source_map.locate_in_compiled(find(&template, "{{ c }}"));
    let texts: Vec<&str> = outputs
        .iter()
        .map(|span| &compiled[span.start..span.end])
        .collect();
    assert_eq!(texts, vec!["a", "b"]);
}

#[test]
fn jinja_tags_map_to_no_compiled_text() {
    let (template, _compiled, source_map) = model_with_for_loop().source_map();
    let tag = find(&template, "{% endfor %}");
    assert_eq!(source_map.locate_in_compiled(tag), Vec::new());
}

/// `{% if is_incremental() %}` that took its first branch: the fork records the
/// whole block as one call, and `{{ this }}` inside it as nothing of its own.
fn model_with_if_block() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select a\nfrom t\n");
    let block_start = fixture.template.len();
    let output_start = fixture.rendered.len();
    fixture.tag("{% if is_incremental() %}");
    fixture.literal("\nwhere a > (select max(a) from ");
    fixture.tag("{{ this }}");
    fixture.push_rendered("`db`.`m`");
    fixture.literal(")\n");
    fixture.tag("{% else %}\nwhere a > 0\n{% endif %}");
    let block = SpanPair {
        template: TextSpan::new(block_start, fixture.template.len()),
        rendered: TextSpan::new(output_start, fixture.rendered.len()),
    };
    fixture.spans.macro_calls.push(block);
    fixture.literal("\n");
    fixture
}

/// `{% for c in adapter.get_columns_in_relation(x) %}` over two columns.
fn model_with_for_block() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select\n");
    let block_start = fixture.template.len();
    let output_start = fixture.rendered.len();
    fixture.tag("{% for c in adapter.get_columns_in_relation(x) %}");
    let prefix = fixture.literal("    x_");
    fixture.tag("{{ c }}");
    fixture.push_rendered("a");
    let suffix = fixture.literal(",\n");
    fixture.tag("{% endfor %}");
    fixture.repeat_literal(prefix);
    fixture.push_rendered("b");
    fixture.repeat_literal(suffix);
    let block = SpanPair {
        template: TextSpan::new(block_start, fixture.template.len()),
        rendered: TextSpan::new(output_start, fixture.rendered.len()),
    };
    fixture.spans.macro_calls.push(block);
    fixture.literal("    1 as one\nfrom t");
    fixture
}

#[test]
fn text_in_a_block_that_rendered_once_maps_exactly() {
    let (template, compiled, source_map) = model_with_if_block().source_map();
    let written = find(&template, "where a > (select max(a)");
    let rendered = find(&compiled, "where a > (select max(a)");
    assert_eq!(
        source_map.locate_in_template(rendered),
        TemplateLocation::Exact(written)
    );
    assert_eq!(source_map.locate_in_compiled(written), vec![rendered]);
    let closing = find(&template, ")\n{% else");
    let closing = TextSpan::new(closing.start, closing.start + 1);
    let rendered_closing = find(&compiled, ")\n");
    assert_eq!(
        source_map.locate_in_compiled(closing),
        vec![TextSpan::new(
            rendered_closing.start,
            rendered_closing.start + 1
        )]
    );
    let block = TextSpan::new(
        find(&template, "{% if").start,
        find(&template, "{% endif %}").end,
    );
    assert_eq!(
        source_map.locate_in_template(find(&compiled, "`db`.`m`")),
        TemplateLocation::InsideMacroCall { call: block }
    );
}

#[test]
fn text_in_a_loop_body_maps_to_every_rendering() {
    let (template, compiled, source_map) = model_with_for_block().source_map();
    let written = find(&template, "x_");
    let first = find(&compiled, "x_a");
    let second = find(&compiled, "x_b");
    for copy in [first, second] {
        let rendered = TextSpan::new(copy.start, copy.start + 2);
        assert_eq!(
            source_map.locate_in_template(rendered),
            TemplateLocation::Exact(written)
        );
    }
    let copies = source_map.locate_in_compiled(written);
    assert_eq!(
        copies,
        vec![
            TextSpan::new(first.start, first.start + 2),
            TextSpan::new(second.start, second.start + 2)
        ]
    );
    let comma = find(&template, ",\n");
    assert_eq!(source_map.locate_in_compiled(comma).len(), 2);
}

#[test]
fn text_in_a_branch_that_did_not_render_maps_nowhere() {
    let (template, compiled, source_map) = model_with_if_block().source_map();
    let unrendered = find(&template, "where a > 0");
    assert_eq!(source_map.locate_in_compiled(unrendered), Vec::new());
    let word = TextSpan::new(unrendered.start + 6, unrendered.start + 6);
    assert_eq!(source_map.locate_in_compiled(word), Vec::new());
    let this = find(&template, "{{ this }}");
    let block_output = source_map.locate_in_compiled(this);
    assert_eq!(block_output.len(), 1);
    assert!(compiled[block_output[0].start..block_output[0].end].contains("`db`.`m`"));
}

#[test]
fn what_jinja_wrote_is_everything_but_the_copied_text() {
    let (_template, compiled, source_map) = model_with_ref().source_map();
    let produced = source_map.gather_produced_spans(compiled.len());
    let texts: Vec<&str> = produced
        .iter()
        .map(|span| &compiled[span.start..span.end])
        .collect();
    assert_eq!(texts, ["analytics.stg_customer"]);
}

/// `select '<token>' as t, <a> as a from <b>` with the environment read by the call
/// numbered `read_by` (0-based, in output order); `None`: never read.
fn model_reading_the_environment(read_by: Option<usize>) -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select '");
    fixture.macro_call("{{ env_var('S2_TOKEN') }}", "tok-12345");
    fixture.literal("_suffix' as t, ");
    fixture.macro_call("{{ pick_column('a') }}", "a");
    fixture.literal(" as a from ");
    fixture.macro_call("{{ ref('orders') }}", "analytics.orders");
    fixture.literal("\n");
    let calls = fixture.spans.macro_calls.len();
    fixture.spans.environment = match read_by {
        None => EnvironmentRead::Never,
        Some(call) => EnvironmentRead::At {
            offset: fixture.spans.macro_calls[call].rendered.start,
            calls_before: call,
            calls,
            after_previous: fixture.spans.macro_calls[call].rendered.start
                - call.checked_sub(1).map_or(0, |previous| {
                    fixture.spans.macro_calls[previous].rendered.end
                }),
            variable: Some("S2_TOKEN".to_string()),
        },
    };
    fixture
}

fn show(fixture: &Fixture) -> String {
    let (template, compiled, source_map) = fixture.source_map();
    source_map.show_compiled(&template, &compiled, TextSpan::new(0, compiled.len()))
}

#[test]
fn a_render_that_never_read_the_environment_shows_its_compiled_text() {
    let fixture = model_reading_the_environment(None);
    let (_, compiled, _) = fixture.source_map();
    assert_eq!(show(&fixture), compiled);
}

#[test]
fn what_jinja_wrote_from_the_first_read_on_is_shown_as_its_tags() {
    let shown = show(&model_reading_the_environment(Some(0)));
    assert_eq!(
        shown,
        "select '{{ env_var('S2_TOKEN') }}_suffix' as t, {{ pick_column('a') }} as a from {{ ref('orders') }}\n"
    );
}

#[test]
fn what_jinja_wrote_before_the_first_read_is_shown_as_compiled() {
    let shown = show(&model_reading_the_environment(Some(1)));
    assert_eq!(
        shown,
        "select 'tok-12345_suffix' as t, {{ pick_column('a') }} as a from {{ ref('orders') }}\n"
    );
    let shown = show(&model_reading_the_environment(Some(2)));
    assert_eq!(
        shown,
        "select 'tok-12345_suffix' as t, a as a from {{ ref('orders') }}\n"
    );
}

#[test]
fn a_render_that_read_the_environment_after_every_call_shows_its_compiled_text() {
    let mut fixture = model_reading_the_environment(None);
    let calls = fixture.spans.macro_calls.len();
    fixture.spans.environment = EnvironmentRead::At {
        offset: fixture.rendered.len(),
        calls_before: calls,
        calls,
        after_previous: 1,
        variable: None,
    };
    let (_, compiled, _) = fixture.source_map();
    assert_eq!(show(&fixture), compiled);
}

#[test]
fn a_render_whose_environment_reads_are_not_known_counts_as_read_from_its_start() {
    let mut fixture = model_reading_the_environment(None);
    fixture.spans.environment = EnvironmentRead::Unknown;
    assert_eq!(
        show(&fixture),
        "select '{{ env_var('S2_TOKEN') }}_suffix' as t, {{ pick_column('a') }} as a from {{ ref('orders') }}\n"
    );
}

#[test]
fn a_read_that_does_not_line_up_with_the_macro_calls_counts_as_from_the_start() {
    let mut fixture = model_reading_the_environment(Some(2));
    let EnvironmentRead::At { calls, .. } = &mut fixture.spans.environment else {
        panic!("a read");
    };
    *calls += 1;
    assert_eq!(
        show(&fixture),
        "select '{{ env_var('S2_TOKEN') }}_suffix' as t, {{ pick_column('a') }} as a from {{ ref('orders') }}\n"
    );
}

#[test]
fn a_span_shows_only_the_stretches_it_holds() {
    let fixture = model_reading_the_environment(Some(0));
    let (template, compiled, source_map) = fixture.source_map();
    let token = find(&compiled, "tok-12345_suffix' as t");
    assert_eq!(
        source_map.show_compiled(&template, &compiled, token),
        "{{ env_var('S2_TOKEN') }}_suffix' as t"
    );
    let cut = find(&compiled, "ok-12345");
    assert_eq!(
        source_map.show_compiled(&template, &compiled, cut),
        "{{ env_var('S2_TOKEN') }}"
    );
}

#[test]
fn text_a_block_wrote_is_shown_as_an_ellipsis_but_its_literal_text_is_not_touched() {
    let mut fixture = model_with_for_block();
    let calls = fixture.spans.macro_calls.len();
    fixture.spans.environment = EnvironmentRead::At {
        offset: find(&fixture.rendered, "x_a").start,
        calls_before: 0,
        calls,
        after_previous: find(&fixture.rendered, "x_a").start,
        variable: None,
    };
    let (template, compiled, source_map) = fixture.source_map();
    assert_eq!(
        source_map.show_compiled(
            &template,
            &compiled,
            TextSpan::new(0, compiled.len())
        ),
        "select\n    x_{{ … }},\n    x_{{ … }},\n    1 as one\nfrom t"
    );
}

#[test]
fn the_environment_is_read_from_where_the_first_read_put_the_call() {
    let fixture = model_reading_the_environment(Some(1));
    let (_, compiled, source_map) = fixture.source_map();
    let call = find(&compiled, "a as a");
    let call = TextSpan::new(call.start, call.start + 1);
    assert!(source_map.is_read_before(call));
    assert_eq!(source_map.environment_variable(), Some("S2_TOKEN"));
    let before = find(&compiled, "tok-12345");
    assert!(!source_map.is_read_before(before));
    let (_, _, never) = model_reading_the_environment(None).source_map();
    assert!(!never.is_read_before(call));
    assert_eq!(never.environment_variable(), None);
}

#[test]
fn ephemeral_sql_injected_into_a_render_that_read_the_environment_is_shown_as_an_ellipsis()
 {
    let mut fixture = Fixture::default();
    fixture.literal("select c from ");
    fixture.macro_call("{{ ref('eph') }}", "__dbt__cte__eph");
    let injected = "with __dbt__cte__eph as (select 'tok-12345' as c)\n";
    fixture.inject(0, injected);
    fixture.spans.environment = EnvironmentRead::Unknown;
    let (template, compiled, mut spans) = fixture.build();
    spans.macro_calls.push(SpanPair {
        template: TextSpan::new(0, 0),
        rendered: TextSpan::new(0, injected.len()),
    });
    let source_map = SourceMap::from_render_spans(&spans, &template, &compiled);
    let shown = source_map.show_compiled(
        &template,
        &compiled,
        TextSpan::new(0, compiled.len()),
    );
    assert_eq!(shown, "{{ … }}select c from {{ ref('eph') }}");
}

/// `select a, <block output> as t from <call>`: a call block, which the fork does not
/// record as a call of its own, wrote the output after the read.
fn model_with_an_unrecorded_block(followed_by_a_call: bool) -> Fixture {
    let mut fixture = Fixture::default();
    fixture.literal("select a, ");
    let offset = fixture.rendered.len();
    fixture.tag("{% call wrap() %}'{{ env_var('S2_TOKEN') }}'{% endcall %}");
    fixture.push_rendered("wrap('tok-12345')");
    fixture.literal(" as t from ");
    let mut calls = 0;
    if followed_by_a_call {
        fixture.macro_call("{{ ref('orders') }}", "analytics.orders");
        calls = 1;
    } else {
        fixture.literal("orders");
    }
    fixture.spans.environment = EnvironmentRead::At {
        offset,
        calls_before: 0,
        calls,
        after_previous: offset,
        variable: Some("S2_TOKEN".to_string()),
    };
    fixture
}

#[test]
fn what_a_block_wrote_after_the_read_is_not_shown_as_compiled_even_when_no_call_follows()
 {
    assert_eq!(
        show(&model_with_an_unrecorded_block(false)),
        "select a, {{ … }} as t from orders"
    );
}

#[test]
fn what_a_block_wrote_before_the_next_call_is_not_shown_as_compiled() {
    assert_eq!(
        show(&model_with_an_unrecorded_block(true)),
        "select a, {{ … }} as t from {{ ref('orders') }}"
    );
}

/// The text of the spans, and what wrote it.
fn describe_hidden(fixture: &Fixture, held: &[&str]) -> Vec<(String, String)> {
    let (template, compiled, mut source_map) = fixture.source_map();
    let spans = held.iter().map(|text| find(&compiled, text)).collect();
    source_map.hold_values(spans);
    source_map
        .gather_hidden(&template, compiled.len())
        .into_iter()
        .map(|(span, written)| (compiled[span.start..span.end].to_string(), written))
        .collect()
}

#[test]
fn what_jinja_wrote_from_the_first_read_on_is_hidden_with_the_tags_that_wrote_it() {
    assert_eq!(
        describe_hidden(&model_reading_the_environment(None), &[]),
        []
    );
    assert_eq!(
        describe_hidden(&model_reading_the_environment(Some(1)), &[]),
        [
            ("a".to_string(), "{{ pick_column('a') }}".to_string()),
            (
                "analytics.orders".to_string(),
                "{{ ref('orders') }}".to_string()
            ),
        ]
    );
    let mut unknown = model_reading_the_environment(None);
    unknown.spans.environment = EnvironmentRead::Unknown;
    let hidden = describe_hidden(&unknown, &[]);
    assert_eq!(hidden.len(), 3, "{hidden:?}");
    assert_eq!(hidden[0].0, "tok-12345");
}

#[test]
fn what_jinja_wrote_that_holds_a_value_is_hidden_wherever_the_read_was() {
    let hidden = describe_hidden(&model_reading_the_environment(None), &["ok-1234"]);
    assert_eq!(
        hidden,
        [(
            "tok-12345".to_string(),
            "{{ env_var('S2_TOKEN') }}".to_string()
        )]
    );
    let literal = describe_hidden(&model_reading_the_environment(None), &["_suffix"]);
    assert_eq!(literal, [], "the text a person wrote is not hidden");
}
