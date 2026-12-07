//! `shard-key`: joins on tables, counted across the project.

use s2_project::TableKind;

use super::*;

fn keyed_table(name: &str, sql: &str, shard_key: &[&str]) -> ProjectNode {
    let mut node = model(name, Materialization::Table, sql);
    node.config.shard_key = shard_key.iter().map(|column| column.to_string()).collect();
    node
}

/// `t (id, cid)` sharded on `id`, and `u1`..`u3 (cid, w)` sharded on `cid`.
fn tables(t_shard_key: &[&str]) -> Vec<ProjectNode> {
    let mut nodes = raw_tables();
    nodes.push(keyed_table(
        "t",
        "select k as id, m as cid from raw.a",
        t_shard_key,
    ));
    for name in ["u1", "u2", "u3"] {
        nodes.push(keyed_table(name, "select k as cid, w from raw.b", &["cid"]));
    }
    nodes
}

/// A view that joins `t` to another table on `t.<t_column> = o.<column>`.
fn joining(name: &str, other: &str, t_column: &str, column: &str) -> ProjectNode {
    let sql = format!(
        "select t.id, o.{column} as other\nfrom analytics.t t\n\
         join analytics.{other} o on o.{column} = t.{t_column}"
    );
    model(name, Materialization::View, &sql)
}

fn shard_findings(linted: &Linted) -> Vec<&Finding> {
    linted
        .report
        .findings
        .iter()
        .filter(|finding| finding.rule == Rule::ShardKey)
        .collect()
}

#[test]
fn joins_on_another_column_than_the_shard_key_are_counted() {
    let mut nodes = tables(&["id"]);
    nodes.push(joining("j1", "u1", "cid", "cid"));
    nodes.push(joining("j2", "u2", "cid", "cid"));
    nodes.push(joining("j3", "u3", "cid", "cid"));
    let linted = lint(nodes);
    let found = shard_findings(&linted);
    assert_eq!(found.len(), 1, "{found:#?}");
    let finding = found[0];
    assert_eq!(finding.node, NodeId("model.p.t".to_string()));
    assert_eq!(render_place(&finding.at), "setting shard_key");
    assert_eq!(
        finding.message,
        "None of the 3 joins with `t` uses its shard key (`id`), so SingleStore moves \
         rows between partitions for each of them. 3 of them match `cid` with the other \
         table's shard key: `shard_key: cid` would keep those joins on one partition."
    );
    let related: Vec<String> = finding
        .related
        .iter()
        .map(|related| {
            format!(
                "{} {} {}",
                related.node.0,
                render_place(&related.place),
                related.message
            )
        })
        .collect();
    assert_eq!(
        related,
        [
            "model.p.j1 3:24 `cid`, the shard key of `u1`",
            "model.p.j2 3:24 `cid`, the shard key of `u2`",
            "model.p.j3 3:24 `cid`, the shard key of `u3`",
        ]
    );
}

#[test]
fn joins_through_views_count_for_the_table_under_them() {
    let mut nodes = tables(&["id"]);
    nodes.push(model(
        "tv",
        Materialization::View,
        "select * from analytics.t",
    ));
    nodes.push(model(
        "through_view",
        Materialization::View,
        "select x.id from analytics.tv x join analytics.u1 o on o.cid = x.cid",
    ));
    nodes.push(joining("j2", "u2", "cid", "cid"));
    nodes.push(joining("j3", "u3", "cid", "cid"));
    let linted = lint(nodes);
    let found = shard_findings(&linted);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.starts_with("None of the 3 joins with `t`"));
    assert_eq!(found[0].related[0].node.0, "model.p.j2");
    assert_eq!(found[0].related[2].node.0, "model.p.through_view");
}

#[test]
fn local_joins_hold_the_hint_back() {
    let mut nodes = tables(&["id"]);
    nodes.push(keyed_table("w", "select k as id from raw.c", &["id"]));
    nodes.push(joining("j1", "u1", "cid", "cid"));
    nodes.push(joining("j2", "u2", "cid", "cid"));
    nodes.push(joining("j3", "u3", "cid", "cid"));
    nodes.push(joining("l1", "w", "id", "id"));
    let linted = lint(nodes.clone());
    let found = shard_findings(&linted);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].message,
        "1 of the 4 joins with `t` uses its shard key (`id`). 3 match `cid` with the \
         other table's shard key: `shard_key: cid` would keep those joins on one \
         partition instead."
    );
    nodes.push(joining("l2", "w", "id", "id"));
    assert!(shard_findings(&lint(nodes)).is_empty());
}

#[test]
fn fewer_than_three_joins_give_no_hint() {
    let mut nodes = tables(&["id"]);
    nodes.push(joining("j1", "u1", "cid", "cid"));
    nodes.push(joining("j2", "u2", "cid", "cid"));
    assert!(shard_findings(&lint(nodes)).is_empty());
}

#[test]
fn reference_tables_and_sources_are_left_out() {
    let mut nodes = tables(&["id"]);
    let mut reference = keyed_table("r", "select k as cid from raw.b", &[]);
    reference.config.table_kind = TableKind::Reference;
    reference.config.primary_key = vec!["cid".to_string()];
    nodes.push(reference);
    for name in ["j1", "j2", "j3"] {
        nodes.push(joining(name, "r", "cid", "cid"));
    }
    for name in ["s1", "s2", "s3"] {
        let sql = "select t.id from analytics.t t join raw.b o on o.k = t.cid";
        nodes.push(model(name, Materialization::View, sql));
    }
    assert!(shard_findings(&lint(nodes)).is_empty());
}

#[test]
fn table_without_a_shard_key_gets_its_own_text() {
    let mut nodes = tables(&[]);
    nodes.push(joining("j1", "u1", "cid", "cid"));
    nodes.push(joining("j2", "u2", "cid", "cid"));
    nodes.push(joining("j3", "u3", "cid", "cid"));
    nodes.push(keyed_table("w", "select k as id from raw.c", &["id"]));
    nodes.push(joining("other", "w", "id", "id"));
    let linted = lint(nodes);
    let found = shard_findings(&linted);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(render_place(&found[0].at), "model");
    assert_eq!(
        found[0].message,
        "`t` has no shard key, so its rows are spread at random and none of the 4 joins \
         with it stays on one partition. 3 of them match `cid` with the other table's \
         shard key: `shard_key: cid` would keep those joins on one partition. (1 matches \
         `id`.)"
    );
}

#[test]
fn a_table_whose_shard_key_the_environment_set_is_left_out_of_the_counts() {
    let mut nodes = tables(&[]);
    nodes.push(joining("j1", "u1", "cid", "cid"));
    nodes.push(joining("j2", "u2", "cid", "cid"));
    nodes.push(joining("j3", "u3", "cid", "cid"));
    assert_eq!(shard_findings(&lint(nodes.clone())).len(), 1);
    let table = nodes.iter_mut().find(|node| node.name == "t").unwrap();
    table
        .config
        .from_environment
        .insert("shard_key".to_string(), None);
    assert!(shard_findings(&lint(nodes)).is_empty());
}
