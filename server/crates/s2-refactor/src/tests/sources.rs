//! Sources: the tables nothing declares, and the YAML that declares them.

use std::path::{Path, PathBuf};

use s2_catalog::{Catalog, Column, RelationKey, RelationSchema};
use s2_sql::TextSpan;

use super::golden::{apply_change, golden, golden_blocks};
use super::vault::Vault;
use crate::{
    ChangeSet, MissingKind, MissingSource, ReadPlace, Refusal, SourceFile, SourceToAdd,
    apply_edits, describe_refusal, find_missing_sources, find_new_sources_file,
    find_source_files, plan_add_sources,
};

const SOURCES: &str = "models/sources.yml";

fn item(source: &str, table: &str, database: Option<&str>, file: &str) -> SourceToAdd {
    SourceToAdd {
        source: source.to_string(),
        table: table.to_string(),
        database: database.map(str::to_string),
        file: PathBuf::from(file),
    }
}

fn plan(vault: &Vault, items: &[SourceToAdd]) -> Result<ChangeSet, Refusal> {
    plan_add_sources(&vault.world(), items)
}

fn refusal_of(vault: &Vault, items: &[SourceToAdd]) -> String {
    describe_refusal(&plan(vault, items).unwrap_err())
}

/// The file with the edits of the change applied.
fn after(vault: &Vault, changes: &ChangeSet, file: &str) -> String {
    let edits: Vec<crate::Edit> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new(file))
        .cloned()
        .collect();
    apply_edits(vault.text(file), &edits)
}

/// A table the warehouse gave: its database, its name, and its columns with their types.
type WarehouseTable<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

fn warehouse(tables: &[WarehouseTable]) -> Catalog {
    let mut catalog = Catalog::new();
    for (database, table, columns) in tables {
        let columns = columns
            .iter()
            .map(|(name, data_type)| Column {
                name: name.to_string(),
                data_type: Some(data_type.to_string()),
            })
            .collect();
        catalog.update_or_create_relation(
            RelationKey::new(database, table),
            RelationSchema::from_warehouse(columns),
        );
    }
    catalog
}

/// The sources a YAML text declares, as a reader of YAML has them: `(name, tables)`.
fn read_sources(yaml: &str) -> Vec<(String, Vec<String>)> {
    let document: dbt_yaml::Value = dbt_yaml::from_str(yaml)
        .unwrap_or_else(|error| panic!("{error}: not YAML:\n{yaml}"));
    let text = |value: &dbt_yaml::Value| match value {
        dbt_yaml::Value::String(text, ..) => text.clone(),
        other => panic!("a name that reads as {other:?} in\n{yaml}"),
    };
    document["sources"]
        .as_sequence()
        .unwrap_or_else(|| panic!("no sources in\n{yaml}"))
        .iter()
        .map(|source| {
            let tables = source["tables"]
                .as_sequence()
                .map(|tables| tables.iter().map(|table| text(&table["name"])).collect())
                .unwrap_or_default();
            (text(&source["name"]), tables)
        })
        .collect()
}

#[test]
fn a_table_of_a_source_the_file_declares_goes_to_the_end_of_its_tables() {
    let vault = Vault::rename_vault();
    let wanted = [item("raw", "invoices", Some("raw_vault"), SOURCES)];
    let changes = plan(&vault, &wanted).unwrap();
    assert_eq!(changes.title, golden("declare sources", 0));
    assert!(changes.new_files.is_empty());
    let text = after(&vault, &changes, SOURCES);
    assert_eq!(
        text,
        format!("{}      - name: invoices\n", vault.text(SOURCES))
    );
    let sources = read_sources(&text);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].1.last().map(String::as_str), Some("invoices"));
}

#[test]
fn a_table_goes_in_the_middle_of_a_file_where_its_source_ends() {
    let yaml = "version: 2\n\nsources:\n  - name: raw\n    database: raw_vault\n    \
                schema: raw_vault\n    tables:\n      - name: a\n      # b is next\n      \
                - name: b\n\n  - name: shop\n    database: raw_shop\n    schema: raw_shop\n    \
                tables:\n      - name: orders\n";
    let vault = Vault::rename_vault().with_files(&[("models/two.yml", yaml)]);
    let wanted = [item("raw", "c", None, "models/two.yml")];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, "models/two.yml");
    let expected = yaml.replace(
        "      - name: b\n\n  - name: shop",
        "      - name: b\n      - name: c\n\n  - name: shop",
    );
    assert_eq!(text, expected);
    assert_eq!(
        read_sources(&text)[0].1,
        ["a".to_string(), "b".to_string(), "c".to_string()]
    );
}

#[test]
fn a_source_without_tables_gets_its_tables_key() {
    let yaml = "sources:\n  - name: raw\n    database: raw_vault\n";
    let vault = Vault::rename_vault().with_files(&[("models/bare.yml", yaml)]);
    let wanted = [item("raw", "invoices", None, "models/bare.yml")];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, "models/bare.yml");
    assert_eq!(text, format!("{yaml}    tables:\n      - name: invoices\n"));
    assert_eq!(read_sources(&text)[0].1, ["invoices".to_string()]);
}

#[test]
fn tables_written_as_an_empty_list_get_the_list_and_no_second_key() {
    let yaml = "sources:\n  - name: raw\n    tables: []\n";
    let vault = Vault::rename_vault().with_files(&[("models/empty.yml", yaml)]);
    let wanted = [item("raw", "invoices", None, "models/empty.yml")];
    let changes = plan(&vault, &wanted).unwrap();
    assert_eq!(
        after(&vault, &changes, "models/empty.yml"),
        "sources:\n  - name: raw\n    tables:\n      - name: invoices\n"
    );
}

#[test]
fn a_sources_list_written_as_an_empty_list_gets_the_entries_and_no_second_key() {
    let yaml = "version: 2\n\nsources: []\n";
    let vault = Vault::rename_vault().with_files(&[("models/none.yml", yaml)]);
    let wanted = [item(
        "raw",
        "invoices",
        Some("raw_vault"),
        "models/none.yml",
    )];
    let changes = plan(&vault, &wanted).unwrap();
    assert_eq!(
        after(&vault, &changes, "models/none.yml"),
        "version: 2\n\nsources:\n  - name: raw\n    database: raw_vault\n    schema: raw_vault\n    tables:\n      - name: invoices\n"
    );
}

#[test]
fn warehouse_columns_are_written_as_the_file_writes_its_other_columns() {
    let columns: &[(&str, &str)] =
        &[("invoice_id", "bigint"), ("amount", "decimal(18,2)")];
    let schemas = warehouse(&[("raw_vault", "invoices", columns)]);
    let vault = Vault::rename_vault().with_warehouse(schemas);
    let wanted = [item("raw", "invoices", Some("raw_vault"), SOURCES)];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, SOURCES);
    let written = text.strip_prefix(vault.text(SOURCES)).unwrap();
    assert_eq!(written.trim_end(), golden("declare sources", 2));
    let names = read_sources(&text);
    assert_eq!(names[0].1.last().map(String::as_str), Some("invoices"));
}

#[test]
fn a_file_that_writes_no_types_gets_the_names_alone() {
    let yaml = "sources:\n  - name: raw\n    tables:\n      - name: orders\n        \
                columns:\n          - name: order_id\n";
    let columns: &[(&str, &str)] =
        &[("invoice_id", "bigint"), ("amount", "decimal(18,2)")];
    let schemas = warehouse(&[("raw_vault", "invoices", columns)]);
    let vault = Vault::rename_vault()
        .with_files(&[("models/plain.yml", yaml)])
        .with_warehouse(schemas);
    let wanted = [item(
        "raw",
        "invoices",
        Some("raw_vault"),
        "models/plain.yml",
    )];
    let changes = plan(&vault, &wanted).unwrap();
    assert_eq!(
        after(&vault, &changes, "models/plain.yml"),
        format!(
            "{yaml}      - name: invoices\n        columns:\n          - name: invoice_id\n          - name: amount\n"
        )
    );
}

#[test]
fn a_source_the_file_does_not_declare_gets_a_new_entry_with_the_keys_its_neighbours_write()
 {
    let vault = Vault::rename_vault();
    let wanted = [item("shop", "orders", Some("raw_shop"), SOURCES)];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, SOURCES);
    let written = text.strip_prefix(vault.text(SOURCES)).unwrap();
    assert_eq!(written.trim_end(), golden("declare sources", 3));
    assert_eq!(
        read_sources(&text)
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["raw", "shop"]
    );
}

#[test]
fn a_new_entry_writes_only_the_keys_its_neighbours_write() {
    let yaml = "sources:\n  - name: raw\n    schema: raw_vault\n    tables:\n      - name: a\n";
    let vault = Vault::rename_vault().with_files(&[("models/schema_only.yml", yaml)]);
    let wanted = [item(
        "shop",
        "orders",
        Some("raw_shop"),
        "models/schema_only.yml",
    )];
    let changes = plan(&vault, &wanted).unwrap();
    assert_eq!(
        after(&vault, &changes, "models/schema_only.yml"),
        format!(
            "{yaml}  - name: shop\n    schema: raw_shop\n    tables:\n      - name: orders\n"
        )
    );
}

#[test]
fn a_new_entry_for_a_call_writes_no_database_it_does_not_know() {
    let vault = Vault::rename_vault();
    let wanted = [item("shop", "orders", None, SOURCES)];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, SOURCES);
    let written = text.strip_prefix(vault.text(SOURCES)).unwrap();
    assert_eq!(
        written,
        "  - name: shop\n    tables:\n      - name: orders\n"
    );
}

#[test]
fn a_yaml_file_without_sources_gets_the_section_appended() {
    let vault = Vault::rename_vault();
    let file = "models/marts/marts.yml";
    let wanted = [item("raw", "invoices", Some("raw_vault"), file)];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, file);
    assert_eq!(
        text,
        format!("{}{}\n", vault.text(file), golden("declare sources", 4))
    );
    assert_eq!(
        read_sources(&text),
        [("raw".to_string(), vec!["invoices".to_string()])]
    );
}

#[test]
fn a_file_that_does_not_exist_is_created_with_version_and_the_list() {
    let vault = Vault::rename_vault();
    let file = "models/raw_invoices.yml";
    let wanted = [item("raw", "invoices", Some("raw_vault"), file)];
    let changes = plan(&vault, &wanted).unwrap();
    assert!(changes.edits.is_empty());
    assert_eq!(changes.new_files.len(), 1);
    assert_eq!(changes.new_files[0].path, Path::new(file));
    assert_eq!(
        changes.new_files[0].text,
        format!("{}\n", golden("declare sources", 5))
    );
    assert_eq!(
        read_sources(&changes.new_files[0].text),
        [("raw".to_string(), vec!["invoices".to_string()])]
    );
}

#[test]
fn tables_of_one_new_source_make_one_entry_and_those_of_two_files_one_change() {
    let vault = Vault::rename_vault();
    let new_file = "models/shop.yml";
    let wanted = [
        item("shop", "orders", Some("raw_shop"), new_file),
        item("raw", "invoices", Some("raw_vault"), SOURCES),
        item("shop", "customers", Some("raw_shop"), new_file),
        item("raw", "payments", Some("raw_vault"), SOURCES),
    ];
    let changes = plan(&vault, &wanted).unwrap();
    let titles = golden("declare sources", 1);
    assert_eq!(changes.title, titles.lines().nth(1).unwrap());
    let created = &changes.new_files[0].text;
    assert_eq!(
        read_sources(created),
        [(
            "shop".to_string(),
            vec!["orders".to_string(), "customers".to_string()]
        )]
    );
    let text = after(&vault, &changes, SOURCES);
    let tables = &read_sources(&text)[0].1;
    assert_eq!(&tables[tables.len() - 2..], ["invoices", "payments"]);
    assert_eq!(changes.edits.len(), 1);
}

#[test]
fn several_tables_of_one_file_are_named_with_the_file() {
    let vault = Vault::rename_vault();
    let wanted = [
        item("raw", "a", Some("raw_vault"), SOURCES),
        item("raw", "b", Some("raw_vault"), SOURCES),
        item("shop", "c", Some("raw_shop"), SOURCES),
    ];
    let changes = plan(&vault, &wanted).unwrap();
    assert_eq!(
        changes.title,
        golden("declare sources", 1).lines().next().unwrap()
    );
    let text = after(&vault, &changes, SOURCES);
    let sources = read_sources(&text);
    assert_eq!(
        sources[0].1.iter().rev().take(2).collect::<Vec<_>>(),
        ["b", "a"]
    );
    assert_eq!(sources[1], ("shop".to_string(), vec!["c".to_string()]));
    // The table of the last source and the new entry are written at one place, in order.
    assert_eq!(changes.edits.len(), 1);
}

#[test]
fn a_declared_table_reads_back_as_declared_and_is_no_longer_missing() {
    let call = "select * from {{ source('raw', 'invoices') }}\n";
    let vault = Vault::rename_vault().with_files(&[("analyses/invoices.sql", call)]);
    let before = find_missing_sources(&vault.world());
    assert_eq!(before.len(), 1);
    let wanted = [item("raw", "invoices", None, SOURCES)];
    let changes = plan(&vault, &wanted).unwrap();
    let declared = apply_change(&vault, &changes);
    assert!(find_missing_sources(&declared.world()).is_empty());
}

#[test]
fn a_sources_list_in_brackets_is_refused_with_a_sentence() {
    let yaml = "version: 2\n\nsources: [{name: raw, tables: []}]\n";
    let vault = Vault::rename_vault().with_files(&[("models/brackets.yml", yaml)]);
    let wanted = [item("raw", "a", None, "models/brackets.yml")];
    assert_eq!(
        refusal_of(&vault, &wanted),
        golden("declare sources", 6).lines().next().unwrap()
    );
}

#[test]
fn a_source_written_in_braces_is_refused_with_a_sentence() {
    let yaml = "sources:\n  - {name: raw, database: raw_vault, tables: []}\n";
    let vault = Vault::rename_vault().with_files(&[("models/brackets.yml", yaml)]);
    let wanted = [item("raw", "a", None, "models/brackets.yml")];
    assert_eq!(
        refusal_of(&vault, &wanted),
        golden("declare sources", 6).lines().nth(1).unwrap()
    );
}

#[test]
fn tables_in_brackets_are_refused_with_a_sentence() {
    let yaml = "sources:\n  - name: raw\n    tables: [{name: b}]\n";
    let vault = Vault::rename_vault().with_files(&[("models/brackets.yml", yaml)]);
    let wanted = [item("raw", "a", None, "models/brackets.yml")];
    assert_eq!(
        refusal_of(&vault, &wanted),
        golden("declare sources", 6).lines().nth(2).unwrap()
    );
}

#[test]
fn an_anchor_or_an_alias_is_refused_with_a_sentence() {
    let yaml = "x-base: &base\n  database: raw_vault\n\nsources:\n  - name: raw\n    \
                <<: *base\n    tables:\n      - name: b\n";
    let vault = Vault::rename_vault().with_files(&[("models/anchors.yml", yaml)]);
    let wanted = [item("raw", "a", None, "models/anchors.yml")];
    assert_eq!(
        refusal_of(&vault, &wanted),
        golden("declare sources", 6).lines().nth(3).unwrap()
    );
    let section_anchor = "sources: &all\n  - name: raw\n    tables:\n      - name: b\n";
    let vault =
        Vault::rename_vault().with_files(&[("models/anchors.yml", section_anchor)]);
    assert_eq!(
        refusal_of(&vault, &wanted),
        golden("declare sources", 6).lines().nth(3).unwrap()
    );
}

#[test]
fn an_anchor_outside_the_sources_is_no_reason_to_refuse() {
    let yaml = "x-base: &base\n  database: raw_vault\n\nsources:\n  - name: raw\n    \
                tables:\n      - name: b\n";
    let vault = Vault::rename_vault().with_files(&[("models/anchors.yml", yaml)]);
    let wanted = [item("raw", "a", None, "models/anchors.yml")];
    assert!(plan(&vault, &wanted).is_ok());
}

#[test]
fn a_file_outside_the_folders_of_models_is_refused_with_a_sentence() {
    let vault = Vault::rename_vault();
    let lines = golden("declare sources", 6);
    let sentence = lines.lines().nth(4).unwrap();
    for file in [
        "macros/sources.yml",
        "sources.yml",
        "models/../macros/sources.yml",
    ] {
        let wanted = [item("raw", "invoices", None, file)];
        let said = refusal_of(&vault, &wanted);
        assert_eq!(said, sentence.replace("macros/sources.yml", file), "{file}");
    }
}

#[test]
fn a_file_that_is_no_yaml_is_refused_with_a_sentence() {
    let vault = Vault::rename_vault();
    let wanted = [item("raw", "invoices", None, "models/sources.txt")];
    assert_eq!(
        refusal_of(&vault, &wanted),
        golden("declare sources", 6).lines().nth(5).unwrap()
    );
}

#[test]
fn a_table_the_source_has_already_is_refused_with_a_sentence() {
    let vault = Vault::rename_vault();
    let lines = golden("declare sources", 6);
    let sentence = lines.lines().nth(6).unwrap();
    let wanted = [item("raw", "hub_customer", None, SOURCES)];
    assert_eq!(refusal_of(&vault, &wanted), sentence);
    // Declared in another file than the one asked for: the project has it all the same.
    let wanted = [item("raw", "hub_customer", None, "models/marts/marts.yml")];
    assert_eq!(refusal_of(&vault, &wanted), sentence);
}

/// The files of a vault, one of which is a link to a file outside the project.
struct Linking<'v> {
    vault: &'v Vault,
    link: &'static str,
}

impl crate::ProjectFiles for Linking<'_> {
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
fn a_file_that_is_a_link_out_of_the_project_is_refused_with_a_sentence() {
    use crate::ProjectFiles;
    let vault =
        Vault::rename_vault().with_files(&[("models/linked.yml", "version: 2\n")]);
    let files = Linking {
        vault: &vault,
        link: "models/linked.yml",
    };
    let world = crate::World {
        files: &files,
        ..vault.world()
    };
    let wanted = [item("raw", "invoices", None, "models/linked.yml")];
    let refused = plan_add_sources(&world, &wanted).unwrap_err();
    assert_eq!(
        describe_refusal(&refused),
        golden("declare sources", 6).lines().nth(8).unwrap()
    );
    let folder = Linking {
        vault: &vault,
        link: "models",
    };
    let world = crate::World {
        files: &folder,
        ..vault.world()
    };
    let wanted = [item("raw", "invoices", None, "models/new.yml")];
    assert!(plan_add_sources(&world, &wanted).is_err());
    assert!(files.has_file(Path::new("models/linked.yml")));
}

/// A file that exists and that the project does not list: a pipe, a device, a link.
struct Unlisted<'v> {
    vault: &'v Vault,
    file: &'static str,
}

impl crate::ProjectFiles for Unlisted<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        self.vault.read_file(path)
    }

    fn list_files(&self) -> Vec<PathBuf> {
        let mut files = self.vault.list_files();
        files.retain(|listed| listed != Path::new(self.file));
        files
    }

    fn has_file(&self, path: &Path) -> bool {
        path == Path::new(self.file) || self.vault.has_file(path)
    }
}

#[test]
fn a_file_the_project_does_not_list_is_not_read_and_is_refused_with_a_sentence() {
    let vault =
        Vault::rename_vault().with_files(&[("models/pipe.yml", "version: 2\n")]);
    let files = Unlisted {
        vault: &vault,
        file: "models/pipe.yml",
    };
    let world = crate::World {
        files: &files,
        ..vault.world()
    };
    let wanted = [item("raw", "invoices", None, "models/pipe.yml")];
    let refused = plan_add_sources(&world, &wanted).unwrap_err();
    assert_eq!(
        describe_refusal(&refused),
        golden("declare sources", 6).lines().nth(9).unwrap()
    );
}

#[test]
fn a_name_that_is_not_one_plain_line_is_refused_with_a_sentence() {
    let vault = Vault::rename_vault();
    let lines = golden("declare sources", 6);
    let sentence = lines.lines().nth(7).unwrap();
    let wanted = [item("raw", "a\nb", None, SOURCES)];
    assert_eq!(refusal_of(&vault, &wanted), sentence);
    for (source, table, database, what) in [
        ("raw\r", "a", None, "source"),
        ("raw", " a", None, "table"),
        ("raw", "", None, "table"),
        ("raw", "a", Some("db\u{7}"), "database"),
    ] {
        let wanted = [item(source, table, database, SOURCES)];
        let said = refusal_of(&vault, &wanted);
        assert!(said.starts_with(&format!("The {what} name ")), "{said}");
        assert!(said.ends_with(" is not one plain line of text."), "{said}");
    }
}

#[test]
fn a_name_that_yaml_would_read_as_something_else_is_quoted() {
    let vault = Vault::rename_vault();
    let wanted = [item("on", "null", Some("raw: x"), "models/odd.yml")];
    let changes = plan(&vault, &wanted).unwrap();
    let text = &changes.new_files[0].text;
    assert_eq!(
        read_sources(text),
        [("on".to_string(), vec!["null".to_string()])]
    );
    assert!(text.contains("database: \"raw: x\""), "{text}");
}

#[test]
fn nothing_to_declare_is_a_change_that_changes_nothing() {
    let vault = Vault::rename_vault();
    let changes = plan(&vault, &[]).unwrap();
    assert_eq!(changes.title, "Declare no table as a source");
    assert!(changes.edits.is_empty() && changes.new_files.is_empty());
}

/// A model that reads `raw_vault.invoices` by hand, and a call no YAML declares.
fn reading_vault() -> Vault {
    Vault::rename_vault().with_files(&[
        (
            "models/marts/invoice_totals.sql",
            "select invoice_id, amount\nfrom raw_vault.invoices\n",
        ),
        (
            "models/marts/invoice_archive.sql",
            "select invoice_id from raw_vault.invoices\nunion all\nselect order_id from archive.old_orders\n",
        ),
        (
            "analyses/shop.sql",
            "select * from {{ source('shop', 'orders') }}\nunion all\nselect * from {{ source('shop', 'orders') }}\n",
        ),
        (
            "macros/uses_source.sql",
            "{% macro read(source_name, table_name) %}{{ source(source_name, table_name) }}{% endmacro %}\n",
        ),
    ])
}

fn place(vault: &Vault, file: &str, needle: &str, nth: usize) -> ReadPlace {
    let text = vault.text(file);
    let start = text.match_indices(needle).nth(nth).unwrap().0;
    ReadPlace {
        file: PathBuf::from(file),
        span: TextSpan::new(start, start + needle.len()),
    }
}

fn missing_named<'a>(found: &'a [MissingSource], table: &str) -> &'a MissingSource {
    found
        .iter()
        .find(|missing| missing.table == table)
        .unwrap_or_else(|| panic!("{table} is not missing: {found:#?}"))
}

#[test]
fn a_source_call_that_no_yaml_declares_is_missing_with_every_place_that_calls_it() {
    let vault = reading_vault();
    let found = find_missing_sources(&vault.world());
    let orders = missing_named(&found, "orders");
    assert_eq!(orders.kind, MissingKind::UndeclaredCall);
    assert_eq!(orders.source, "shop");
    assert_eq!(orders.database, None);
    assert_eq!(
        orders.read_by,
        [
            place(&vault, "analyses/shop.sql", "source('shop', 'orders')", 0),
            place(&vault, "analyses/shop.sql", "source('shop', 'orders')", 1),
        ]
    );
    assert_eq!(orders.suggested_file, None);
    assert_eq!(orders.known_columns, 0);
}

#[test]
fn a_call_of_a_declared_table_or_with_a_name_that_is_not_text_is_not_missing() {
    let vault = reading_vault().with_files(&[(
        "analyses/declared.sql",
        "select * from {{ source('raw', 'hub_customer') }}\n",
    )]);
    let found = find_missing_sources(&vault.world());
    assert!(found.iter().all(|missing| missing.table != "hub_customer"));
    assert!(found.iter().all(|missing| missing.table != "table_name"));
}

#[test]
fn a_call_of_a_known_source_with_a_new_table_is_suggested_the_file_of_that_source() {
    let vault = reading_vault().with_files(&[(
        "analyses/new_table.sql",
        "select * from {{ source('raw', 'invoices') }}\n",
    )]);
    let found = find_missing_sources(&vault.world());
    let invoices = found
        .iter()
        .find(|missing| {
            missing.kind == MissingKind::UndeclaredCall && missing.table == "invoices"
        })
        .unwrap();
    assert_eq!(invoices.suggested_file.as_deref(), Some(Path::new(SOURCES)));
    assert_eq!(invoices.database, None);
}

#[test]
fn a_table_written_by_hand_that_no_node_writes_is_missing_with_its_source_suggested() {
    let columns: &[(&str, &str)] =
        &[("invoice_id", "bigint"), ("amount", "decimal(18,2)")];
    let vault = reading_vault().with_warehouse(warehouse(&[(
        "raw_vault",
        "invoices",
        columns,
    )]));
    let found = find_missing_sources(&vault.world());
    let invoices = found
        .iter()
        .find(|missing| {
            missing.kind == MissingKind::HandWrittenTable && missing.table == "invoices"
        })
        .unwrap();
    assert_eq!(invoices.source, "raw");
    assert_eq!(invoices.database.as_deref(), Some("raw_vault"));
    assert_eq!(
        invoices.read_by,
        [
            place(
                &vault,
                "models/marts/invoice_archive.sql",
                "raw_vault.invoices",
                0
            ),
            place(
                &vault,
                "models/marts/invoice_totals.sql",
                "raw_vault.invoices",
                0
            ),
        ]
    );
    assert_eq!(invoices.suggested_file.as_deref(), Some(Path::new(SOURCES)));
    assert_eq!(invoices.known_columns, 2);
}

#[test]
fn a_hand_written_table_of_a_database_no_source_has_is_suggested_the_name_of_the_database()
 {
    let vault = reading_vault();
    let found = find_missing_sources(&vault.world());
    let archive = missing_named(&found, "old_orders");
    assert_eq!(archive.kind, MissingKind::HandWrittenTable);
    assert_eq!(archive.source, "archive");
    assert_eq!(archive.database.as_deref(), Some("archive"));
    assert_eq!(archive.suggested_file, None);
    assert_eq!(archive.known_columns, 0);
}

#[test]
fn calls_come_first_and_each_group_is_ordered_by_source_and_table() {
    let vault = reading_vault();
    let found = find_missing_sources(&vault.world());
    let order: Vec<(MissingKind, &str, &str)> = found
        .iter()
        .map(|missing| {
            (
                missing.kind,
                missing.source.as_str(),
                missing.table.as_str(),
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            (MissingKind::UndeclaredCall, "shop", "orders"),
            (MissingKind::HandWrittenTable, "archive", "old_orders"),
            (MissingKind::HandWrittenTable, "raw", "invoices"),
        ]
    );
}

#[test]
fn a_declared_table_a_model_and_the_models_own_relation_are_not_listed() {
    let vault = Vault::rename_vault().with_files(&[
        (
            "models/marts/by_hand.sql",
            "select hub_customer_hkey from raw_vault.hub_customer\n",
        ),
        (
            "models/marts/by_model.sql",
            "select hub_customer_hkey from analytics.hub_customer\n",
        ),
        (
            "models/marts/self_reader.sql",
            "select hub_customer_hkey from analytics.self_reader\n",
        ),
        (
            "models/marts/by_ref.sql",
            "select hub_customer_hkey from {{ ref('hub_customer') }}\n",
        ),
    ]);
    assert!(find_missing_sources(&vault.world()).is_empty());
}

#[test]
fn a_name_that_jinja_wrote_is_not_a_table_written_by_hand() {
    // Models of the vault read through `ref()`, `source()` and the macros that call them.
    let vault = Vault::rename_vault();
    assert!(find_missing_sources(&vault.world()).is_empty());
}

#[test]
fn the_sources_files_of_the_project_are_the_yaml_files_with_a_sources_list() {
    let vault = Vault::rename_vault();
    assert_eq!(
        find_source_files(&vault.world()),
        [SourceFile {
            file: PathBuf::from(SOURCES),
            sources: vec!["raw".to_string()],
        }]
    );
    let more = vault.with_files(&[
        (
            "models/shop.yml",
            "sources:\n  - name: shop\n  - name: web\n",
        ),
        ("macros/outside.yml", "sources:\n  - name: elsewhere\n"),
    ]);
    let files: Vec<(PathBuf, Vec<String>)> = find_source_files(&more.world())
        .into_iter()
        .map(|found| (found.file, found.sources))
        .collect();
    assert_eq!(
        files,
        [
            (
                PathBuf::from("models/shop.yml"),
                vec!["shop".to_string(), "web".to_string()]
            ),
            (PathBuf::from(SOURCES), vec!["raw".to_string()]),
        ]
    );
}

#[test]
fn a_new_sources_file_goes_under_the_first_folder_of_models() {
    let vault = Vault::rename_vault();
    assert_eq!(
        find_new_sources_file(&vault.world()),
        Path::new("models/sources.yml")
    );
}

#[test]
fn a_model_open_with_text_that_is_not_saved_is_not_read_for_its_places() {
    let vault = reading_vault();
    let unsaved = [PathBuf::from("models/marts/invoice_totals.sql")];
    let world = crate::World {
        unsaved: &unsaved,
        ..vault.world()
    };
    let found = find_missing_sources(&world);
    let invoices = found
        .iter()
        .find(|missing| missing.table == "invoices")
        .unwrap();
    let files: Vec<&Path> = invoices
        .read_by
        .iter()
        .map(|place| place.file.as_path())
        .collect();
    assert_eq!(files, [Path::new("models/marts/invoice_archive.sql")]);
}

#[test]
fn a_call_inside_a_comment_is_no_call() {
    let text = "{# once: {{ source('shop', 'orders') }} #}\nselect 1 as one\n";
    let vault = Vault::rename_vault().with_files(&[("analyses/commented.sql", text)]);
    assert!(find_missing_sources(&vault.world()).is_empty());
}

#[test]
fn a_file_with_windows_line_ends_keeps_them() {
    let yaml = "sources:\r\n  - name: raw\r\n    tables:\r\n      - name: a\r\n";
    let vault = Vault::rename_vault().with_files(&[("models/windows.yml", yaml)]);
    let wanted = [
        item("raw", "b", None, "models/windows.yml"),
        item("shop", "c", Some("raw_shop"), "models/windows.yml"),
    ];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, "models/windows.yml");
    assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");
    assert!(
        text.contains("      - name: b\r\n  - name: shop\r\n"),
        "{text:?}"
    );
}

#[test]
fn a_file_that_does_not_end_with_a_line_end_gets_one_before_what_is_added() {
    let yaml = "sources:\n  - name: raw\n    tables:\n      - name: a";
    let vault = Vault::rename_vault().with_files(&[("models/bare.yml", yaml)]);
    let wanted = [item("raw", "b", None, "models/bare.yml")];
    let changes = plan(&vault, &wanted).unwrap();
    assert_eq!(
        after(&vault, &changes, "models/bare.yml"),
        "sources:\n  - name: raw\n    tables:\n      - name: a\n      - name: b\n"
    );
}

#[test]
fn a_file_with_no_content_gets_version_and_the_section() {
    let vault =
        Vault::rename_vault().with_files(&[("models/empty.yml", "# nothing yet\n")]);
    let wanted = [item("raw", "a", Some("raw_vault"), "models/empty.yml")];
    let changes = plan(&vault, &wanted).unwrap();
    let text = after(&vault, &changes, "models/empty.yml");
    assert!(text.starts_with("version: 2\n\nsources:\n"), "{text}");
    assert_eq!(
        read_sources(&text),
        [("raw".to_string(), vec!["a".to_string()])]
    );
}

#[test]
fn the_sentences_of_the_refusals_are_the_golden_ones() {
    let lines = golden("declare sources", 6);
    assert_eq!(lines.lines().count(), 10);
    assert_eq!(golden_blocks("declare sources").len(), 8);
}
