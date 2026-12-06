//! The chunk rules on synthetic SQL over `raw.a (k, m, v)`, `raw.b (k, p, w)` and
//! `raw.c (k, x)`.

use super::*;
use crate::chunks::analyze_node;

/// An import CTE that reads its part of `raw.<table>`, filtered on `column`.
fn import(name: &str, table: &str, column: &str) -> String {
    format!(
        "{name} as (select * from raw.{table} {})",
        chunk_where(column)
    )
}

fn lint_model(sql: &str) -> Linted {
    lint_with_raw(vec![chunked("m", sql)])
}

fn findings_of(sql: &str) -> Vec<String> {
    rendered(&lint_model(sql).report)
}

/// The output names the result is keyed on; `None` when it is not chunked.
fn result_keys(sql: &str) -> Option<Vec<String>> {
    let linted = lint_model(sql);
    let node = linted.snapshot.find_node("m").unwrap();
    let lineage = linted.lineage.find_node(&node.id).unwrap();
    analyze_node(node, lineage).and_then(|analysis| analysis.result_keys())
}

fn not_checked(sql: &str) -> Vec<NotCheckedKind> {
    let linted = lint_model(sql);
    let node = linted.snapshot.find_node("m").unwrap();
    let lineage = linted.lineage.find_node(&node.id).unwrap();
    match describe_chunk_plan(node, lineage, &linted.snapshot).setup {
        ChunkSetup::FilteredInputs(inputs) => {
            inputs.not_checked.iter().map(|note| note.kind).collect()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn import_ctes_filtered_on_the_join_column_have_no_finding() {
    let sql = format!(
        "with {}, {}\nselect a.k, a.v, b.w from a join b on b.k = a.k",
        import("a", "a", "k"),
        import("b", "b", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(result_keys(&sql), Some(vec!["k".to_string()]));
}

#[test]
fn join_on_other_columns_is_reported() {
    let sql = format!(
        "with {}, {}\nselect a.k, b.w from a join b on b.p = a.m",
        import("a", "a", "k"),
        import("b", "b", "p")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-join 2:34"]);
    let finding = &linted.report.findings[0];
    assert_eq!(
        finding.message,
        crate::messages::chunk_join("b", "`p`", "a", "`k`")
    );
    let related: Vec<String> = finding
        .related
        .iter()
        .map(|related| format!("{} {}", related.message, render_place(&related.place)))
        .collect();
    assert_eq!(
        related,
        ["`b` is filtered here 1:124", "`a` is filtered here 1:39"]
    );
}

#[test]
fn join_matched_through_a_third_input_is_fine() {
    let sql = format!(
        "with {}, {}\nselect a.k from a join raw.b b on b.k = a.k join c on c.k = b.k",
        import("a", "a", "k"),
        import("c", "c", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
}

#[test]
fn where_equalities_count_as_join_conditions() {
    let sql = format!(
        "with {}, {}\nselect a.k from a, b where b.k = a.k",
        import("a", "a", "k"),
        import("b", "b", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
}

#[test]
fn left_join_that_keeps_an_unfiltered_input_is_reported() {
    let sql = format!(
        "with {}\nselect t.k, b.w from raw.a t left join b on b.k = t.k",
        import("b", "b", "k")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-repeat 2:45"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_repeat_join("t", "LEFT JOIN")
    );
    assert_eq!(linted.report.findings[0].related.len(), 1);
}

#[test]
fn left_join_followed_by_a_where_on_the_joined_input_is_fine() {
    let sql = format!(
        "with {}\nselect t.k, b.w from raw.a t left join b on b.k = t.k where b.w > 0",
        import("b", "b", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
}

#[test]
fn unfiltered_lookup_joined_to_filtered_rows_is_fine() {
    let sql = format!(
        "with {}\nselect a.k, c.x, b.w from a join raw.c c on c.k = a.k \
         left join raw.b b on b.p = a.m",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(result_keys(&sql), Some(vec!["k".to_string()]));
}

#[test]
fn second_filter_on_another_key_is_reported() {
    let sql = format!(
        "with {}\nselect a.k from a {}",
        import("a", "a", "k"),
        chunk_where("m")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-join 2:26"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_join_second_filter("`k`", "a", "m")
    );
}

#[test]
fn group_by_without_the_key_is_reported() {
    let sql = format!(
        "with {}\nselect a.m, count(*) as n from a group by a.m",
        import("a", "a", "k")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-group 2:43"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_group("`k`")
    );
    assert_eq!(linted.report.findings[0].related.len(), 1);
}

#[test]
fn group_by_with_the_key_is_fine() {
    let sql = format!(
        "with {}\nselect a.k, a.m, count(*) as n from a group by a.m, a.k",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(result_keys(&sql), Some(vec!["k".to_string()]));
}

#[test]
fn group_by_ordinal_and_alias_are_followed() {
    for grouping in ["1", "id"] {
        let sql = format!(
            "with {}\nselect a.k as id, count(*) as n from a group by {grouping}",
            import("a", "a", "k")
        );
        assert_eq!(findings_of(&sql), Vec::<String>::new(), "{grouping}");
        assert_eq!(
            result_keys(&sql),
            Some(vec!["id".to_string()]),
            "{grouping}"
        );
    }
}

#[test]
fn aggregate_without_group_by_is_reported() {
    let sql = format!(
        "with {}\nselect count(*) as n from a",
        import("a", "a", "k")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-group 2:8"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_group_whole()
    );
}

#[test]
fn window_without_the_key_is_reported() {
    let sql = format!(
        "with {}\nselect a.k, row_number() over (partition by a.m order by a.v) as r from a",
        import("a", "a", "k")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-window 2:13"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_window("`k`")
    );
}

#[test]
fn window_partitioned_by_the_key_is_fine() {
    let sql = format!(
        "with {}\nselect a.k, row_number() over (partition by a.k order by a.v) as r from a",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
}

#[test]
fn distinct_without_the_key_is_reported() {
    let sql = format!("with {}\nselect distinct a.m from a", import("a", "a", "k"));
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-group 2:8"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_group_distinct("`k`")
    );
    let with_key = format!(
        "with {}\nselect distinct a.k, a.m from a",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&with_key), Vec::<String>::new());
}

#[test]
fn limit_is_reported() {
    let sql = format!(
        "with {}\nselect a.k from a order by a.k limit 10",
        import("a", "a", "k")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-limit 2:38"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_limit(4)
    );
}

#[test]
fn union_part_without_a_filter_is_reported() {
    let sql = format!(
        "with {}\nselect k from a\nunion all\nselect k from raw.b",
        import("a", "a", "k")
    );
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-repeat 4:1"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_repeat_part("UNION")
    );
}

#[test]
fn union_all_of_filtered_parts_is_fine() {
    for operator in ["union all", "union"] {
        let sql = format!(
            "with {}, {}\nselect k from a\n{operator}\nselect k from b",
            import("a", "a", "k"),
            import("b", "b", "k")
        );
        assert_eq!(findings_of(&sql), Vec::<String>::new(), "{operator}");
        assert_eq!(result_keys(&sql), Some(vec!["k".to_string()]), "{operator}");
    }
    let sql = format!(
        "with {}, {}\nselect k, m from a\nunion\nselect p, k from b",
        import("a", "a", "k"),
        import("b", "b", "k")
    );
    assert_eq!(findings_of(&sql), ["chunk-group 3:1"]);
}

#[test]
fn filters_that_decide_no_rows_are_reported_on_the_model() {
    let sql = format!("with {}\nselect t.k from raw.a t", import("a", "a", "k"));
    let linted = lint_model(&sql);
    assert_eq!(rendered(&linted.report), ["chunk-repeat model"]);
    assert_eq!(
        linted.report.findings[0].message,
        crate::messages::chunk_repeat_model("m", 4)
    );
}

#[test]
fn key_survives_renames_and_stars_through_ctes() {
    let sql = format!(
        "with {}, renamed as (select k as id, v from a), passed as (select * from renamed)\n\
         select passed.id, count(*) as n from passed group by passed.id",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(result_keys(&sql), Some(vec!["id".to_string()]));
}

#[test]
fn key_lost_in_an_expression_stops_the_checks_without_a_finding() {
    let sql = format!(
        "with {}, computed as (select upper(k) as id, v from a)\n\
         select id, count(*) as n from computed group by id",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(not_checked(&sql), [NotCheckedKind::GroupWithoutKey]);
}

#[test]
fn subquery_over_filtered_rows_is_noted_not_reported() {
    let sql = format!(
        "with {}\nselect t.k from raw.b t where t.k in (select k from a)",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(not_checked(&sql), [NotCheckedKind::SubqueryOverChunkedRows]);
}

#[test]
fn filter_on_an_expression_is_noted_not_reported() {
    let sql = "with a as (select * from raw.a where (concat(k, m) is null or \
               crc32(concat(k, m)) % 4 = 0) /* dbt_chunk: concat(k, m) */)\n\
               select a.v, count(*) as n from a group by a.v";
    assert_eq!(findings_of(sql), Vec::<String>::new());
    assert_eq!(not_checked(sql), [NotCheckedKind::FilterOnExpression]);
    let in_an_or = format!(
        "with a as (select * from raw.a where (v > 1 or {}))\n\
         select a.v, count(*) as n from a group by a.v",
        tag("k")
    );
    assert_eq!(findings_of(&in_an_or), Vec::<String>::new());
    assert_eq!(not_checked(&in_an_or), [NotCheckedKind::FilterOutsideWhere]);
}

#[test]
fn filter_written_by_a_macro_is_found_by_its_tag() {
    let sql = "with a as (\n  select *\n  from raw.a\n  where v > 0\n    and \
               mod(crc32(`k`), 4) = 0   /* dbt_chunk: k */\n)\n\
               select a.m, count(*) as n from a group by a.m";
    assert_eq!(findings_of(sql), ["chunk-group 7:43"]);
    let untagged = "with a as (select * from raw.a where crc32(k) % 4 = 0)\n\
                    select a.m, count(*) as n from a group by a.m";
    assert_eq!(findings_of(untagged), ["chunk-no-key setting chunks"]);
}

#[test]
fn incremental_models_are_checked_in_their_first_build() {
    let first_build = format!(
        "with {}\nselect a.m, count(*) as n from a group by a.m",
        import("a", "a", "k")
    );
    let mut node = model("m", Materialization::Incremental, "select k, v from raw.a");
    node.config.chunks = Some(4);
    node.renders[1] = render(RenderVariant::FullRefresh, &first_build);
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), ["chunk-group 2:43"]);
    assert!(matches!(
        linted.report.findings[0].at,
        Place::Sql {
            variant: RenderVariant::FullRefresh,
            ..
        }
    ));
}

#[test]
fn models_without_chunks_are_not_checked() {
    let sql = format!(
        "with {}\nselect a.m, count(*) as n from a group by a.m",
        import("a", "a", "k")
    );
    let linted = lint_with_raw(vec![model("m", Materialization::Table, &sql)]);
    assert_eq!(rendered(&linted.report), Vec::<String>::new());
    let mut view = chunked("v", &sql);
    view.config.materialization = Materialization::View;
    assert_eq!(
        rendered(&lint_with_raw(vec![view]).report),
        Vec::<String>::new()
    );
}

#[test]
fn allowed_rules_are_dropped_and_counted() {
    let sql = format!(
        "with {}\nselect a.m, count(*) as n from a group by a.m",
        import("a", "a", "k")
    );
    let mut node = chunked("m", &sql);
    node.config.allowed_rules = vec!["chunk-group".to_string()];
    let linted = lint_with_raw(vec![node]);
    assert_eq!(rendered(&linted.report), Vec::<String>::new());
    assert_eq!(linted.report.allowed, 1);
    assert_eq!(linted.report.checked, 1);
}

#[test]
fn left_join_condition_carries_the_key_to_a_later_join() {
    let sql = format!(
        "with {}, {}\nselect a.k, c.x from a left join raw.b b on b.k = a.k \
         join c on c.x = b.k",
        import("a", "a", "k"),
        import("c", "c", "x")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
}

#[test]
fn left_join_condition_is_not_followed_from_the_kept_side() {
    let sql = format!(
        "with {}, {}\nselect a.k, c.x from a left join raw.b b on b.p = a.m and b.p = a.k \
         join c on c.x = a.m",
        import("a", "a", "k"),
        import("c", "c", "x")
    );
    assert_eq!(findings_of(&sql), ["chunk-join 2:79"]);
}

#[test]
fn filter_in_where_applies_to_its_input_before_the_joins() {
    let sql = format!(
        "with {}\nselect t.k, f.v from raw.a t left join f on f.k = t.k where {}",
        import("f", "a", "k"),
        tag("t.k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(result_keys(&sql), Some(vec!["k".to_string()]));
}

#[test]
fn filter_in_where_after_inner_joins_reaches_the_other_filtered_input() {
    let sql = format!(
        "with {}\nselect t.k, f.v from raw.a t join f on f.m = t.m where {}",
        import("f", "a", "k"),
        tag("t.k")
    );
    assert_eq!(findings_of(&sql), ["chunk-join 2:40"]);
}

#[test]
fn filter_on_the_null_filled_input_is_applied_after_the_join() {
    let sql = format!(
        "select a.k, x.k as c from raw.a a left join raw.c x on x.k = a.k where {}",
        tag("x.k")
    );
    assert_eq!(findings_of(&sql), Vec::<String>::new());
    assert_eq!(result_keys(&sql), Some(vec!["c".to_string()]));
}

#[test]
fn chunk_plan_not_checked_matches_the_golden() {
    let sql = format!(
        "with {},\n{}\nselect a.k\nfrom a\njoin b on b.k = a.k\njoin raw.c c on c.k = a.k\n\
         \n\n\n\n\n\n\nwhere a.m in (select m from a)",
        import("a", "a", "k"),
        import("b", "b", "k")
    );
    assert_eq!(sql.lines().nth(13), Some("where a.m in (select m from a)"));
    let linted = lint_model(&sql);
    let node = linted.snapshot.find_node("m").unwrap();
    let lineage = linted.lineage.find_node(&node.id).unwrap();
    let plan = describe_chunk_plan(node, lineage, &linted.snapshot);
    let line_of = |place: &Place| match place {
        Place::Sql { span, .. } => usize::try_from(span.start.line).ok(),
        _ => None,
    };
    let text = describe_chunk_plan_text(&plan, &line_of);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/lint/goldens/messages.md");
    let goldens = std::fs::read_to_string(path).unwrap();
    let golden = goldens
        .split("\n## chunk-plan-not-checked\n")
        .nth(1)
        .and_then(|section| section.split("```\n").nth(1))
        .unwrap()
        .trim_end();
    assert_eq!(text.trim_end().lines().last(), Some(golden));
}

/// Rule 3 of `errors.md`: nothing about what is not known. The unknown name is the
/// one problem.
#[test]
fn a_lint_says_nothing_about_a_join_with_an_unknown_column() {
    let joined = |condition: &str| {
        format!(
            "with {}, {}\nselect a.k, b.w from a join b on {condition}",
            import("a", "a", "k"),
            import("b", "b", "k")
        )
    };
    assert_eq!(findings_of(&joined("b.k = a.k")), Vec::<String>::new());
    assert_eq!(findings_of(&joined("b.kk = a.k")), Vec::<String>::new());
    assert_eq!(
        findings_of(&joined("b.k = a.kk and b.p = a.m")),
        Vec::<String>::new()
    );
    let grouped = format!(
        "with {}\nselect a.m, count(*) as n from a group by a.mm",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&grouped), Vec::<String>::new());
    let windowed = format!(
        "with {}\nselect a.k, row_number() over (partition by a.mm order by a.v) as r from a",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&windowed), Vec::<String>::new());
    let known_group = format!(
        "with {}\nselect a.m, count(*) as n from a group by a.m",
        import("a", "a", "k")
    );
    assert_eq!(findings_of(&known_group), ["chunk-group 2:43"]);
}
