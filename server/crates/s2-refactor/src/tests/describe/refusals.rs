//! What is refused, and the sentence each refusal says.

use super::*;

const BRACES: &str = "version: 2\n\nmodels:\n  - {name: braced, description: x, columns: [{name: hub_customer_hkey}]}\n";
const BRACKETS: &str = "version: 2\n\nmodels:\n  - name: bracketed\n    columns: [{name: hub_customer_hkey}, {name: customer_bk}]\n";
const ANCHORS: &str = "version: 2\n\nx-base: &base\n  description: shared\n\nmodels:\n  - name: anchored\n    <<: *base\n    columns:\n      - name: hub_customer_hkey\n";
const KEYS: &str =
    "select hub_customer_hkey, customer_bk from {{ ref('hub_customer') }}\n";

fn with_model(name: &str, yaml: &str) -> Vault {
    let sql = format!("models/marts/{name}.sql");
    let file = format!("models/marts/{}", yaml_file_of(name));
    Vault::rename_vault().with_files(&[(sql.as_str(), KEYS), (file.as_str(), yaml)])
}

fn yaml_file_of(name: &str) -> &'static str {
    match name {
        "braced" => "braces.yml",
        "bracketed" => "brackets.yml",
        "anchored" => "anchors.yml",
        "listed" => "lists.yml",
        other => panic!("no file for {other}"),
    }
}

fn refused_line(index: usize) -> String {
    golden("describe", 4)
        .lines()
        .nth(index)
        .unwrap()
        .to_string()
}

#[test]
fn an_entry_in_braces_is_refused_and_reads_as_not_editable() {
    let vault = with_model("braced", BRACES);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(refusal_of(&vault, "braced", &typed), refused_line(0));
    let found = read(&vault, "braced");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(0))
    );
    assert!(found.entry.is_some());
}

#[test]
fn columns_in_brackets_or_braces_are_refused() {
    let vault = with_model("bracketed", BRACKETS);
    let typed = wanted(None, &[("customer_bk", "New.")]);
    assert_eq!(refusal_of(&vault, "bracketed", &typed), refused_line(1));
    let found = read(&vault, "bracketed");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(1))
    );
    let one_in_braces = "version: 2\n\nmodels:\n  - name: bracketed\n    columns:\n      - name: hub_customer_hkey\n      - {name: customer_bk}\n";
    let vault = with_model("bracketed", one_in_braces);
    assert_eq!(refusal_of(&vault, "bracketed", &typed), refused_line(1));
}

#[test]
fn an_anchor_or_an_alias_in_the_entry_is_refused() {
    let vault = with_model("anchored", ANCHORS);
    let typed = wanted(None, &[("hub_customer_hkey", "New.")]);
    assert_eq!(refusal_of(&vault, "anchored", &typed), refused_line(2));
    // An anchor outside the entry is no reason to refuse.
    let outside = ANCHORS.replace("    <<: *base\n", "");
    let vault = with_model("anchored", &outside);
    assert!(plan(&vault, "anchored", &typed).is_ok());
}

/// The files of a vault, one of which is a link to a file outside the project.
struct Linking<'v> {
    vault: &'v Vault,
    link: &'static str,
}

impl ProjectFiles for Linking<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        self.vault.read_file(path)
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.vault.list_files()
    }

    fn links_outside(&self, path: &Path) -> bool {
        path == Path::new(self.link)
    }
}

#[test]
fn a_file_that_is_a_link_out_of_the_project_is_refused() {
    let vault = with_model("listed", "version: 2\n\nmodels:\n  - name: listed\n");
    let files = Linking {
        vault: &vault,
        link: "models/marts/lists.yml",
    };
    let world = World {
        files: &files,
        ..vault.world()
    };
    let linked = refused_line(3).replace("linked.yml", "lists.yml");
    let typed = wanted(Some("New."), &[]);
    let refusal = plan_describe(&world, &model_id("listed"), &typed).unwrap_err();
    assert_eq!(describe_refusal(&refusal), linked);
    let found = read_descriptions(&world, &model_id("listed")).unwrap();
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(linked)
    );
    // The folder of a file to create is a link as well.
    let folder = Linking {
        vault: &vault,
        link: "models/marts",
    };
    let world = World {
        files: &folder,
        ..vault.world()
    };
    let refusal =
        plan_describe(&world, &model_id("customer_keys"), &typed).unwrap_err();
    assert_eq!(
        describe_refusal(&refusal),
        refused_line(3).replace("linked.yml", "customer_keys.yml")
    );
}

#[test]
fn a_list_of_models_in_brackets_cannot_take_a_new_entry() {
    let vault = Vault::rename_vault()
        .without_files(&[
            "models/marts/marts.yml",
            "models/marts/customers_current.yml",
        ])
        .with_files(&[
            ("models/marts/listed.sql", KEYS),
            (
                "models/marts/lists.yml",
                "version: 2\n\nmodels: [{name: other}]\n",
            ),
        ]);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(refusal_of(&vault, "listed", &typed), refused_line(4));
    let found = read(&vault, "listed");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(4))
    );
}

#[test]
fn a_file_named_like_the_model_that_is_in_the_way_is_refused() {
    let vault = Vault::rename_vault()
        .with_files(&[("models/marts/customer_keys.yml", "version: 2\n")]);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(refusal_of(&vault, "customer_keys", &typed), refused_line(5));
    let found = read(&vault, "customer_keys");
    assert_eq!(
        found.not_editable.as_ref().map(ToString::to_string),
        Some(refused_line(5))
    );
    assert!(!found.creates_file);
}

#[test]
fn a_column_that_is_neither_returned_nor_listed_is_refused_and_one_that_is_either_is_not()
 {
    let vault = Vault::rename_vault();
    let typed = wanted(None, &[("nobody", "New.")]);
    assert_eq!(
        refusal_of(&vault, "customer_orders", &typed),
        refused_line(6)
    );
    // Even with nothing to write for it.
    let empty = wanted(None, &[("nobody", "")]);
    assert_eq!(
        refusal_of(&vault, "customer_orders", &empty),
        refused_line(6)
    );
    // Returned, not listed: written. Listed, not returned: also written.
    let listed_only = "version: 2\n\nmodels:\n  - name: described\n    columns:\n      - name: gone\n";
    let vault = described(listed_only);
    let typed = wanted(None, &[("gone", "Still listed."), ("a", "Returned.")]);
    assert!(plan(&vault, "described", &typed).is_ok());
}

#[test]
fn a_column_named_twice_is_refused() {
    let vault = Vault::rename_vault();
    for second in ["hub_customer_hkey", "HUB_CUSTOMER_HKEY"] {
        let typed = wanted(None, &[("hub_customer_hkey", "One."), (second, "Two.")]);
        assert_eq!(
            refusal_of(&vault, "hub_customer", &typed),
            refused_line(7),
            "{second}"
        );
    }
}

#[test]
fn a_description_written_with_jinja_cannot_be_changed_but_can_be_left_as_it_is() {
    let yaml = entry_with(
        "    description: \"{{ doc('whole') }}\"\n",
        "        description: \"{{ doc('key') }}\"\n",
    );
    let mut vault = described(&yaml);
    let node = vault
        .project
        .snapshot
        .nodes
        .get_mut(&model_id("described"))
        .unwrap();
    node.declared_columns[0].description = "The key.".to_string();
    let in_the_file = |line: String| line.replace(HUB, DESCRIBED);
    let typed = wanted(Some("New."), &[]);
    assert_eq!(
        refusal_of(&vault, "described", &typed),
        in_the_file(refused_line(8).replace("of hub_customer is", "of described is"))
    );
    let typed = wanted(None, &[("a", "New.")]);
    assert_eq!(
        refusal_of(&vault, "described", &typed),
        in_the_file(refused_line(9).replace("of customer_bk is", "of a is"))
    );
    // What is shown is what is sent back unchanged: no edit, no refusal.
    let same = wanted(Some("{{ doc('whole') }}"), &[("a", "The key.")]);
    let changes = plan(&vault, "described", &same).unwrap();
    assert!(changes.edits.is_empty());
}

#[test]
fn a_description_over_eight_kilobytes_or_with_a_control_character_is_refused() {
    let vault = Vault::rename_vault();
    let fits = "é".repeat(4096);
    assert_eq!(fits.len(), 8192);
    assert!(
        plan(
            &vault,
            "hub_customer",
            &wanted(None, &[("customer_bk", &fits)])
        )
        .is_ok()
    );
    let over = format!("{fits}x");
    assert_eq!(
        refusal_of(
            &vault,
            "hub_customer",
            &wanted(None, &[("customer_bk", &over)])
        ),
        refused_line(10)
    );
    for text in ["a\u{0}b", "a\rb", "a\u{7f}b", "a\u{1b}[0m", "a\u{85}b"] {
        assert_eq!(
            refusal_of(
                &vault,
                "hub_customer",
                &wanted(None, &[("customer_bk", text)])
            ),
            refused_line(11),
            "{text:?}"
        );
    }
    let model_too = refusal_of(&vault, "hub_customer", &wanted(Some(&over), &[]));
    assert_eq!(
        model_too,
        refused_line(10).replace("customer_bk", "hub_customer")
    );
    assert!(
        plan(
            &vault,
            "hub_customer",
            &wanted(Some("tab\tand\nline feed"), &[])
        )
        .is_ok()
    );
}

#[test]
fn more_than_two_thousand_columns_are_refused() {
    let vault = Vault::rename_vault();
    let names: Vec<String> = (0..2001).map(|index| format!("c{index}")).collect();
    let columns: Vec<(&str, &str)> =
        names.iter().map(|name| (name.as_str(), "x")).collect();
    assert_eq!(
        refusal_of(&vault, "hub_customer", &wanted(None, &columns)),
        refused_line(12)
    );
    // Two thousand are not too many: they are only columns that nobody returns.
    let said = refusal_of(&vault, "hub_customer", &wanted(None, &columns[..2000]));
    assert!(said.ends_with("does not list it."), "{said}");
}

#[test]
fn a_column_name_that_is_not_one_plain_line_is_refused() {
    let vault = Vault::rename_vault();
    for name in ["a\nb", "", " a", "a ", "a\u{7}"] {
        let said = refusal_of(&vault, "hub_customer", &wanted(None, &[(name, "x")]));
        assert_eq!(
            said,
            format!("The column name {name:?} is not one plain line of text."),
            "{name:?}"
        );
    }
    assert_eq!(
        refusal_of(&vault, "hub_customer", &wanted(None, &[("a\nb", "x")])),
        refused_line(13)
    );
}

#[test]
fn a_node_that_is_no_model_of_the_project_is_refused_when_planning() {
    let vault = Vault::rename_vault();
    let typed = wanted(Some("x"), &[]);
    let source = format!("source.{}.raw.hub_customer", crate::tests::vault::PROJECT);
    let nowhere = format!("model.{}.nowhere", crate::tests::vault::PROJECT);
    for node in [source, nowhere.clone()] {
        let refusal =
            plan_describe(&vault.world(), &s2_project::NodeId(node.clone()), &typed)
                .unwrap_err();
        assert!(describe_refusal(&refusal).starts_with(&node), "{node}");
    }
    let refusal = plan_describe(&vault.world(), &s2_project::NodeId(nowhere), &typed)
        .unwrap_err();
    assert_eq!(describe_refusal(&refusal), refused_line(14));
}

#[test]
fn the_sentences_of_the_refusals_are_the_golden_ones() {
    assert_eq!(golden_blocks("describe").len(), 5);
    assert_eq!(golden("describe", 4).lines().count(), 15);
}

#[test]
fn splices_that_share_text_are_found_out() {
    use crate::splice::{Splice, has_overlap};
    use s2_sql::TextSpan;
    let at = |from: usize, to: usize| Splice {
        span: TextSpan::new(from, to),
        text: String::new(),
    };
    assert!(!has_overlap(&[at(0, 3), at(3, 5), at(5, 5), at(5, 9)]));
    assert!(has_overlap(&[at(0, 4), at(3, 5)]));
    assert!(has_overlap(&[at(2, 8), at(4, 4)]));
}

#[test]
fn an_entry_dbt_reads_and_these_lines_do_not_show_is_never_written_a_second_time() {
    // `name:` is not the first key: dbt reads the entry, the line reader does not find it.
    let yaml = "version: 2\n\nmodels:\n  - description: written before the name\n    name: described\n    columns:\n      - name: a\n";
    let mut vault = described(yaml);
    let node = vault.project.snapshot.nodes.get_mut(&model_id("described"));
    node.expect("the vault has the model").yaml_path = Some(PathBuf::from(DESCRIBED));
    let unplaced = DescribeRefusal::CannotPlace {
        file: PathBuf::from(DESCRIBED),
    };
    let found = read(&vault, "described");
    assert_eq!(found.entry, None);
    assert_eq!(found.writes_to, Path::new(DESCRIBED));
    assert!(!found.creates_file);
    assert_eq!(found.not_editable, Some(unplaced.clone()));
    let typed = wanted(Some("typed in the tab"), &[("a", "the first")]);
    assert_eq!(
        refusal_of(&vault, "described", &typed),
        unplaced.to_string()
    );
}
