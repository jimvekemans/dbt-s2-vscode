//! Convert to dbt Model: the tables a file names by hand, written as calls and proven.

use std::path::Path;

use s2_project::{NodeConfig, NodeId, NodeKind, ProjectNode};

use super::golden::{golden, golden_blocks};
use super::vault::Vault;
use crate::{
    Conversion, LeftTable, Refusal, Replaced, ScratchConversion, apply_edits,
    describe_conversion, describe_refusal, plan_convert, plan_convert_scratch,
};

const BY_NAME: &str = "models/marts/by_name.sql";

fn vault_with(file: &str, text: &str) -> Vault {
    Vault::rename_vault().with_files(&[(file, text)])
}

fn convert(vault: &Vault, file: &str) -> Result<Conversion, Refusal> {
    plan_convert(&vault.world(), Path::new(file))
}

/// The file with the edits of the conversion applied.
fn written(vault: &Vault, conversion: &Conversion, file: &str) -> String {
    apply_edits(vault.text(file), &conversion.changes.edits)
}

fn scratch(vault: &Vault, text: &str) -> Result<ScratchConversion, Refusal> {
    plan_convert_scratch(&vault.project, text)
}

fn refused(refusal: Refusal) -> String {
    describe_refusal(&refusal)
}

#[test]
fn a_model_read_by_its_table_name_is_written_as_ref() {
    let text = "select hub_customer_hkey, customer_bk\nfrom analytics.hub_customer\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select hub_customer_hkey, customer_bk\nfrom {{ ref('hub_customer') }}\n"
    );
    assert_eq!(
        conversion.replaced,
        Replaced {
            refs: 1,
            sources: 0
        }
    );
    assert!(conversion.left.is_empty());
    assert!(conversion.unknown_tables.is_empty());
    assert_eq!(
        conversion.changes.title,
        "Write 1 table of models/marts/by_name.sql as ref()"
    );
}

#[test]
fn a_table_of_a_source_is_written_as_source() {
    let text = "select hub_order_hkey, amount from raw_vault.sat_order\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select hub_order_hkey, amount from {{ source('raw', 'sat_order') }}\n"
    );
    assert_eq!(
        conversion.replaced,
        Replaced {
            refs: 0,
            sources: 1
        }
    );
    assert_eq!(
        conversion.changes.title,
        "Write 1 table of models/marts/by_name.sql as source()"
    );
}

#[test]
fn a_table_without_its_database_is_in_the_default_database() {
    let text = "select hub_customer_hkey from hub_customer\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select hub_customer_hkey from {{ ref('hub_customer') }}\n"
    );
}

#[test]
fn every_place_of_the_file_is_written_and_what_stands_between_them_stays() {
    let text = "with a as (\n    select * from `raw_vault`.`sat_order` -- the orders\n),\nb as (\n    select * from analytics.hub_customer as h\n    join analytics.sat_customer s using (hub_customer_hkey)\n    left join raw_vault.sat_order o on o.hub_order_hkey = h.hub_customer_hkey\n)\nselect * from a join b on true\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "with a as (\n    select * from {{ source('raw', 'sat_order') }} -- the orders\n),\nb as (\n    select * from {{ ref('hub_customer') }} as h\n    join {{ ref('sat_customer') }} s using (hub_customer_hkey)\n    left join {{ source('raw', 'sat_order') }} o on o.hub_order_hkey = h.hub_customer_hkey\n)\nselect * from a join b on true\n"
    );
    assert_eq!(
        conversion.replaced,
        Replaced {
            refs: 2,
            sources: 2
        }
    );
    assert_eq!(conversion.changes.edits.len(), 4);
}

#[test]
fn a_table_in_a_branch_only_one_variant_renders_is_written_too() {
    let text = "select hub_customer_hkey from {{ ref('hub_customer') }}\n{% if is_incremental() %}\nwhere hub_customer_hkey not in (select hub_customer_hkey from analytics.sat_customer)\n{% endif %}\n";
    let file = "models/raw_vault/incremental_copy.sql";
    let yaml = "version: 2\n\nmodels:\n  - name: incremental_copy\n    config:\n      materialized: incremental\n";
    let vault = Vault::rename_vault().with_files(&[
        (file, text),
        ("models/raw_vault/incremental_copy.yml", yaml),
    ]);
    let conversion = convert(&vault, file).unwrap();
    assert!(
        written(&vault, &conversion, file).contains("{{ ref('sat_customer') }})"),
        "{}",
        written(&vault, &conversion, file)
    );
    assert_eq!(conversion.replaced.refs, 1);
}

#[test]
fn a_place_jinja_wrote_is_left_alone() {
    let file = "models/marts/customer_orders_lost.sql";
    let vault = Vault::rename_vault();
    let conversion = convert(&vault, file).unwrap();
    assert!(conversion.changes.edits.is_empty());
    assert_eq!(conversion.replaced.total(), 0);
    let text = "select * from {{ ref('hub_customer') }} as h\njoin raw_vault.sat_order as o using (hub_customer_hkey)\n{{ without_ghost_customer() }}\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select * from {{ ref('hub_customer') }} as h\njoin {{ source('raw', 'sat_order') }} as o using (hub_customer_hkey)\n{{ without_ghost_customer() }}\n"
    );
    assert_eq!(conversion.changes.edits.len(), 1);
}

#[test]
fn a_place_whose_proof_does_not_hold_is_left_and_named() {
    let text = "select hub_customer_hkey\nfrom analytics.hub_customer as h\njoin RAW_VAULT.sat_order as o using (hub_customer_hkey)\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select hub_customer_hkey\nfrom {{ ref('hub_customer') }} as h\njoin RAW_VAULT.sat_order as o using (hub_customer_hkey)\n"
    );
    assert_eq!(
        conversion.replaced,
        Replaced {
            refs: 1,
            sources: 0
        }
    );
    assert_eq!(
        conversion.left,
        [LeftTable {
            written: "RAW_VAULT.sat_order".to_string(),
            line: 3,
            reason: "it would compile to other SQL".to_string(),
        }]
    );
}

#[test]
fn a_place_that_is_the_only_one_and_does_not_hold_leaves_the_file_as_it_is() {
    let text = "select * from RAW_VAULT.sat_order\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert!(conversion.changes.edits.is_empty());
    assert_eq!(conversion.left.len(), 1);
    assert_eq!(conversion.replaced.total(), 0);
}

#[test]
fn a_table_the_project_does_not_have_stays_and_is_named() {
    let text = "select * from archive.old_orders\njoin analytics.hub_customer using (a)\njoin orders using (b)\njoin archive.OLD_orders using (c)\njoin archive.old_orders using (d)\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select * from archive.old_orders\njoin {{ ref('hub_customer') }} using (a)\njoin orders using (b)\njoin archive.OLD_orders using (c)\njoin archive.old_orders using (d)\n"
    );
    // Once each, in the order they are read, a name with another case being the same.
    assert_eq!(
        conversion.unknown_tables,
        ["archive.old_orders", "analytics.orders"]
    );
}

#[test]
fn a_model_that_reads_no_table_by_hand_has_nothing_to_write() {
    let vault = Vault::rename_vault();
    let conversion = convert(&vault, "models/marts/customer_keys.sql").unwrap();
    assert!(conversion.changes.edits.is_empty());
    assert!(conversion.left.is_empty());
    assert_eq!(
        describe_conversion(&conversion.replaced, &conversion.left),
        golden("convert to model", 0).lines().nth(3).unwrap()
    );
}

#[test]
fn the_models_own_table_is_not_written_as_a_ref_to_itself() {
    let text = "select hub_customer_hkey from analytics.by_name union all select hub_customer_hkey from analytics.hub_customer\n";
    let vault = vault_with(BY_NAME, text);
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select hub_customer_hkey from analytics.by_name union all select hub_customer_hkey from {{ ref('hub_customer') }}\n"
    );
}

#[test]
fn a_seed_and_a_snapshot_are_read_through_ref() {
    let mut vault = vault_with(
        BY_NAME,
        "select * from analytics.country_seed join analytics.orders_history using (a)\n",
    );
    for (name, kind) in [
        ("country_seed", NodeKind::Seed),
        ("orders_history", NodeKind::Snapshot),
    ] {
        let id = NodeId(format!(
            "{}.rename_vault.{name}",
            match kind {
                NodeKind::Seed => "seed",
                _ => "snapshot",
            }
        ));
        let node = ProjectNode {
            id: id.clone(),
            kind,
            name: name.to_string(),
            relation: s2_catalog::RelationKey::new("analytics", name),
            file_path: None,
            yaml_path: None,
            depends_on: Vec::new(),
            declared_columns: Vec::new(),
            config: NodeConfig::default(),
            renders: Vec::new(),
            csv_header: None,
        };
        vault.project.snapshot.nodes.insert(id.clone(), node);
        vault.renderer.models.insert(
            id,
            super::renderer::ModelFacts {
                name: name.to_string(),
                chunks: None,
                incremental: false,
            },
        );
    }
    let conversion = convert(&vault, BY_NAME).unwrap();
    assert_eq!(
        written(&vault, &conversion, BY_NAME),
        "select * from {{ ref('country_seed') }} join {{ ref('orders_history') }} using (a)\n"
    );
    assert_eq!(conversion.replaced.refs, 2);
}

#[test]
fn a_file_that_is_no_model_is_refused_with_a_sentence() {
    let vault = Vault::rename_vault();
    for file in ["macros/import_chunked.sql", "models/marts/marts.yml"] {
        let said = refused(convert(&vault, file).unwrap_err());
        let expected = golden("convert to model", 2)
            .lines()
            .last()
            .unwrap()
            .replace("macros/import_chunked.sql", file);
        assert_eq!(said, expected);
    }
}

#[test]
fn the_answer_says_what_was_written_and_what_stayed() {
    let counts = golden("convert to model", 0);
    let say = |refs, sources| describe_conversion(&Replaced { refs, sources }, &[]);
    let expected: Vec<String> = vec![say(1, 0), say(0, 2), say(1, 2), say(0, 0)];
    assert_eq!(expected.join("\n"), counts);
    let left = [LeftTable {
        written: "RAW_VAULT.hub_customer".to_string(),
        line: 3,
        reason: "it would compile to other SQL".to_string(),
    }];
    assert_eq!(
        describe_conversion(
            &Replaced {
                refs: 1,
                sources: 0
            },
            &left
        ),
        golden("convert to model", 1)
    );
}

#[test]
fn many_places_left_are_named_up_to_three() {
    let left: Vec<LeftTable> = (1..=5)
        .map(|line| LeftTable {
            written: format!("db.t{line}"),
            line,
            reason: "it would compile to other SQL".to_string(),
        })
        .collect();
    assert_eq!(
        describe_conversion(&Replaced::default(), &left),
        "No table is written as ref() or source(). Left as written: db.t1 on line 1 (it would compile to other SQL), db.t2 on line 2 (it would compile to other SQL), db.t3 on line 3 (it would compile to other SQL), and 2 more."
    );
}

const SCRATCH: &str = "-- orders per customer\nselect s.hub_order_hkey, c.customer_bk\nfrom raw_vault.sat_order as s\njoin analytics.hub_customer as c on c.hub_customer_hkey = s.hub_order_hkey;\n";

#[test]
fn scratch_sql_becomes_the_text_of_a_model() {
    let vault = Vault::rename_vault();
    let conversion = scratch(&vault, SCRATCH).unwrap();
    assert_eq!(
        conversion.text,
        "-- orders per customer\nselect s.hub_order_hkey, c.customer_bk\nfrom {{ source('raw', 'sat_order') }} as s\njoin {{ ref('hub_customer') }} as c on c.hub_customer_hkey = s.hub_order_hkey\n"
    );
    assert_eq!(
        conversion.replaced,
        Replaced {
            refs: 1,
            sources: 1
        }
    );
    assert!(conversion.left.is_empty());
    assert!(conversion.unknown_tables.is_empty());
}

#[test]
fn a_closing_semicolon_goes_and_what_follows_it_stays() {
    let vault = Vault::rename_vault();
    let conversion = scratch(&vault, "select 1 as one; -- done\n").unwrap();
    assert_eq!(conversion.text, "select 1 as one -- done\n");
    let conversion = scratch(&vault, "select 1 as one\n").unwrap();
    assert_eq!(conversion.text, "select 1 as one\n");
    let conversion = scratch(&vault, "select 1 as one ;  \n\n").unwrap();
    assert_eq!(conversion.text, "select 1 as one\n");
}

#[test]
fn a_tag_the_scratch_file_has_stays_and_only_the_names_written_by_hand_change() {
    let vault = Vault::rename_vault();
    let text = "select * from {{ ref('hub_customer') }} as h\njoin raw_vault.sat_order using (hub_customer_hkey)\n";
    let conversion = scratch(&vault, text).unwrap();
    assert_eq!(
        conversion.text,
        "select * from {{ ref('hub_customer') }} as h\njoin {{ source('raw', 'sat_order') }} using (hub_customer_hkey)\n"
    );
    assert_eq!(conversion.replaced.total(), 1);
}

#[test]
fn scratch_tables_the_project_does_not_have_stay_and_are_named() {
    let vault = Vault::rename_vault();
    let text = "select * from archive.old_orders join raw_vault.sat_order using (a)\n";
    let conversion = scratch(&vault, text).unwrap();
    assert_eq!(
        conversion.text,
        "select * from archive.old_orders join {{ source('raw', 'sat_order') }} using (a)\n"
    );
    assert_eq!(conversion.unknown_tables, ["archive.old_orders"]);
}

#[test]
fn a_scratch_select_with_no_table_of_the_project_is_the_model_as_it_is() {
    let vault = Vault::rename_vault();
    let conversion =
        scratch(&vault, "select 1 as one from archive.old_orders;\n").unwrap();
    assert_eq!(conversion.text, "select 1 as one from archive.old_orders\n");
    assert_eq!(conversion.replaced.total(), 0);
    assert_eq!(conversion.unknown_tables, ["archive.old_orders"]);
}

#[test]
fn a_scratch_place_whose_proof_does_not_hold_stays_and_is_named() {
    let vault = Vault::rename_vault();
    let text = "select 1\nfrom RAW_VAULT.sat_order as o\njoin analytics.hub_customer as c on true\n";
    let conversion = scratch(&vault, text).unwrap();
    assert_eq!(
        conversion.text,
        "select 1\nfrom RAW_VAULT.sat_order as o\njoin {{ ref('hub_customer') }} as c on true\n"
    );
    assert_eq!(
        conversion.left,
        [LeftTable {
            written: "RAW_VAULT.sat_order".to_string(),
            line: 2,
            reason: "it would compile to other SQL".to_string(),
        }]
    );
}

#[test]
fn what_scratch_sql_cannot_be_made_a_model_of_is_refused_with_a_sentence() {
    let vault = Vault::rename_vault();
    let sentences = golden("convert to model", 2);
    let sentences: Vec<&str> = sentences.lines().collect();
    assert_eq!(sentences.len(), 6);
    let said = |text: &str| refused(scratch(&vault, text).unwrap_err());
    assert_eq!(said("-- nothing here\n"), sentences[0]);
    assert_eq!(said(""), sentences[0]);
    assert_eq!(said("select 1;\nselect 2;\n"), sentences[1]);
    assert_eq!(said("insert into t values (1);\n"), sentences[2]);
    assert_eq!(
        said("select 1;\n\nselect 2;\nselect 3\n"),
        sentences[1].replace('2', "3")
    );
    assert_eq!(said("select 1\nfrom where;\n"), sentences[3]);
    assert_eq!(said("select * from {{ ref('hub_customer'\n"), sentences[4]);
}

#[test]
fn a_statement_that_is_not_a_select_is_named_by_its_first_word() {
    let vault = Vault::rename_vault();
    for (text, word) in [
        ("create table t (a int);", "create"),
        ("  DELETE from t;", "delete"),
        ("-- note\ndrop table t", "drop"),
    ] {
        assert_eq!(
            refused(scratch(&vault, text).unwrap_err()),
            format!(
                "A model is one select, and this statement is not one: it starts with `{word}`."
            )
        );
    }
}

#[test]
fn the_sentences_of_convert_are_the_golden_ones() {
    assert_eq!(golden_blocks("convert to model").len(), 3);
}
