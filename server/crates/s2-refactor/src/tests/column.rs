//! Renaming a column of the vault: what changes, what stays, and why.

use std::path::Path;

use s2_sql::SqlText;

use super::golden::apply_change;
use super::vault::Vault;
use crate::{ChangeSet, ProjectFiles, Refusal, Thing, World, find_column, plan_rename};

pub(crate) const OLD: &str = "hub_customer_hkey";
pub(crate) const NEW: &str = "customer_hkey";

pub(crate) fn rename_column(
    vault: &Vault,
    model: &str,
    column: &str,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let world = vault.world();
    let thing: Thing = find_column(&world, model, column)?;
    plan_rename(&world, &thing, new)
}

pub(crate) fn hub_key(vault: &Vault) -> ChangeSet {
    match rename_column(vault, "hub_customer", OLD, NEW) {
        Ok(changes) => changes,
        Err(refusal) => panic!("{}", crate::describe_refusal(&refusal)),
    }
}

/// `file:line:column` of every whole-word place of the name in the project files that
/// the change does not edit, nor list.
pub(crate) fn other_places(vault: &Vault, changes: &ChangeSet) -> Vec<String> {
    let mut found = Vec::new();
    for (file, text) in &vault.files {
        let sql = SqlText::new(text);
        for at in crate::names::find_words(text, OLD) {
            let span = s2_sql::TextSpan::new(at, at + OLD.len());
            let taken = changes
                .edits
                .iter()
                .any(|edit| &edit.file == file && edit.span.contains(span))
                || changes
                    .look_at
                    .iter()
                    .any(|place| &place.file == file && place.span.contains(span));
            if !taken {
                let place = sql.line_column(at);
                found.push(format!(
                    "{}:{}:{}",
                    file.display(),
                    place.line,
                    place.column
                ));
            }
        }
    }
    found
}

pub(crate) use super::golden::apply_change as apply_change_for_tests;

/// The 20 places that spell the name and stay, and the line of the macro.
const STAY: [&str; 21] = [
    "macros/without_ghost_customer.sql:3:7",
    "models/marts/customer_orders.sql:7:21",
    "models/marts/customer_orders.sql:12:19",
    "models/marts/customer_orders.sql:33:29",
    "models/marts/customer_orders.sql:34:25",
    "models/marts/customer_orders_lost.sql:7:21",
    "models/marts/customer_orders_lost.sql:15:21",
    "models/marts/customers_with_orders.sql:7:21",
    "models/marts/customers_with_orders.sql:14:26",
    "models/marts/dim_customer.sql:7:54",
    "models/raw_vault/hub_customer.sql:4:7",
    "models/raw_vault/link_customer_order.sql:1:34",
    "models/raw_vault/link_customer_order.yml:9:15",
    "models/raw_vault/sat_customer.sql:1:8",
    "models/raw_vault/sat_customer.yml:7:19",
    "models/raw_vault/sat_customer.yml:8:18",
    "models/raw_vault/sat_customer.yml:12:38",
    "models/raw_vault/sat_customer.yml:14:15",
    "models/sources.yml:10:19",
    "models/sources.yml:18:19",
    "models/sources.yml:32:19",
];

#[test]
fn a_same_named_column_of_another_table_is_never_touched() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let stays = other_places(&vault, &changes);
    assert_eq!(stays, STAY);
    assert_eq!(changes.other_places.as_ref().unwrap().count, 20);
    let after = apply_change(&vault, &changes);
    for place in STAY {
        let (file, rest) = place
            .split_once(".sql:")
            .or_else(|| place.split_once(".yml:"))
            .unwrap();
        let extension = &place[file.len()..file.len() + 4];
        let (line, _) = rest.split_once(':').unwrap();
        let line: usize = line.parse().unwrap();
        let path = format!("{file}{extension}");
        let before = vault.text(&path).lines().nth(line - 1).unwrap();
        let now = after.text(&path).lines().nth(line - 1).unwrap();
        // The other places of a line may change; this one stays under the old name.
        assert!(now.contains(OLD), "{place}: {before} -> {now}");
    }
}

#[test]
fn a_reader_that_copies_the_column_gets_the_new_name_and_one_with_its_own_as_keeps_its_name()
 {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let after = apply_change(&vault, &changes);
    let names = |vault: &Vault, model: &str| -> Vec<String> {
        vault.lineage(model).variants[0]
            .lineage
            .outputs
            .iter()
            .map(|output| output.name.clone())
            .collect()
    };
    // `all_keys` returns the hub's column as `hkey`: its read changes, its name does not.
    assert_eq!(names(&vault, "all_keys"), names(&after, "all_keys"));
    // The others copy it, so the new name goes on: their first column is the hub's.
    for reader in [
        "customer_keys",
        "customer_orders",
        "customer_orders_lost",
        "customers_with_orders",
        "dim_customer",
    ] {
        assert_eq!(names(&vault, reader)[0], OLD, "{reader}");
        assert_eq!(names(&after, reader)[0], NEW, "{reader}");
        assert_eq!(
            names(&vault, reader)[1..],
            names(&after, reader)[1..],
            "{reader}"
        );
    }
    assert_eq!(
        names(&after, "hub_customer"),
        ["customer_hkey", "customer_bk", "dv_load_ts"]
    );
    // A rename never writes the new name with the old one as its alias.
    for edit in &changes.edits {
        assert!(
            !edit.text.ends_with(&format!(" as {OLD}")),
            "{}:{} {}",
            edit.file.display(),
            edit.at.line,
            edit.text
        );
    }
}

#[test]
fn a_star_at_the_end_of_a_model_passes_the_new_name_on() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let shown: Vec<(&str, Option<&str>)> = changes
        .renamed_columns
        .iter()
        .map(|renamed| (renamed.shown.as_str(), renamed.why.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("hub_customer.hub_customer_hkey", Some("named here")),
            (
                "all_keys.customers.hub_customer_hkey",
                Some("reads it with select *")
            ),
            (
                "customer_orders.customers.hub_customer_hkey",
                Some("reads it with select *")
            ),
            (
                "customer_orders.joined.hub_customer_hkey",
                Some("copies it")
            ),
            ("customer_orders.hub_customer_hkey", Some("copies it")),
            (
                "customer_orders_lost.customers.hub_customer_hkey",
                Some("reads it with select *")
            ),
            ("customer_orders_lost.hub_customer_hkey", Some("copies it")),
            (
                "customers_current.hub_customer_hkey",
                Some("reads it with select *")
            ),
            (
                "customers_with_orders.customers.hub_customer_hkey",
                Some("reads it with select *")
            ),
            ("customers_with_orders.hub_customer_hkey", Some("copies it")),
            ("dim_customer.hub_customer_hkey", Some("copies it")),
            ("customer_keys.hub_customer_hkey", Some("copies it")),
        ]
    );
    let files: Vec<&Path> = changes
        .edits
        .iter()
        .map(|edit| edit.file.as_path())
        .collect();
    assert!(!files.contains(&Path::new("models/marts/customers_current.sql")));
    assert!(files.contains(&Path::new("models/marts/customers_current.yml")));
    let after = apply_change(&vault, &changes);
    let names: Vec<&str> = after
        .lineage("customers_current")
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(names, ["customer_hkey", "customer_bk", "dv_load_ts"]);
    // The rename of the star's column begins in the star model, not in the hub.
    let thing = find_column(&vault.world(), "customers_current", OLD).unwrap();
    let begins_there = plan_rename(&vault.world(), &thing, NEW).unwrap();
    assert_ne!(begins_there, changes);
    assert!(
        begins_there
            .edits
            .iter()
            .all(|edit| !edit.file.starts_with("models/raw_vault"))
    );
}

fn reason_of<'c>(
    changes: &'c ChangeSet,
    file: &str,
    line: u64,
    column: u64,
) -> Option<&'c str> {
    let edit = changes
        .edits
        .iter()
        .find(|edit| {
            edit.file == Path::new(file)
                && edit.at.line == line
                && edit.at.column == column
        })
        .unwrap_or_else(|| panic!("no edit at {file}:{line}:{column}"));
    edit.reason.as_deref()
}

#[test]
fn a_name_in_a_macro_argument_is_changed_when_rendering_proves_it() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    for (file, line) in [
        ("models/marts/all_keys.sql", 3),
        ("models/marts/customer_orders.sql", 3),
        ("models/marts/customer_orders_lost.sql", 3),
    ] {
        assert_eq!(
            reason_of(&changes, file, line, 21),
            Some("argument of chunk_where")
        );
    }
    // The chunk filters of the other tables spell the name and stay.
    for (file, line) in [
        ("models/marts/customer_orders.sql", 7),
        ("models/marts/customer_orders.sql", 12),
    ] {
        assert!(
            !changes
                .edits
                .iter()
                .any(|edit| edit.file == Path::new(file) && edit.at.line == line)
        );
    }
    // A macro that takes the column as an argument of its own.
    let changes =
        rename_column(&vault, "sat_order", "hub_order_hkey", "order_hkey").unwrap();
    let lost = changes
        .edits
        .iter()
        .find(|edit| edit.reason.as_deref() == Some("argument of import_chunked"))
        .unwrap();
    assert_eq!(
        (lost.file.as_path(), lost.at.line, lost.old.as_str()),
        (
            Path::new("models/marts/customer_orders_lost.sql"),
            9,
            "hub_order_hkey"
        )
    );
    let after = apply_change(&vault, &changes);
    let sql = &after.lineage("customer_orders_lost").variants[0].lineage;
    assert!(sql.issues.is_empty(), "{:?}", sql.issues);
    assert!(
        after.project.snapshot.nodes[&super::vault::model_id("customer_orders_lost")]
            .renders[0]
            .sql
            .contains("crc32(order_hkey)")
    );
}

#[test]
fn an_argument_that_does_not_prove_is_listed_and_not_edited() {
    let vault = Vault::rename_vault();
    let both = "select h.customer_bk, s.customer_name\nfrom {{ ref('hub_customer') }} as h\njoin {{ ref('sat_customer') }} as s on {{ key_equal('hub_customer_hkey') }}\n";
    let key_equal =
        "{% macro key_equal(name) -%}\nh.{{ name }} = s.{{ name }}\n{%- endmacro %}\n";
    let vault = vault.with_files(&[
        ("models/marts/both.sql", both),
        ("macros/key_equal.sql", key_equal),
    ]);
    let renders_before = vault.renderer.renders.get();
    let changes = hub_key(&vault);
    let renders = vault.renderer.renders.get() - renders_before;
    let place = changes
        .by_hand
        .iter()
        .find(|place| place.file == Path::new("models/marts/both.sql"))
        .unwrap();
    assert!(
        place.reason.starts_with(
            "{{ key_equal('hub_customer_hkey') }} writes hub_customer_hkey here"
        ),
        "{}",
        place.reason
    );
    assert!(
        !changes
            .edits
            .iter()
            .any(|edit| edit.file == Path::new("models/marts/both.sql"))
    );
    // The 7 files with edits once, and this one once, with its argument changed.
    assert_eq!(renders, 7 + 1);
}

#[test]
fn a_use_inside_a_macro_rendering_is_listed_not_edited() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    assert_eq!(changes.by_hand.len(), 1);
    let place = &changes.by_hand[0];
    assert_eq!(
        place.file,
        Path::new("models/marts/customers_with_orders.sql")
    );
    assert_eq!((place.at.line, place.at.column), (3, 5));
    assert!(
        place
            .reason
            .contains("macros/without_ghost_customer.sql:3:7")
    );
    assert!(
        !changes
            .edits
            .iter()
            .any(|edit| edit.file.starts_with("macros"))
    );
}

#[test]
fn an_incremental_model_reads_its_own_new_name_and_says_what_to_rebuild() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    let own = changes
        .edits
        .iter()
        .find(|edit| {
            edit.file == Path::new("models/raw_vault/hub_customer.sql")
                && edit.at.line == 4
        })
        .unwrap();
    assert_eq!((own.at.column, own.text.as_str()), (40, NEW));
    assert_eq!(
        changes.notes,
        [
            "hub_customer is built incrementally and its table still has hub_customer_hkey: build it once with --full-refresh."
        ]
    );
    let after = apply_change(&vault, &changes);
    for variant in &after.lineage("hub_customer").variants {
        assert!(variant.lineage.issues.is_empty());
    }
}

#[test]
fn a_subquery_that_is_only_compared_gets_no_alias() {
    let vault = Vault::rename_vault();
    let compared = "select h.customer_bk\nfrom {{ ref('hub_customer') }} as h\nwhere h.hub_customer_hkey in (select hub_customer_hkey from {{ ref('link_customer_order') }})\n  and exists (select hub_customer_hkey from {{ ref('hub_customer') }} as x where x.dv_load_ts > h.dv_load_ts)\n  and h.dv_load_ts = (select max(dv_load_ts) from {{ ref('hub_customer') }})\n";
    let vault = vault.with_files(&[("models/marts/compared.sql", compared)]);
    let changes = hub_key(&vault);
    let edits: Vec<_> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new("models/marts/compared.sql"))
        .map(|edit| {
            (
                edit.at.line,
                edit.at.column,
                edit.text.as_str(),
                edit.reason.as_deref(),
            )
        })
        .collect();
    // Line 3 reads the link's column, line 4 the hub's: no `as` after it.
    assert_eq!(edits, [(3, 9, NEW, None), (4, 22, NEW, None)]);
}

/// The files of the project with a name in its macros changed, the way a person
/// changes what the change lists under *change by hand*.
fn fix_macros(vault: &Vault, from: &str, to: &str) -> Vault {
    let mut files = vault.files.clone();
    for (path, text) in files.iter_mut() {
        if !path.starts_with("macros") {
            continue;
        }
        for at in crate::names::find_words(text, from).into_iter().rev() {
            text.replace_range(at..at + from.len(), to);
        }
    }
    Vault::from_files(files)
}

/// Rename, change by hand what is listed, rename back, change by hand again: the
/// project in the middle and the project at the end. `None` when something listed is
/// not a macro.
pub(crate) fn round_trip(
    vault: &Vault,
    node: &str,
    column: &str,
    new: &str,
) -> Option<(Vault, Vault)> {
    let changes = rename_column(vault, node, column, new).unwrap();
    let only_macros = changes
        .by_hand
        .iter()
        .all(|place| place.reason.contains("macros/"));
    if !only_macros {
        return None;
    }
    let middle = apply_change(vault, &changes);
    let middle = match changes.by_hand.is_empty() {
        true => middle,
        false => fix_macros(&middle, column, new),
    };
    let back = match rename_column(&middle, node, new, column) {
        Ok(back) => back,
        Err(refusal) => panic!(
            "{node}.{column}: back: {}",
            crate::describe_refusal(&refusal)
        ),
    };
    let end = apply_change(&middle, &back);
    let end = match back.by_hand.is_empty() {
        true => end,
        false => fix_macros(&end, new, column),
    };
    Some((middle, end))
}

/// A `x as x` in the text: an alias that repeats the name before it.
pub(crate) fn find_x_as_x(text: &str) -> Option<String> {
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(3).find_map(|three| {
        let bare = three[0].rsplit('.').next().unwrap_or(three[0]);
        (three[1].eq_ignore_ascii_case("as") && bare.eq_ignore_ascii_case(three[2]))
            .then(|| three.join(" "))
    })
}

#[test]
fn renaming_back_gives_the_files_of_the_fixture() {
    let vault = Vault::rename_vault();
    let (middle, end) = round_trip(&vault, "hub_customer", OLD, NEW).unwrap();
    assert_ne!(middle.files, vault.files);
    for (path, text) in &vault.files {
        assert_eq!(&end.files[path], text, "{}", path.display());
    }
    assert_eq!(end.files, vault.files);
}

#[test]
fn x_as_x_is_never_written() {
    let vault = Vault::rename_vault();
    let (middle, end) = round_trip(&vault, "hub_customer", OLD, NEW).unwrap();
    for vault in [&middle, &end] {
        for (path, text) in &vault.files {
            assert_eq!(find_x_as_x(text), None, "{}", path.display());
        }
    }
    // A new name that an item already gives its column: the alias goes.
    let changes = rename_column(&vault, "hub_customer", OLD, "hkey").unwrap();
    let all_keys = changes
        .edits
        .iter()
        .find(|edit| {
            edit.file == Path::new("models/marts/all_keys.sql") && edit.at.line == 5
        })
        .unwrap();
    assert_eq!(
        (all_keys.old.as_str(), all_keys.text.as_str()),
        ("hub_customer_hkey as hkey", "hkey")
    );
    let after = apply_change(&vault, &changes);
    for (path, text) in &after.files {
        assert_eq!(find_x_as_x(text), None, "{}", path.display());
    }
}

#[test]
fn a_relationships_test_elsewhere_follows_the_column() {
    let vault = Vault::rename_vault();
    let changes =
        rename_column(&vault, "sat_order", "hub_order_hkey", "order_hkey").unwrap();
    let edit = changes
        .edits
        .iter()
        .find(|edit| edit.file == Path::new("models/raw_vault/link_customer_order.yml"))
        .unwrap();
    assert_eq!((edit.at.line, edit.at.column), (20, 24));
    assert_eq!(edit.reason.as_deref(), Some("relationships test, field"));
    // The test of the same column name that points at the hub stays.
    assert!(!changes.edits.iter().any(|edit| edit.file
        == Path::new("models/raw_vault/link_customer_order.yml")
        && edit.at.line == 14));
}

#[test]
fn yaml_lists_in_brackets_and_in_blocks_are_both_edited() {
    let vault = Vault::rename_vault();
    let yaml = "version: 2\n\nmodels:\n  - name: hub_customer\n    config:\n      materialized: incremental\n      unique_key:\n        - hub_customer_hkey\n      shard_key:\n        - \"hub_customer_hkey\"\n      sort_key: ['dv_load_ts', \"hub_customer_hkey\"]\n      indexes:\n        - columns: [customer_bk, hub_customer_hkey]\n    columns:\n      - name: hub_customer_hkey\n      - name: customer_bk\n      - name: dv_load_ts\n";
    let vault = vault.with_files(&[("models/raw_vault/hub_customer.yml", yaml)]);
    let changes = hub_key(&vault);
    let yaml_edits: Vec<(u64, String)> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new("models/raw_vault/hub_customer.yml"))
        .map(|edit| (edit.at.line, edit.reason.clone().unwrap()))
        .collect();
    assert_eq!(
        yaml_edits,
        [
            (8, "unique_key".to_string()),
            (10, "shard_key".to_string()),
            (11, "sort_key".to_string()),
            (13, "index columns".to_string()),
            (15, "column".to_string()),
        ]
    );
    let after = apply_change(&vault, &changes);
    let text = after.text("models/raw_vault/hub_customer.yml");
    assert!(text.contains("        - \"customer_hkey\"\n"));
    assert!(text.contains("sort_key: ['dv_load_ts', \"customer_hkey\"]"));
    assert!(text.contains("columns: [customer_bk, customer_hkey]"));
}

#[test]
fn other_text_in_the_yaml_entry_is_listed_to_look_at() {
    let vault = Vault::rename_vault();
    let changes = hub_key(&vault);
    assert_eq!(changes.look_at.len(), 1);
    let place = &changes.look_at[0];
    assert_eq!(place.file, Path::new("models/raw_vault/hub_customer.yml"));
    assert_eq!((place.at.line, place.at.column), (5, 40));
    assert_eq!(
        place.text,
        "description: One row per customer. hub_customer_hkey is the MD5 of customer_bk."
    );
}

/// A template and its render written by hand, with the spans a renderer records.
pub(crate) struct Written {
    pub template: String,
    pub compiled: String,
    pub spans: s2_sourcemap::RenderSpans,
}

impl Written {
    pub fn new() -> Written {
        Written {
            template: String::new(),
            compiled: String::new(),
            spans: Default::default(),
        }
    }

    pub fn tag(&mut self, text: &str) -> TextSpan {
        let start = self.template.len();
        self.template.push_str(text);
        TextSpan::new(start, self.template.len())
    }

    pub fn literal(&mut self, text: &str) -> TextSpan {
        let span = self.tag(text);
        self.repeat_literal(span);
        span
    }

    fn repeat_literal(&mut self, template: TextSpan) {
        let text = self.template[template.start..template.end].to_string();
        let mut at = template.start;
        for line in text.split_inclusive('\n') {
            let start = self.compiled.len();
            self.compiled.push_str(line);
            self.spans.literal_runs.push(s2_sourcemap::SpanPair {
                template: TextSpan::new(at, at + line.len()),
                rendered: TextSpan::new(start, self.compiled.len()),
            });
            at += line.len();
        }
    }

    pub fn call(&mut self, call: &str, output: &str) -> TextSpan {
        let template = self.tag(call);
        self.repeat_call(template, output);
        template
    }

    fn repeat_call(&mut self, template: TextSpan, output: &str) {
        let start = self.compiled.len();
        self.compiled.push_str(output);
        self.spans.macro_calls.push(s2_sourcemap::SpanPair {
            template,
            rendered: TextSpan::new(start, self.compiled.len()),
        });
    }
}

/// A model with a loop over its two tables: `.hub_customer_hkey` is written once and
/// read twice.
fn looped(second: &str, column: &str) -> (String, s2_project::CompiledRender) {
    let mut written = Written::new();
    written.literal("select 1 as one\nfrom ");
    written.call("{{ ref('hub_customer') }}", "`analytics`.`hub_customer`");
    written.literal(" as a join ");
    written.call(
        "{{ ref('sat_customer') }}",
        &format!("`analytics`.`{second}`"),
    );
    written.literal(" as b on 1 = 1\nwhere 1 = 1");
    written.tag("{% for t in ['a', 'b'] %}");
    let before = written.literal(" and ");
    let name = written.call("{{ t }}", "a");
    let after = written.literal(&format!(".{column} is not null"));
    written.tag("{% endfor %}");
    written.repeat_literal(before);
    written.repeat_call(name, "b");
    written.repeat_literal(after);
    written.literal("\n");
    let source_map = s2_sourcemap::SourceMap::from_render_spans(
        &written.spans,
        &written.template,
        &written.compiled,
    );
    let render = s2_project::CompiledRender {
        variant: s2_project::RenderVariant::Normal,
        sql: written.compiled,
        compiled_path: None,
        source_map: Some(source_map),
    };
    (written.template, render)
}

#[test]
fn a_place_rendered_more_than_once_is_an_edit_only_when_every_rendering_means_it() {
    use super::renderer::Read;
    let mut overrides = std::collections::BTreeMap::new();
    let mut files = super::vault::read_fixture_files("rename_vault");
    for (name, second) in [
        ("looped_mixed", "sat_customer"),
        ("looped_same", "hub_customer"),
    ] {
        let (template, _) = looped(second, OLD);
        files.insert(format!("models/marts/{name}.sql").into(), template);
        let reads = vec![
            Read::Model("hub_customer".into()),
            Read::Model(second.into()),
        ];
        // The text is a template of a loop: its render is written again for the name in it.
        let write: super::renderer::Override = std::rc::Rc::new(move |text: &str| {
            let column = text
                .split("{{ t }}.")
                .nth(1)
                .unwrap()
                .split(" is not null")
                .next()
                .unwrap();
            vec![looped(second, column).1]
        });
        overrides.insert(name.to_string(), (write, reads));
    }
    let vault = Vault::from_files_with(files, overrides);
    let changes = hub_key(&vault);
    let in_file = |name: &str| -> Vec<&crate::Edit> {
        changes
            .edits
            .iter()
            .filter(|edit| edit.file == Path::new(&format!("models/marts/{name}.sql")))
            .collect()
    };
    assert!(in_file("looped_mixed").is_empty());
    let place = changes
        .by_hand
        .iter()
        .find(|place| place.file == Path::new("models/marts/looped_mixed.sql"))
        .unwrap();
    assert!(
        place
            .reason
            .contains("does not mean hub_customer_hkey in every rendering"),
        "{}",
        place.reason
    );
    // With the loop over the same table twice, one edit renames both renderings.
    assert_eq!(in_file("looped_same").len(), 1);
    assert!(super::prove::verify_for_tests(&vault, &changes).is_proven());
}

use s2_sql::TextSpan;

#[test]
fn a_file_is_rendered_again_only_for_the_arguments_that_do_not_prove() {
    let vault = Vault::rename_vault();
    let key_equal =
        "{% macro key_equal(name) -%}\nh.{{ name }} = s.{{ name }}\n{%- endmacro %}\n";
    let mixed = "with h as (\n    select * from {{ ref('hub_customer') }}\n    {{ chunk_where('hub_customer_hkey') }}\n)\nselect h.customer_bk\nfrom h\njoin {{ ref('sat_customer') }} as s on {{ key_equal('hub_customer_hkey') }}\n";
    let marts = format!(
        "{}  - name: mixed\n    config:\n      materialized: table\n      chunks: 4\n",
        vault.text("models/marts/marts.yml")
    );
    let vault = vault.with_files(&[
        ("models/marts/mixed.sql", mixed),
        ("models/marts/marts.yml", &marts),
        ("macros/key_equal.sql", key_equal),
    ]);
    let before = vault.renderer.renders.get();
    let changes = hub_key(&vault);
    let renders = vault.renderer.renders.get() - before;
    // The 7 files of the golden once; this one twice: with both arguments, then with one.
    assert_eq!(renders, 7 + 2);
    let edits: Vec<&str> = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new("models/marts/mixed.sql"))
        .map(|edit| edit.reason.as_deref().unwrap())
        .collect();
    assert_eq!(edits, ["argument of chunk_where"]);
    assert!(
        changes
            .by_hand
            .iter()
            .any(|place| place.file == Path::new("models/marts/mixed.sql")
                && place.at.line == 7)
    );
}

#[test]
fn a_key_setting_in_a_config_call_follows_the_rename() {
    let vault = Vault::rename_vault();
    let hub = vault.text("models/raw_vault/hub_customer.sql");
    let config = "{{ config(unique_key='hub_customer_hkey', sort_key=['dv_load_ts', \"hub_customer_hkey\"]) }}\n";
    let sat = vault.text("models/raw_vault/sat_customer.sql");
    let sat_config = "{{ config(shard_key='hub_customer_hkey') }}\n";
    let vault = vault.with_files(&[
        (
            "models/raw_vault/hub_customer.sql",
            &format!("{config}{hub}"),
        ),
        (
            "models/raw_vault/sat_customer.sql",
            &format!("{sat_config}{sat}"),
        ),
    ]);
    let changes = hub_key(&vault);
    let in_call: Vec<(u64, &str)> = changes
        .edits
        .iter()
        .filter(|edit| {
            edit.file == Path::new("models/raw_vault/hub_customer.sql")
                && edit.at.line == 1
        })
        .map(|edit| (edit.at.column, edit.reason.as_deref().unwrap()))
        .collect();
    assert_eq!(
        in_call,
        [(23, "unique_key in config()"), (68, "sort_key in config()")]
    );
    assert!(
        !changes
            .edits
            .iter()
            .any(|edit| edit.file == Path::new("models/raw_vault/sat_customer.sql"))
    );
    let after = apply_change(&vault, &changes);
    let text = after.text("models/raw_vault/hub_customer.sql");
    assert!(text.starts_with("{{ config(unique_key='customer_hkey', sort_key=['dv_load_ts', \"customer_hkey\"]) }}\n"), "{text}");
    // The same key of a model that keeps its column is not the hub's to change.
    let mut more = changes.clone();
    let at = vault
        .text("models/raw_vault/sat_customer.sql")
        .find("hub_customer_hkey")
        .unwrap();
    let sql = SqlText::new(vault.text("models/raw_vault/sat_customer.sql"));
    let span = s2_sql::TextSpan::new(at, at + OLD.len());
    more.edits.push(crate::Edit::replace(
        "models/raw_vault/sat_customer.sql".into(),
        &sql,
        span,
        NEW,
        None,
    ));
    assert!(!crate::verify_change_set(&vault.world(), &more).is_proven());
}

/// `rename_vault` with every kind of place a rename of the hub key could miss.
pub(crate) fn hostile_vault() -> Vault {
    let vault = Vault::rename_vault();
    let mut files = vault.files.clone();
    for name in ["link_customer_order", "sat_customer"] {
        let old = format!("models/raw_vault/{name}.yml");
        let text = files.remove(Path::new(&old)).unwrap();
        files.insert(format!("models/raw_vault/{name}.yaml").into(), text);
    }
    let hub = format!(
        "{{{{ config(\n    indexes=[{{'columns': ['hub_customer_hkey'], 'unique': true}}],\n    \
         merge_update_columns=['hub_customer_hkey', 'customer_bk'],\n    \
         post_hook=\"analyze table hub_customer columns hub_customer_hkey\"\n) }}}}\n{}",
        vault.text("models/raw_vault/hub_customer.sql")
    );
    let keys = format!(
        "-- one row per hub_customer_hkey\n{}",
        vault.text("models/marts/customer_keys.sql")
    );
    let added = [
        ("models/raw_vault/hub_customer.sql", hub.as_str()),
        ("models/marts/customer_keys.sql", keys.as_str()),
        (
            "tests/hub_check.sql",
            "select * from {{ ref('hub_customer') }} where hub_customer_hkey is null\n",
        ),
        (
            "analyses/an1.sql",
            "select hub_customer_hkey from {{ ref('hub_customer') }}\n",
        ),
        (
            "models/extras.yml",
            r#"version: 2

exposures:
  - name: dash
    depends_on:
      - ref('hub_customer')

unit_tests:
  - name: ut_hub
    model: hub_customer
    given:
      - input: source('raw', 'hub_customer')
        rows:
          - {hub_customer_hkey: a, customer_bk: b, dv_load_ts: 2020-01-01}
    expect:
      rows:
        - {hub_customer_hkey: a, customer_bk: b}

semantic_models:
  - name: sm
    model: ref('hub_customer')
    entities:
      - name: cust
        expr: hub_customer_hkey
"#,
        ),
        (
            "models/marts/rel.yml",
            r#"version: 2

models:
  - name: customer_keys
    columns:
      - name: hub_customer_hkey
        data_tests:
          - relationships:
              arguments:
                to: ref('sat_customer')
                field: customer_name
          - relationships:
              arguments:
                to: ref('hub_customer')
                field: hub_customer_hkey
          - relationships: {to: ref('hub_customer'), field: hub_customer_hkey}
          - dbt_utils.relationships_where:
              to: ref('hub_customer')
              field: hub_customer_hkey
              from_condition: "hub_customer_hkey is not null"
          - my_foreign_key:
              to: ref('hub_customer')
              field: hub_customer_hkey
"#,
        ),
        (
            "dbt_packages/pkg/models/pkg_model.sql",
            "select hub_customer_hkey from {{ ref('hub_customer') }}\n",
        ),
        (
            "dbt_packages/pkg/models/marts/dim_customer.sql",
            "select customer_bk,\n    hub_customer_hkey\nfrom {{ ref('hub_customer') }}\n",
        ),
    ];
    for (path, text) in added {
        files.insert(path.into(), text.to_string());
    }
    Vault::from_files(files)
}

#[test]
fn every_place_that_spells_the_old_name_is_an_edit_a_listed_place_or_another_column() {
    let vault = hostile_vault();
    let changes = hub_key(&vault);
    let place = |file: &Path, span: s2_sql::TextSpan| {
        let at = SqlText::new(vault.text(&file.display().to_string()))
            .line_column(span.start);
        format!("{}:{}:{}", file.display(), at.line, at.column)
    };
    let mut other = Vec::new();
    for (file, text) in &vault.files {
        for at in crate::names::find_words(text, OLD) {
            let span = s2_sql::TextSpan::new(at, at + OLD.len());
            let covers = |other: &Path, taken: s2_sql::TextSpan| {
                other == file && taken.contains(span)
            };
            let listed = changes
                .edits
                .iter()
                .any(|edit| covers(&edit.file, edit.span))
                || changes
                    .by_hand
                    .iter()
                    .any(|hand| covers(&hand.file, hand.span))
                || changes
                    .look_at
                    .iter()
                    .any(|look| covers(&look.file, look.span));
            if !listed {
                other.push(place(file, span));
            }
        }
    }
    // The macro's line, which the place to change by hand names, and the places a
    // traced model or a YAML key says are another column.
    let expected = [
        "macros/without_ghost_customer.sql:3:7",
        "models/marts/customer_orders.sql:7:21",
        "models/marts/customer_orders.sql:12:19",
        "models/marts/customer_orders.sql:33:29",
        "models/marts/customer_orders.sql:34:25",
        "models/marts/customer_orders_lost.sql:7:21",
        "models/marts/customer_orders_lost.sql:15:21",
        "models/marts/customers_with_orders.sql:7:21",
        "models/marts/customers_with_orders.sql:14:26",
        "models/marts/dim_customer.sql:7:54",
        "models/raw_vault/hub_customer.sql:9:7",
        "models/raw_vault/link_customer_order.sql:1:34",
        "models/raw_vault/link_customer_order.yaml:9:15",
        "models/raw_vault/sat_customer.sql:1:8",
        "models/raw_vault/sat_customer.yaml:7:19",
        "models/raw_vault/sat_customer.yaml:8:18",
        "models/raw_vault/sat_customer.yaml:12:38",
        "models/raw_vault/sat_customer.yaml:14:15",
        "models/sources.yml:10:19",
        "models/sources.yml:18:19",
        "models/sources.yml:32:19",
    ];
    assert_eq!(other, expected);
    assert_eq!(
        changes.other_places.as_ref().unwrap().count,
        expected.len() - 1
    );

    let edited = |file: &str, reason: &str| {
        changes.edits.iter().any(|edit| {
            edit.file == Path::new(file) && edit.reason.as_deref() == Some(reason)
        })
    };
    assert!(edited(
        "models/raw_vault/hub_customer.sql",
        "indexes in config()"
    ));
    assert!(edited(
        "models/raw_vault/link_customer_order.yaml",
        "relationships test, field"
    ));
    assert!(edited(
        "models/raw_vault/sat_customer.yaml",
        "relationships test, field"
    ));
    let fields = changes
        .edits
        .iter()
        .filter(|edit| edit.file == Path::new("models/marts/rel.yml"))
        .map(|edit| place(&edit.file, edit.span))
        .collect::<Vec<_>>();
    assert_eq!(
        fields,
        [
            "models/marts/rel.yml:6:15",
            "models/marts/rel.yml:15:24",
            "models/marts/rel.yml:16:61",
            "models/marts/rel.yml:19:22"
        ]
    );

    let looks: Vec<(String, Option<&str>)> = changes
        .look_at
        .iter()
        .map(|look| (place(&look.file, look.span), look.reason.as_deref()))
        .collect();
    let test = "This file is a singular test. dbt S2 does not trace tests, so what the name \
                means here is not known.";
    let analysis = "This file is an analysis. dbt S2 does not trace analyses, so what the \
                    name means here is not known.";
    assert_eq!(
        looks,
        [
            ("analyses/an1.sql:1:8".to_string(), Some(analysis)),
            ("models/extras.yml:14:14".to_string(), None),
            ("models/extras.yml:17:12".to_string(), None),
            ("models/extras.yml:24:15".to_string(), None),
            ("models/marts/customer_keys.sql:1:16".to_string(), None),
            ("models/marts/rel.yml:20:32".to_string(), None),
            ("models/marts/rel.yml:23:22".to_string(), None),
            ("models/raw_vault/hub_customer.sql:3:28".to_string(), None),
            ("models/raw_vault/hub_customer.sql:4:51".to_string(), None),
            ("models/raw_vault/hub_customer.yml:5:40".to_string(), None),
            ("tests/hub_check.sql:1:47".to_string(), Some(test)),
        ]
    );

    let packaged: Vec<String> = changes
        .by_hand
        .iter()
        .filter(|hand| hand.file.starts_with("dbt_packages"))
        .map(|hand| place(&hand.file, hand.span))
        .collect();
    assert_eq!(
        packaged,
        [
            "dbt_packages/pkg/models/marts/dim_customer.sql:2:5",
            "dbt_packages/pkg/models/pkg_model.sql:1:8",
        ]
    );
    let hand = changes
        .by_hand
        .iter()
        .find(|hand| hand.file == Path::new("dbt_packages/pkg/models/pkg_model.sql"))
        .unwrap();
    assert_eq!(
        hand.reason,
        "pkg_model belongs to the package pkg and reads hub_customer_hkey here: a rename \
         does not change a package. The model has an error at this place until it is \
         changed."
    );
    // The project's dim_customer is edited as before, not taken for the package's.
    assert!(changes.edits.iter().any(|edit| {
        edit.file == Path::new("models/marts/dim_customer.sql")
            && edit.at.line == 2
            && edit.text == NEW
    }));
    assert_eq!(changes.proof, crate::Proof::ReadAgain { models: 8 });
}

#[test]
fn a_model_rename_reads_yaml_files_and_lists_what_names_the_model_and_is_not_changed() {
    let vault = hostile_vault();
    let world = vault.world();
    let thing = crate::Thing::Model(super::vault::model_id("hub_customer"));
    let changes = plan_rename(&world, &thing, "hub_client").unwrap();
    let place = |file: &Path, at: s2_sql::LineColumn| {
        format!("{}:{}:{}", file.display(), at.line, at.column)
    };
    let tests: Vec<String> = changes
        .edits
        .iter()
        .filter(|edit| edit.reason.as_deref() == Some("relationships test, to"))
        .map(|edit| place(&edit.file, edit.at))
        .collect();
    assert_eq!(
        tests,
        [
            "models/marts/rel.yml:14:26",
            "models/marts/rel.yml:16:38",
            "models/marts/rel.yml:18:24",
            "models/raw_vault/link_customer_order.yaml:13:26",
            "models/raw_vault/sat_customer.yaml:18:26",
        ]
    );
    let looks: Vec<String> = changes
        .look_at
        .iter()
        .map(|look| place(&look.file, look.at))
        .collect();
    assert_eq!(
        looks,
        [
            "models/extras.yml:6:14",
            "models/extras.yml:10:12",
            "models/extras.yml:21:17",
            "models/marts/rel.yml:22:24",
        ]
    );
    let packaged: Vec<(String, &str)> = changes
        .by_hand
        .iter()
        .filter(|hand| hand.file.starts_with("dbt_packages"))
        .map(|hand| (place(&hand.file, hand.at), hand.reason.as_str()))
        .collect();
    assert_eq!(
        packaged,
        [
            (
                "dbt_packages/pkg/models/marts/dim_customer.sql:1:1".to_string(),
                "dim_customer belongs to the package pkg and reads the model: a rename \
                 does not change a package."
            ),
            (
                "dbt_packages/pkg/models/pkg_model.sql:1:1".to_string(),
                "pkg_model belongs to the package pkg and reads the model: a rename does \
                 not change a package."
            ),
        ]
    );
}

#[test]
fn a_model_rename_onto_a_file_that_exists_is_refused() {
    let vault = Vault::rename_vault()
        .with_files(&[("models/raw_vault/hub_client.yml", "version: 2\n")]);
    let thing = crate::Thing::Model(super::vault::model_id("hub_customer"));
    let refusal = plan_rename(&vault.world(), &thing, "hub_client").unwrap_err();
    assert_eq!(
        crate::describe_refusal(&refusal),
        "models/raw_vault/hub_client.yml exists already."
    );
}

/// Files that give the text of one file shorter after it was read a few times: what a
/// reader that does not keep a request's files in one state may give.
struct ShrinkingFiles<'v> {
    vault: &'v Vault,
    shrunk: &'static str,
    reads_left: std::cell::Cell<usize>,
}

impl ProjectFiles for ShrinkingFiles<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        if path == Path::new(self.shrunk) {
            let left = self.reads_left.get();
            self.reads_left.set(left.saturating_sub(1));
            if left == 0 {
                return Some(String::new());
            }
        }
        self.vault.read_file(path)
    }

    fn list_files(&self) -> Vec<std::path::PathBuf> {
        self.vault.list_files()
    }
}

#[test]
fn a_file_that_reads_shorter_than_it_did_is_not_a_panic() {
    let vault = Vault::rename_vault();
    for reads in 0..12 {
        let files = ShrinkingFiles {
            vault: &vault,
            shrunk: "macros/without_ghost_customer.sql",
            reads_left: std::cell::Cell::new(reads),
        };
        let world = World {
            project: &vault.project,
            files: &files,
            render: &vault.renderer,
            open: None,
            unsaved: &[],
        };
        if let Ok(thing) = find_column(&world, "hub_customer", OLD) {
            let _ = plan_rename(&world, &thing, NEW);
        }
    }
}
