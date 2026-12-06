//! The lint of a model shaped like the slowest one of a real project: a wide union.

use std::time::{Duration, Instant};

use super::*;

/// 5 CTEs, one window, then 22 selects joined by 21 `union all`s, each with a join
/// and two `case` expressions; rebuilt in chunks.
pub(crate) fn wide_union() -> String {
    let mut sql = String::from("with ");
    for cte in 1..=5 {
        let window = match cte {
            1 => ", row_number() over (partition by a.k order by a.m) as rn",
            _ => "",
        };
        sql.push_str(&format!(
            "c{cte} as (select a.k, a.m, b.p{window} from raw.a a join raw.b b on a.k = b.k {}),\n",
            chunk_where("a.k")
        ));
    }
    sql.truncate(sql.len() - 2);
    sql.push('\n');
    let branches: Vec<String> = (1..=22)
        .map(|branch| {
            let cte = branch % 5 + 1;
            let plain: Vec<String> = (0..52)
                .map(|column| format!("t.m + {column} as m{column}"))
                .collect();
            format!(
                "select t.k, case when t.m > {branch} then 'x' else 'y' end as label, \
                 case when t.p = {branch} then 1 else 0 end as flag, x.x, {} \
                 from c{cte} t join raw.c x on x.k = t.k",
                plain.join(", ")
            )
        })
        .collect();
    sql.push_str(&branches.join("\nunion all\n"));
    sql
}

fn time<T>(step: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let result = step();
    (result, started.elapsed())
}

#[test]
fn lint_of_a_wide_union_is_fast() {
    let mut nodes = raw_tables();
    nodes.push(chunked("wide", &wide_union()));
    for reader in 0..300 {
        let sql = format!(
            "select a.k, a.m, a.v from raw.a a join raw.b b on a.k = b.k where a.m > {reader}"
        );
        nodes.push(model(
            &format!("reader_{reader}"),
            Materialization::Table,
            &sql,
        ));
    }
    let snapshot = snapshot(nodes);
    let mut catalog = gather_declared_schemas(&snapshot, SourceColumns::Complete);
    let lineage = build_project_lineage(&snapshot, &mut catalog);
    let node = &snapshot.nodes[&NodeId("model.p.wide".to_string())];
    let found = lineage.find_node(&node.id).unwrap();
    assert!(is_traced(found));
    let coverage = lineage.summarize_coverage(&snapshot);
    let (_, chunks) = time(|| crate::chunks::check_chunks(node, found, &snapshot));
    let (_, setup) = time(|| crate::settings::check_chunk_setup(node, found));
    let (_, keys) = time(|| crate::settings::check_key_columns(node, found));
    let (_, contract) = time(|| crate::columns::check_contract(node, found));
    let (_, stars) =
        time(|| crate::columns::check_select_stars(node, found, &snapshot, &lineage));
    let (_, yaml) =
        time(|| crate::columns::check_yaml_columns(&snapshot, &coverage, &lineage));
    let (_, shard) = time(|| crate::shard::check_shard_keys(&snapshot, &lineage));
    let (_, plan) = time(|| describe_chunk_plan(node, found, &snapshot));
    let (_, whole) =
        time(|| check_project(&snapshot, &lineage, &coverage, &LintOptions::default()));
    let mut swapped = lineage.clone();
    let (_, swap) = time(|| {
        let saved = swapped.replace_node(found.clone()).unwrap();
        swapped.replace_node(saved);
    });
    println!(
        "    lint of a wide union: {whole:?} (chunks {chunks:?}, chunk setup {setup:?}, \
         key columns {keys:?}, contract {contract:?}, stars {stars:?}, yaml {yaml:?}, \
         shard keys {shard:?}), swap in and out {swap:?}, chunk plan {plan:?}"
    );
    // A debug build; the release build is several times faster.
    let lint_step = whole + plan + swap;
    assert!(lint_step < Duration::from_millis(100), "{lint_step:?}");
}
