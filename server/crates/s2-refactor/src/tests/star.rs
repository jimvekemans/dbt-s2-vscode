//! A model that ends with `select * from final`, or with another `*`: what a rename of
//! a column it passes on changes, and what it refuses.

use std::collections::{BTreeMap, BTreeSet};

use super::column::rename_column;
use super::find::find_at;
use super::golden::{apply_change, golden};
use super::refuse::find_place;
use super::vault::Vault;
use crate::{
    ChangeSet, Refusal, Thing, describe_change_set, describe_refusal, plan_rename,
};

const GOLDEN: &str = "a column that a model passes on with `*`";
const MARTS_YML: &str = "models/marts/marts.yml";

/// A column of a relation, as a model reads it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ReadColumn {
    relation: String,
    column: String,
}

/// A column a model returns, and the columns it is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReturnedColumn {
    name: String,
    read_from: BTreeSet<ReadColumn>,
}

/// What each model returns, by the name of the model.
type Shape = BTreeMap<String, Vec<ReturnedColumn>>;

/// The new names of the columns a change renames: where models read them, and where
/// the models that own them return them.
struct NewNames {
    read: BTreeMap<ReadColumn, String>,
    returned: BTreeMap<ReadColumn, String>,
}

fn read_shape(vault: &Vault) -> Shape {
    let mut shape = Shape::new();
    for node in vault.project.snapshot.enabled_nodes() {
        let lineage = vault.project.lineage.find_node(&node.id);
        let Some(variant) = lineage.and_then(|lineage| lineage.variants.first()) else {
            continue;
        };
        let columns = variant.lineage.outputs.iter().map(describe_returned_column);
        shape.insert(node.name.clone(), columns.collect());
    }
    shape
}

fn describe_returned_column(output: &s2_lineage::OutputColumn) -> ReturnedColumn {
    let read_from = output.inputs.iter().map(|input| {
        let relation = &input.column.relation;
        ReadColumn {
            relation: format!("{}.{}", relation.database, relation.table),
            column: input.column.column.to_lowercase(),
        }
    });
    ReturnedColumn {
        name: output.name.to_lowercase(),
        read_from: read_from.collect(),
    }
}

fn gather_new_names(vault: &Vault, changes: &ChangeSet) -> NewNames {
    let nodes = &vault.project.snapshot.nodes;
    let mut names = NewNames {
        read: BTreeMap::new(),
        returned: BTreeMap::new(),
    };
    for renamed in &changes.renamed_columns {
        let Some(node) = nodes.get(&renamed.column.node) else {
            continue;
        };
        let column = renamed.column.column.to_lowercase();
        let new = renamed.new_name.to_lowercase();
        let relation = format!("{}.{}", node.relation.database, node.relation.table);
        let read = ReadColumn {
            relation,
            column: column.clone(),
        };
        let returned = ReadColumn {
            relation: node.name.clone(),
            column,
        };
        names.read.insert(read, new.clone());
        names.returned.insert(returned, new);
    }
    names
}

/// What a model returns before the change, with the renamed columns under their new names.
fn prepare_expected(
    model: &str,
    before: &[ReturnedColumn],
    names: &NewNames,
) -> Vec<ReturnedColumn> {
    let rename_read = |read: &ReadColumn| ReadColumn {
        relation: read.relation.clone(),
        column: names.read.get(read).unwrap_or(&read.column).clone(),
    };
    before
        .iter()
        .map(|column| {
            let returned = ReadColumn {
                relation: model.to_string(),
                column: column.name.clone(),
            };
            ReturnedColumn {
                name: names
                    .returned
                    .get(&returned)
                    .unwrap_or(&column.name)
                    .clone(),
                read_from: column.read_from.iter().map(rename_read).collect(),
            }
        })
        .collect()
}

fn check_yaml_lists_returned_columns(vault: &Vault) -> Result<(), String> {
    for node in vault.project.snapshot.enabled_nodes() {
        let lineage = vault.project.lineage.find_node(&node.id);
        let is_model = node.kind == s2_project::NodeKind::Model;
        for declared in &node.declared_columns {
            let returned = lineage
                .is_some_and(|lineage| lineage.find_column(&declared.name).is_some());
            if is_model && lineage.is_some() && !returned {
                return Err(format!(
                    "{}: the YAML lists {}, which it does not return",
                    node.name, declared.name
                ));
            }
        }
    }
    Ok(())
}

/// The project after the change reads what it read before: each model returns its columns
/// from the columns it read, the renamed ones under the new name, and no YAML entry lists
/// a column its model does not return.
fn check_same_after(vault: &Vault, changes: &ChangeSet) -> Result<(), String> {
    let names = gather_new_names(vault, changes);
    let after = apply_change(vault, changes);
    let now = read_shape(&after);
    for (model, before) in &read_shape(vault) {
        let expected = prepare_expected(model, before, &names);
        if now.get(model) != Some(&expected) {
            return Err(format!(
                "{model}: expected {expected:?}, read {:?}",
                now.get(model)
            ));
        }
    }
    check_yaml_lists_returned_columns(&after)
}

fn sentence(refusal: Result<ChangeSet, Refusal>) -> String {
    match refusal {
        Ok(changes) => panic!("not refused: {}", changes.title),
        Err(refusal) => describe_refusal(&refusal),
    }
}

fn hand_over(changes: Result<ChangeSet, Refusal>) -> ChangeSet {
    match changes {
        Ok(changes) => changes,
        Err(refusal) => panic!("{}", describe_refusal(&refusal)),
    }
}

/// What the edits of a file replace and why they are not the plain edit.
fn reasons<'c>(changes: &'c ChangeSet, file: &str) -> Vec<(&'c str, Option<&'c str>)> {
    changes
        .edits
        .iter()
        .filter(|edit| edit.file == std::path::Path::new(file))
        .map(|edit| (edit.old.as_str(), edit.reason.as_deref()))
        .collect()
}

#[test]
fn the_report_of_a_star_model_with_a_contract_is_the_golden() {
    let vault = Vault::rename_vault();
    let changes = hand_over(rename_column(
        &vault,
        "ref_country",
        "country_name",
        "title",
    ));
    assert_eq!(describe_change_set(&changes), golden(GOLDEN, 0));
    check_same_after(&vault, &changes).unwrap();
}

#[test]
fn the_constraint_of_a_model_lists_columns_that_follow() {
    let vault = Vault::rename_vault();
    let changes = hand_over(rename_column(
        &vault,
        "ref_country",
        "country_code",
        "iso_code",
    ));
    assert_eq!(
        reasons(&changes, MARTS_YML),
        [
            ("country_code", Some("constraint columns")),
            ("country_code", Some("column")),
        ]
    );
    check_same_after(&vault, &changes).unwrap();
}

#[test]
fn a_name_the_star_select_reads_from_its_cte_follows_the_column() {
    let vault = Vault::rename_vault();
    let changes =
        hand_over(rename_column(&vault, "country_ranked", "label", "caption"));
    assert_eq!(describe_change_set(&changes), golden(GOLDEN, 1));
    check_same_after(&vault, &changes).unwrap();

    // F2 on the `as` that writes the name finds the same column.
    let file = "models/marts/country_ranked.sql";
    let (line, column) = find_place(&vault, file, "as label", 0);
    let found = find_at(&vault, file, line, column + 3).unwrap();
    assert!(matches!(found.thing, Thing::Column(_)), "{:?}", found.thing);
    assert_eq!(
        plan_rename(&vault.world(), &found.thing, "caption").unwrap(),
        changes
    );
}

/// A model's SQL, and what it is a case of.
struct SqlCase {
    what: &'static str,
    sql: &'static str,
}

const STAR_SHAPES: &[SqlCase] = &[
    SqlCase {
        what: "a CTE that names the columns, then a star",
        sql: "with final as (\n    select hub_customer_hkey, customer_bk from {{ ref('hub_customer') }}\n)\nselect * from final\n",
    },
    SqlCase {
        what: "a CTE that is a star, then a star",
        sql: "with final as (\n    select * from {{ ref('hub_customer') }}\n)\nselect * from final\n",
    },
    SqlCase {
        what: "a star over a model",
        sql: "select * from {{ ref('hub_customer') }}\n",
    },
    SqlCase {
        what: "a star with a model's alias, and more items",
        sql: "select h.*, s.customer_name\nfrom {{ ref('hub_customer') }} as h\njoin {{ ref('sat_customer') }} as s on s.hub_customer_hkey = h.hub_customer_hkey\n",
    },
    SqlCase {
        what: "a chain of CTEs that are stars, read in the last select",
        sql: "with a as (select * from {{ ref('hub_customer') }}),\nb as (select a.*, 1 as one from a)\nselect * from b where hub_customer_hkey <> '' order by customer_bk\n",
    },
    SqlCase {
        what: "a window over the column and a star",
        sql: "select *, row_number() over (partition by customer_bk order by hub_customer_hkey) as rn\nfrom {{ ref('hub_customer') }}\n",
    },
    SqlCase {
        what: "a subquery that is a star",
        sql: "select * from (select * from {{ ref('hub_customer') }}) as t where t.hub_customer_hkey <> ''\n",
    },
    SqlCase {
        what: "a union of stars",
        sql: "select * from {{ ref('hub_customer') }}\nunion all\nselect * from {{ ref('customers_current') }}\n",
    },
];

#[test]
fn every_shape_that_ends_with_a_star_reads_the_same_after_a_rename() {
    for SqlCase { what, sql } in STAR_SHAPES {
        let vault = Vault::rename_vault().with_files(&[
            ("models/star/passes.sql", sql),
            (
                "models/star/reads.sql",
                "select hub_customer_hkey, customer_bk from {{ ref('passes') }}\n",
            ),
        ]);
        for (column, new) in [
            ("hub_customer_hkey", "customer_hkey"),
            ("customer_bk", "customer_number"),
        ] {
            let changes = match rename_column(&vault, "hub_customer", column, new) {
                Ok(changes) => changes,
                Err(refusal) => panic!("{what}: {}", describe_refusal(&refusal)),
            };
            if let Err(why) = check_same_after(&vault, &changes) {
                panic!("{what}, {column}: {why}");
            }
        }
    }
}

const NAMED_BY_AS: &[SqlCase] = &[
    SqlCase {
        what: "order by",
        sql: "with final as (select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }})\nselect * from final order by k\n",
    },
    SqlCase {
        what: "where",
        sql: "with a as (select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }})\nselect * from a where k <> ''\n",
    },
    SqlCase {
        what: "a CTE between that is a star",
        sql: "with a as (select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }}),\nb as (select * from a where k <> '')\nselect * from b\n",
    },
    SqlCase {
        what: "a qualified name and a window",
        sql: "with final as (select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }})\nselect final.*, row_number() over (partition by final.k order by customer_bk) as rn from final\n",
    },
    SqlCase {
        what: "a join on the name",
        sql: "with final as (select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }})\nselect * from final as f join {{ ref('sat_customer') }} as s on s.hub_customer_hkey = f.k\n",
    },
    SqlCase {
        what: "group by and having",
        sql: "with final as (select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }})\nselect * from final group by k, customer_bk having count(*) > 0\n",
    },
    SqlCase {
        what: "a subquery that is a star",
        sql: "select * from (select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }}) as t where t.k <> ''\n",
    },
    SqlCase {
        what: "the alias of the last select itself",
        sql: "select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }} order by k\n",
    },
];

#[test]
fn a_column_named_by_as_and_read_by_name_in_the_last_select_is_renamed_there_too() {
    for SqlCase { what, sql } in NAMED_BY_AS {
        let vault = Vault::rename_vault().with_files(&[
            ("models/star/named.sql", sql),
            (
                "models/star/reads.sql",
                "select k, customer_bk from {{ ref('named') }}\n",
            ),
        ]);
        let changes = match rename_column(&vault, "named", "k", "key_id") {
            Ok(changes) => changes,
            Err(refusal) => panic!("{what}: {}", describe_refusal(&refusal)),
        };
        if let Err(why) = check_same_after(&vault, &changes) {
            panic!("{what}: {why}");
        }
    }
}

#[test]
fn a_column_a_star_passes_on_over_a_source_follows_into_the_yaml_of_the_model() {
    let vault = Vault::rename_vault().with_files(&[
        (
            "models/star/from_source.sql",
            "select * from {{ source('raw', 'countries') }}\n",
        ),
        (
            "models/star/from_source.yml",
            "version: 2\n\nmodels:\n  - name: from_source\n    constraints:\n      - type: primary_key\n        columns: [country_code]\n    columns:\n      - name: country_code\n        data_tests:\n          - unique\n      - name: country_name\n",
        ),
    ]);
    let world = vault.world();
    let thing = crate::find_column(&world, "raw.countries", "country_name").unwrap();
    let changes = hand_over(plan_rename(&world, &thing, "title"));
    assert_eq!(
        reasons(&changes, "models/star/from_source.yml"),
        [("country_name", Some("column"))]
    );
    check_same_after(&vault, &changes).unwrap();
    let thing = crate::find_column(&world, "raw.countries", "country_code").unwrap();
    let changes = hand_over(plan_rename(&world, &thing, "iso_code"));
    assert_eq!(
        reasons(&changes, "models/star/from_source.yml"),
        [
            ("country_code", Some("constraint columns")),
            ("country_code", Some("column")),
        ]
    );
    check_same_after(&vault, &changes).unwrap();
}

#[test]
fn a_subquery_without_a_name_keeps_the_names_the_select_around_it_reads() {
    let shapes = [
        "select * from (\n    select hub_customer_hkey, customer_bk, row_number() over (partition by customer_bk order by dv_load_ts desc) as rn\n    from {{ ref('hub_customer') }}\n) where rn = 1\n",
        "with final as (\n    select * from (select hub_customer_hkey, customer_bk from {{ ref('hub_customer') }}) where hub_customer_hkey <> ''\n)\nselect * from final\n",
    ];
    for sql in shapes {
        let vault = Vault::rename_vault().with_files(&[
            ("models/star/deduped.sql", sql),
            (
                "models/star/reads.sql",
                "select hub_customer_hkey, customer_bk from {{ ref('deduped') }}\n",
            ),
        ]);
        let changes = hand_over(rename_column(
            &vault,
            "hub_customer",
            "hub_customer_hkey",
            "customer_hkey",
        ));
        check_same_after(&vault, &changes).unwrap();
        assert_eq!(
            reasons(&changes, "models/star/deduped.sql"),
            [("hub_customer_hkey", Some("the subquery keeps its column"))],
            "{sql}"
        );
    }
}

#[test]
fn two_columns_with_one_name_are_refused_with_the_place_of_the_second() {
    let vault = Vault::rename_vault().with_files(&[(
        "models/star/two.sql",
        "select h.*, s.customer_name as customer_number\nfrom {{ ref('hub_customer') }} as h\njoin {{ ref('sat_customer') }} as s on s.hub_customer_hkey = h.hub_customer_hkey\n",
    )]);
    let refused =
        rename_column(&vault, "hub_customer", "customer_bk", "customer_number");
    assert_eq!(
        sentence(refused),
        "After the rename, two would return two columns named customer_number, the second at models/star/two.sql:1:13."
    );
}

#[test]
fn a_star_over_a_using_join_is_refused_with_the_join_and_why() {
    let vault = Vault::rename_vault().with_files(&[(
        "models/star/joined.sql",
        "select * from {{ ref('customers_current') }} as a join {{ ref('sat_customer') }} as s using (hub_customer_hkey)\n",
    )]);
    let (line, column) =
        find_place(&vault, "models/star/joined.sql", "hub_customer_hkey)", 0);
    let refused =
        rename_column(&vault, "hub_customer", "hub_customer_hkey", "customer_hkey");
    assert_eq!(
        sentence(refused),
        format!(
            "joined returns hub_customer_hkey once through a * over the join using (hub_customer_hkey) at models/star/joined.sql:{line}:{column}: after the rename the join needs on, and joined would return two columns."
        )
    );
}

const FINAL_OF: &str = "{% macro final_of(source, key) -%}\nfinal as (\n    select {{ key }}, customer_bk from {{ source }}\n)\n{%- endmacro %}\n";

#[test]
fn a_column_a_macro_passes_on_in_the_last_cte_is_renamed_where_the_file_names_it() {
    let vault = Vault::rename_vault().with_files(&[
        ("macros/final_of.sql", FINAL_OF),
        (
            "models/star/macro_final.sql",
            "with prep as (\n    select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }}\n),\n{{ final_of('prep', 'k') }}\nselect * from final\n",
        ),
        (
            "models/star/reads.sql",
            "select k, customer_bk from {{ ref('macro_final') }}\n",
        ),
    ]);
    let changes = hand_over(rename_column(&vault, "macro_final", "k", "key_id"));
    assert_eq!(
        reasons(&changes, "models/star/macro_final.sql"),
        [("k", None), ("k", Some("argument of final_of"))]
    );
    assert_eq!(
        reasons(&changes, "models/star/reads.sql"),
        [("k", Some("reads keeps its column"))]
    );
    assert!(changes.by_hand.is_empty());
    check_same_after(&vault, &changes).unwrap();
}

#[test]
fn a_macro_that_writes_the_name_itself_is_listed_to_change_by_hand() {
    let vault = Vault::rename_vault().with_files(&[
        (
            "macros/final_k.sql",
            "{% macro final_k(source) -%}\nfinal as (\n    select k, customer_bk from {{ source }}\n)\n{%- endmacro %}\n",
        ),
        (
            "models/star/macro_final.sql",
            "with prep as (\n    select hub_customer_hkey as k, customer_bk from {{ ref('hub_customer') }}\n),\n{{ final_k('prep') }}\nselect * from final\n",
        ),
    ]);
    let changes = hand_over(rename_column(&vault, "macro_final", "k", "key_id"));
    assert_eq!(
        reasons(&changes, "models/star/macro_final.sql"),
        [("k", None)]
    );
    let places: Vec<(String, u64)> = changes
        .by_hand
        .iter()
        .map(|place| (place.file.display().to_string(), place.at.line))
        .collect();
    assert_eq!(places, [("models/star/macro_final.sql".to_string(), 4)]);
    assert!(
        changes.by_hand[0]
            .reason
            .starts_with("{{ final_k('prep') }} writes k here"),
        "{}",
        changes.by_hand[0].reason
    );
}

#[test]
fn a_union_of_two_models_that_name_a_column_alike_follows_the_rename_of_one() {
    let vault = Vault::rename_vault().with_files(&[
        (
            "models/star/both.sql",
            "with a as (select hub_customer_hkey from {{ ref('hub_customer') }}),\nb as (select hub_customer_hkey from {{ ref('link_customer_order') }}),\nfinal as (select * from a union all select * from b)\nselect * from final\n",
        ),
        (
            "models/star/reads.sql",
            "select hub_customer_hkey from {{ ref('both') }}\n",
        ),
    ]);
    let changes = hand_over(rename_column(
        &vault,
        "hub_customer",
        "hub_customer_hkey",
        "customer_hkey",
    ));
    check_same_after(&vault, &changes).unwrap();
}
