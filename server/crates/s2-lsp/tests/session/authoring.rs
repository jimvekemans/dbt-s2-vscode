//! The sessions of the authoring panels: which node a file defines, the sources to
//! declare, a file written with `ref()` and `source()`, and the documentation of a model.

use super::*;

/// The tests of this module, run by the main of `session` after its own.
pub(super) const TESTS: &[Test] = &[
    (
        "the_node_of_a_file_is_named_as_ref_takes_it",
        the_node_of_a_file_is_named_as_ref_takes_it,
    ),
    (
        "the_sources_no_yaml_declares_are_listed_and_declared_in_a_preview",
        the_sources_no_yaml_declares_are_listed_and_declared_in_a_preview,
    ),
    (
        "planning_sources_refuses_a_place_it_cannot_write_and_never_writes",
        planning_sources_refuses_a_place_it_cannot_write_and_never_writes,
    ),
    (
        "the_tables_of_a_model_and_of_scratch_sql_are_written_as_calls",
        the_tables_of_a_model_and_of_scratch_sql_are_written_as_calls,
    ),
    (
        "an_unknown_table_with_nothing_near_is_offered_as_a_source",
        an_unknown_table_with_nothing_near_is_offered_as_a_source,
    ),
    (
        "the_documentation_of_a_model_with_an_entry_is_read_from_its_sql_and_its_yaml",
        the_documentation_of_a_model_with_an_entry_is_read_from_its_sql_and_its_yaml,
    ),
    (
        "the_documentation_of_a_model_without_an_entry_says_where_one_would_be_written",
        the_documentation_of_a_model_without_an_entry_says_where_one_would_be_written,
    ),
    (
        "the_documentation_of_a_properties_file_follows_the_entry_under_the_position",
        the_documentation_of_a_properties_file_follows_the_entry_under_the_position,
    ),
    (
        "the_documentation_of_what_is_no_model_is_null",
        the_documentation_of_what_is_no_model_is_null,
    ),
    (
        "the_documentation_of_a_model_whose_text_cannot_be_read_is_stale",
        the_documentation_of_a_model_whose_text_cannot_be_read_is_stale,
    ),
    (
        "describe_answers_an_edit_that_applies_as_it_is_and_writes_nothing",
        describe_answers_an_edit_that_applies_as_it_is_and_writes_nothing,
    ),
    (
        "describe_creates_the_file_of_a_model_without_an_entry",
        describe_creates_the_file_of_a_model_without_an_entry,
    ),
    (
        "describe_refuses_with_a_sentence_and_says_when_there_is_nothing_to_write",
        describe_refuses_with_a_sentence_and_says_when_there_is_nothing_to_write,
    ),
];

fn the_node_of_a_file_is_named_as_ref_takes_it() {
    let mut client = start_lint_vault("node-of-file", &[], json!({}));
    let model = client.uri("models/marts/dim_customer.sql");
    let found = client.request("dbtS2/nodeOfFile", json!({"uri": model}));
    assert_eq!(found["name"], "dim_customer");
    assert_eq!(found["kind"], "model");
    assert_eq!(found["node"], "model.lint_vault.dim_customer");
    let macro_file = client.uri("macros/import_chunked.sql");
    let none = client.request("dbtS2/nodeOfFile", json!({"uri": macro_file}));
    assert_eq!(none, Value::Null);
    let elsewhere =
        client.request("dbtS2/nodeOfFile", json!({"uri": "untitled:Untitled-1"}));
    assert_eq!(elsewhere, Value::Null);
    client.shutdown();
}

const INVOICES_MODEL: &str = "models/marts/invoice_totals.sql";
const SHOP_MACRO: &str = "macros/shop_orders.sql";

/// A model that reads a table by hand that no source declares, and a macro that calls a
/// source no YAML declares (a call in a model would stop the project from loading).
fn start_with_undeclared_sources(name: &str) -> Client {
    let reads = "select invoice_id, amount\nfrom raw_vault.invoices\n";
    let call = "{% macro read_shop_orders() %}select * from {{ source('shop', 'orders') }}{% endmacro %}\n";
    start_lint_vault(
        name,
        &[(INVOICES_MODEL, reads), (SHOP_MACRO, call)],
        json!({}),
    )
}

fn range_of_text(text: &str, needle: &str) -> Value {
    let start = text.find(needle).unwrap();
    let (line, character) = position_of(text, start);
    let (end_line, end_character) = position_of(text, start + needle.len());
    json!({"start": {"line": line, "character": character},
           "end": {"line": end_line, "character": end_character}})
}

fn the_sources_no_yaml_declares_are_listed_and_declared_in_a_preview() {
    let mut client = start_with_undeclared_sources("missing-sources");
    let found = client.request("dbtS2/missingSources", json!({}));
    let items = found["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{found}");
    let call = &items[0];
    assert_eq!(call["kind"], "undeclaredCall");
    assert_eq!(call["source"], "shop");
    assert_eq!(call["table"], "orders");
    assert_eq!(call["database"], Value::Null);
    assert_eq!(call["readers"], 1);
    assert_eq!(call["suggestedFile"], Value::Null);
    assert_eq!(call["knownColumns"], 0);
    assert_eq!(call["readBy"][0]["uri"], client.uri(SHOP_MACRO));
    assert_eq!(
        call["readBy"][0]["range"],
        range_of_text(&client.text(SHOP_MACRO), "source('shop', 'orders')")
    );
    let table = &items[1];
    assert_eq!(table["kind"], "handWrittenTable");
    assert_eq!(table["source"], "raw");
    assert_eq!(table["table"], "invoices");
    assert_eq!(table["database"], "raw_vault");
    assert_eq!(table["readers"], 1);
    assert_eq!(table["suggestedFile"], "models/sources.yml");
    assert_eq!(table["readBy"][0]["uri"], client.uri(INVOICES_MODEL));
    assert_eq!(
        table["readBy"][0]["range"],
        range_of_text(&client.text(INVOICES_MODEL), "raw_vault.invoices")
    );
    assert_eq!(
        found["sourceFiles"],
        json!([{"file": "models/sources.yml", "sources": ["raw"]}])
    );
    assert_eq!(found["newFile"], "models/sources.yml");

    let saved = client.text("models/sources.yml");
    let planned = client.request(
        "dbtS2/planSources",
        json!({"items": [
            {"source": "raw", "table": "invoices", "database": "raw_vault",
             "file": "models/sources.yml"},
            {"source": "shop", "table": "orders", "file": "models/shop.yml"},
        ]}),
    );
    assert_eq!(planned["outcome"], "changes");
    assert_eq!(planned["message"], "Declared 2 tables in 2 files.");
    assert_eq!(
        planned["files"],
        json!([
            client.uri("models/sources.yml"),
            client.uri("models/shop.yml")
        ])
    );
    let operations = planned["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 3, "{planned}");
    assert_eq!(
        operations[0]["textDocument"]["uri"],
        client.uri("models/sources.yml")
    );
    assert_eq!(operations[0]["edits"][0]["annotationId"], "dbt-s2-change");
    let written = operations[0]["edits"][0]["newText"].as_str().unwrap();
    assert!(written.ends_with("      - name: invoices\n"), "{written:?}");
    assert_eq!(operations[1]["kind"], "create");
    assert_eq!(operations[1]["uri"], client.uri("models/shop.yml"));
    let created = operations[2]["edits"][0]["newText"].as_str().unwrap();
    assert_eq!(
        created,
        "version: 2\n\nsources:\n  - name: shop\n    tables:\n      - name: orders\n"
    );
    assert_eq!(
        planned["edit"]["changeAnnotations"]["dbt-s2-change"]["needsConfirmation"],
        true
    );
    // Nothing is written: the editor makes the edit.
    assert_eq!(client.text("models/sources.yml"), saved);
    assert!(!client.root.join("models/shop.yml").exists());
    client.shutdown();
}

fn planning_sources_refuses_a_place_it_cannot_write_and_never_writes() {
    let mut client = start_with_undeclared_sources("plan-sources-refused");
    let outside = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "invoices", "file": "macros/sources.yml"}]}),
    );
    assert_eq!(outside["outcome"], "refused");
    assert_eq!(
        outside["message"],
        "macros/sources.yml is not in a folder of models, where sources are declared."
    );
    assert_eq!(outside["edit"], Value::Null);
    assert_eq!(outside["files"], json!([]));
    let escaping = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "invoices", "file": "models/../../x.yml"}]}),
    );
    assert_eq!(escaping["outcome"], "refused");
    let declared = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "hub_customer", "file": "models/sources.yml"}]}),
    );
    assert_eq!(declared["outcome"], "refused");
    assert_eq!(
        declared["message"],
        "raw.hub_customer is declared already in models/sources.yml."
    );
    let nothing = client.request("dbtS2/planSources", json!({"items": []}));
    assert_eq!(nothing["outcome"], "nothing");
    assert_eq!(
        nothing["message"],
        "There is no table to declare as a source."
    );
    let linked = client.root.join("models/linked.yml");
    let elsewhere = client.root.parent().unwrap().join("elsewhere.yml");
    std::fs::write(&elsewhere, "version: 2\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
    let through_a_link = client.request(
        "dbtS2/planSources",
        json!({"items": [{"source": "raw", "table": "invoices", "file": "models/linked.yml"}]}),
    );
    assert_eq!(through_a_link["outcome"], "refused");
    assert_eq!(
        through_a_link["message"],
        "models/linked.yml is a link to a file outside the project, and dbt S2 does not write there."
    );
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "version: 2\n");
    client.shutdown();
}

fn open_scratch_sql(client: &mut Client, uri: &str, text: &str) {
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "sql", "version": 1,
                                "text": text}}),
    );
}

fn convert_to_model(client: &mut Client, uri: &str) -> Value {
    client.request("dbtS2/convertToModel", json!({"uri": uri}))
}

fn the_tables_of_a_model_and_of_scratch_sql_are_written_as_calls() {
    let by_hand = "select h.hub_customer_hkey, s.customer_name\nfrom raw_vault.hub_customer as h\njoin analytics.sat_customer as s on s.hub_customer_hkey = h.hub_customer_hkey\njoin archive.old_orders as o on true\n";
    let model = "models/marts/by_hand.sql";
    let mut client =
        start_lint_vault("convert-to-model", &[(model, by_hand)], json!({}));
    let uri = client.uri(model);
    let result = convert_to_model(&mut client, &uri);
    assert_eq!(result["outcome"], "changes", "{result}");
    assert_eq!(result["message"], "Wrote 2 tables as ref() or source().");
    assert_eq!(result["replaced"], 2);
    assert_eq!(result["unknownTables"], json!(["archive.old_orders"]));
    assert_eq!(result["text"], Value::Null);
    let operations = result["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 1, "{result}");
    let edits: Vec<(&str, &str)> = operations[0]["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            (
                edit["newText"].as_str().unwrap(),
                edit["annotationId"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        edits,
        [
            ("{{ source('raw', 'hub_customer') }}", "dbt-s2-change"),
            ("{{ ref('sat_customer') }}", "dbt-s2-change"),
        ]
    );
    assert_eq!(client.text(model), by_hand);

    let one = "select h.hub_customer_hkey\nfrom raw_vault.hub_customer as h;\n";
    open_scratch_sql(&mut client, "untitled:Untitled-1", one);
    let scratch = convert_to_model(&mut client, "untitled:Untitled-1");
    assert_eq!(scratch["outcome"], "changes", "{scratch}");
    assert_eq!(
        scratch["text"],
        "select h.hub_customer_hkey\nfrom {{ source('raw', 'hub_customer') }} as h\n"
    );
    assert_eq!(scratch["edit"], Value::Null);
    assert_eq!(scratch["replaced"], 1);
    assert_eq!(scratch["unknownTables"], json!([]));

    open_scratch_sql(&mut client, "untitled:Untitled-2", "select 1;\nselect 2;\n");
    let two = convert_to_model(&mut client, "untitled:Untitled-2");
    assert_eq!(two["outcome"], "refused");
    assert_eq!(
        two["message"],
        "A model is one select, and this has 2 statements."
    );
    assert_eq!(two["text"], Value::Null);
    let macro_uri = client.uri("macros/import_chunked.sql");
    let macro_file = convert_to_model(&mut client, &macro_uri);
    assert_eq!(macro_file["outcome"], "refused");
    assert_eq!(
        macro_file["message"],
        "macros/import_chunked.sql is not a model of the project: Convert to dbt Model works on a model, or on SQL outside the project."
    );
    let plain_uri = client.uri("models/marts/dim_customer.sql");
    let plain = convert_to_model(&mut client, &plain_uri);
    assert_eq!(plain["outcome"], "nothing", "{plain}");
    assert_eq!(
        plain["message"],
        "No table is written as ref() or source()."
    );
    client.shutdown();
}

fn an_unknown_table_with_nothing_near_is_offered_as_a_source() {
    let reads = "select old_id\nfrom archive.old_orders\n";
    let model = "models/marts/old_orders_copy.sql";
    let mut client =
        start_lint_vault("add-source-action", &[(model, reads)], json!({}));
    let hint = client
        .diagnostics_for(model)
        .into_iter()
        .find(|diagnostic| diagnostic["code"] == "unknown-table")
        .expect("a hint for the unknown table");
    assert_eq!(hint["severity"], 4);
    let actions = client.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": client.uri(model)}, "range": hint["range"],
               "context": {"diagnostics": [hint]}}),
    );
    let actions = actions.as_array().unwrap();
    let titles: Vec<&str> = actions
        .iter()
        .map(|action| action["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles[0], "Add archive.old_orders as a source…",
        "{titles:?}"
    );
    let action = &actions[0];
    assert_eq!(action["kind"], "quickfix");
    assert_eq!(action["command"]["command"], "dbtS2.addSource");
    assert_eq!(
        action["command"]["arguments"],
        json!(["archive.old_orders"])
    );
    assert_eq!(action["edit"], Value::Null);
    client.shutdown();
}

const ORDER_TOTALS: &str = "models/marts/order_totals.sql";
const ORDER_TOTALS_SQL: &str =
    "select hub_order_hkey, amount\nfrom {{ ref('dim_order') }}\n";

/// The properties file of the marts, with the entry of `dim_customer` as a person who has
/// documented it writes it: a description, tests, a column the model no longer returns.
fn documented_marts() -> String {
    let saved = std::fs::read_to_string(lint_vault().join(MARTS_YAML)).unwrap();
    let plain = "  - name: dim_customer\n    config:\n      materialized: table\n      shard_key: customer_hkey\n      sort_key: [customer_bk]\n    columns:\n      - name: hub_customer_hkey\n      - name: customer_bk\n      - name: customer_name\n      - name: customer_email\n      - name: country_code\n";
    assert!(saved.contains(plain), "the fixture changed");
    let documented = "  - name: dim_customer\n    description: One row per customer.\n    config:\n      materialized: table\n      shard_key: customer_hkey\n      sort_key: [customer_bk]\n    columns:\n      - name: hub_customer_hkey\n        description: The key.\n        data_tests:\n          - unique\n          - not_null\n      - name: customer_bk\n        description: |-\n          The customer number,\n          as the shop gives it.\n      - name: customer_name\n      - name: customer_email\n        description: No longer in the model.\n      - name: country_code\n";
    saved.replace(plain, documented)
}

fn start_documented(name: &str) -> Client {
    start_lint_vault(
        name,
        &[
            (MARTS_YAML, &documented_marts()),
            (ORDER_TOTALS, ORDER_TOTALS_SQL),
        ],
        json!({}),
    )
}

fn model_docs(client: &mut Client, relative: &str) -> Value {
    let uri = client.uri(relative);
    client.request("dbtS2/modelDocs", json!({"textDocument": {"uri": uri}}))
}

fn column_of<'a>(docs: &'a Value, name: &str) -> &'a Value {
    docs["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|column| column["name"] == name)
        .unwrap_or_else(|| panic!("no column {name} in {docs}"))
}

fn the_documentation_of_a_model_with_an_entry_is_read_from_its_sql_and_its_yaml() {
    let mut client = start_documented("docs-with-entry");
    let docs = model_docs(&mut client, DIM);
    assert_eq!(docs["node"], "model.lint_vault.dim_customer");
    assert_eq!(docs["name"], "dim_customer");
    assert_eq!(docs["kind"], "model");
    assert_eq!(docs["materialization"], "table");
    assert_eq!(docs["tags"], json!([]));
    assert_eq!(docs["uri"], client.uri(DIM));
    assert_eq!(docs["writesTo"], MARTS_YAML);
    assert_eq!(docs["createsFile"], false);
    assert_eq!(docs["description"], "One row per customer.");
    assert_eq!(docs["descriptionReadOnly"], false);
    assert_eq!(docs["notEditable"], Value::Null);
    assert_eq!(docs["stale"], false);
    assert_eq!(docs["tests"], json!([]));
    assert_eq!(docs["entry"]["uri"], client.uri(MARTS_YAML));
    let marts = client.text(MARTS_YAML);
    assert_eq!(
        docs["entry"]["range"],
        range_of_text(&marts, "dim_customer")
    );
    let names: Vec<&str> = docs["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["name"].as_str().unwrap())
        .collect();
    // What the model returns, in its order, then what only the file lists.
    assert_eq!(
        names,
        [
            "hub_customer_hkey",
            "customer_bk",
            "customer_name",
            "country_code",
            "customer_email"
        ]
    );
    let key = column_of(&docs, "hub_customer_hkey");
    assert_eq!(key["state"], "described");
    assert_eq!(key["description"], "The key.");
    assert_eq!(key["tests"], json!(["unique", "not_null"]));
    assert_eq!(key["readOnly"], false);
    assert_eq!(key["dataType"], "char(32)");
    let number = column_of(&docs, "customer_bk");
    assert_eq!(number["state"], "described");
    assert_eq!(
        number["description"],
        "The customer number,\nas the shop gives it."
    );
    let name = column_of(&docs, "customer_name");
    assert_eq!(name["state"], "listed");
    assert_eq!(name["description"], "");
    assert_eq!(name["dataType"], "varchar(120)");
    let gone = column_of(&docs, "customer_email");
    assert_eq!(gone["state"], "notReturned");
    assert_eq!(gone["description"], "No longer in the model.");
    // The neighbours: models and sources by the name `ref` or `source` takes, with a file.
    let parents: Vec<(&str, &str)> = docs["parents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|parent| {
            (
                parent["name"].as_str().unwrap(),
                parent["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        parents,
        [("hub_customer", "model"), ("sat_customer", "model")]
    );
    assert_eq!(
        docs["parents"][0]["uri"],
        client.uri("models/raw_vault/hub_customer.sql")
    );
    assert_eq!(docs["children"], json!([]));
    client.shutdown();
}

fn the_documentation_of_a_model_without_an_entry_says_where_one_would_be_written() {
    let mut client = start_documented("docs-without-entry");
    let docs = model_docs(&mut client, ORDER_TOTALS);
    assert_eq!(docs["node"], "model.lint_vault.order_totals");
    assert_eq!(docs["materialization"], "view");
    assert_eq!(docs["entry"], Value::Null);
    assert_eq!(docs["description"], "");
    // The one list of its folder takes the entry: no new file.
    assert_eq!(docs["writesTo"], MARTS_YAML);
    assert_eq!(docs["createsFile"], false);
    assert_eq!(docs["notEditable"], Value::Null);
    let states: Vec<(&str, &str)> = docs["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| {
            (
                column["name"].as_str().unwrap(),
                column["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [("hub_order_hkey", "notInYaml"), ("amount", "notInYaml")]
    );
    assert_eq!(docs["parents"][0]["name"], "dim_order");
    // A folder with no list: a file named like the model.
    let staging = model_docs(&mut client, "models/staging/stg_orders_stream.sql");
    assert_eq!(staging["writesTo"], "models/staging/stg_orders_stream.yml");
    assert_eq!(staging["createsFile"], true);
    assert_eq!(staging["parents"][0]["name"], "raw.orders_stream");
    assert_eq!(staging["parents"][0]["kind"], "source");
    assert_eq!(
        staging["parents"][0]["uri"],
        client.uri("models/sources.yml")
    );
    client.shutdown();
}

fn the_documentation_of_a_properties_file_follows_the_entry_under_the_position() {
    let mut client = start_documented("docs-from-yaml");
    let marts = client.text(MARTS_YAML);
    let uri = client.uri(MARTS_YAML);
    for (marker, model) in [
        ("One row per customer.", "dim_customer"),
        ("customer_email", "dim_customer"),
        ("name: customer_orders\n", "customer_orders"),
        ("name: fct_order_contract", "fct_order_contract"),
    ] {
        let at = client.at_text(MARTS_YAML, &marts, marker, 2);
        let docs = client.request("dbtS2/modelDocs", at);
        assert_eq!(docs["name"], model, "{marker}: {docs}");
        assert_eq!(
            docs["uri"],
            client.uri(&format!("models/marts/{model}.sql"))
        );
    }
    // Not in an entry: the first line, the blank line before `models:`.
    let nowhere = client.request(
        "dbtS2/modelDocs",
        json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 0}}),
    );
    assert_eq!(nowhere, Value::Null);
    let without =
        client.request("dbtS2/modelDocs", json!({"textDocument": {"uri": uri}}));
    assert_eq!(without, Value::Null);
    // The text on screen wins over the saved file: an entry typed and not saved.
    let typed = marts.replace("One row per customer.", "Typed, not saved.");
    client.open(MARTS_YAML, &typed);
    let at = client.at_text(MARTS_YAML, &typed, "Typed, not saved.", 2);
    let docs = client.request("dbtS2/modelDocs", at);
    assert_eq!(docs["description"], "Typed, not saved.");
    client.shutdown();
}

fn the_documentation_of_what_is_no_model_is_null() {
    let seed = "country_code,country_name\nBE,Belgium\n";
    let seeds =
        "version: 2\n\nseeds:\n  - name: countries\n    description: The countries.\n";
    let mut client = start_lint_vault(
        "docs-no-model",
        &[("seeds/countries.csv", seed), ("models/seeds.yml", seeds)],
        json!({}),
    );
    for relative in [
        "seeds/countries.csv",
        "macros/import_chunked.sql",
        "models/sources.yml",
    ] {
        assert_eq!(model_docs(&mut client, relative), Value::Null, "{relative}");
    }
    let seeds_text = client.text("models/seeds.yml");
    let in_seed = client.at_text("models/seeds.yml", &seeds_text, "The countries.", 2);
    assert_eq!(client.request("dbtS2/modelDocs", in_seed), Value::Null);
    let sources_text = client.text("models/sources.yml");
    let in_source =
        client.at_text("models/sources.yml", &sources_text, "hub_customer", 2);
    assert_eq!(client.request("dbtS2/modelDocs", in_source), Value::Null);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": "untitled:Untitled-1", "languageId": "sql",
                                "version": 1, "text": "select 1 as one\n"}}),
    );
    let scratch = client.request(
        "dbtS2/modelDocs",
        json!({"textDocument": {"uri": "untitled:Untitled-1"}}),
    );
    assert_eq!(scratch, Value::Null);
    let outside = client.request(
        "dbtS2/modelDocs",
        json!({"textDocument": {"uri": "file:///nowhere/at/all/model.sql"}}),
    );
    assert_eq!(outside, Value::Null);
    client.shutdown();
}

fn the_documentation_of_a_model_whose_text_cannot_be_read_is_stale() {
    let mut client = start_documented("docs-stale");
    let saved = client.text(DIM);
    client.open(DIM, &saved);
    client.text_analysed(DIM, 1);
    let current = model_docs(&mut client, DIM);
    assert_eq!(current["stale"], false);
    // A column typed and analysed is a column of the tab, and a save may name it.
    let typed = saved.replace(
        "details.country_code",
        "details.country_code,\n    details.segment",
    );
    client.change(DIM, 2, &typed);
    assert_eq!(client.text_analysed(DIM, 2), "current");
    let analysed = model_docs(&mut client, DIM);
    assert_eq!(analysed["stale"], false, "{analysed}");
    assert_eq!(column_of(&analysed, "segment")["state"], "notInYaml");
    // Text that does not read keeps the last columns, and says they are older.
    let broken = saved.replace(" as customers\n", " as customers {{ ref('\n");
    client.change(DIM, 3, &broken);
    assert_eq!(client.text_analysed(DIM, 3), "jinjaIncomplete");
    let stale = model_docs(&mut client, DIM);
    assert_eq!(stale["stale"], true, "{stale}");
    assert_eq!(column_of(&stale, "customer_bk")["state"], "described");
    client.shutdown();
}

/// The text with the edits of a document change applied, as the editor makes them: all
/// positions are counted in the text before any edit.
fn apply_text_edits(text: &str, edits: &Value) -> String {
    let offset = |position: &Value| {
        let line = position["line"].as_u64().unwrap() as usize;
        let character = position["character"].as_u64().unwrap() as usize;
        let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        start + character
    };
    let mut ordered: Vec<(usize, usize, &str)> = edits
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            (
                offset(&edit["range"]["start"]),
                offset(&edit["range"]["end"]),
                edit["newText"].as_str().unwrap(),
            )
        })
        .collect();
    ordered.sort_by_key(|(start, ..)| *start);
    let mut written = String::new();
    let mut copied = 0;
    for (start, end, new_text) in ordered {
        written.push_str(&text[copied..start]);
        written.push_str(new_text);
        copied = end;
    }
    written.push_str(&text[copied..]);
    written
}

fn describe_answers_an_edit_that_applies_as_it_is_and_writes_nothing() {
    let mut client = start_documented("describe-edit");
    let saved = client.text(MARTS_YAML);
    let planned = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer",
        "description": "One row per customer,\nkeyed by hub_customer_hkey.",
        "columns": [
            {"name": "customer_name", "description": "Who the customer is."},
            {"name": "customer_bk", "description": "yes"},
            {"name": "country_code", "description": "Where they live."},
        ]}),
    );
    assert_eq!(planned["outcome"], "changes", "{planned}");
    assert_eq!(
        planned["message"],
        "Wrote 4 descriptions to models/marts/_marts.yml."
    );
    assert_eq!(planned["files"], json!([client.uri(MARTS_YAML)]));
    // Nothing to confirm: no annotation anywhere, so the edit applies as it is.
    let edit = &planned["edit"];
    assert!(edit["changeAnnotations"].is_null(), "{edit}");
    let operations = edit["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 1, "{edit}");
    assert_eq!(operations[0]["textDocument"]["uri"], client.uri(MARTS_YAML));
    let edits = &operations[0]["edits"];
    assert!(
        edits
            .as_array()
            .unwrap()
            .iter()
            .all(|each| each["annotationId"].is_null())
    );
    let written = apply_text_edits(&saved, edits);
    let expected = saved
        .replace(
            "    description: One row per customer.\n",
            "    description: |-\n      One row per customer,\n      keyed by hub_customer_hkey.\n",
        )
        .replace(
            "        description: |-\n          The customer number,\n          as the shop gives it.\n",
            "        description: \"yes\"\n",
        )
        .replace(
            "      - name: customer_name\n",
            "      - name: customer_name\n        description: Who the customer is.\n",
        )
        .replace(
            "      - name: country_code\n",
            "      - name: country_code\n        description: Where they live.\n",
        );
    assert_eq!(written, expected);
    // The server never writes: the editor makes the edit.
    assert_eq!(client.text(MARTS_YAML), saved);
    client.shutdown();
}

fn describe_creates_the_file_of_a_model_without_an_entry() {
    let mut client = start_documented("describe-new-file");
    let planned = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.stg_orders_stream",
               "description": "The orders as the stream gives them.", "columns": []}),
    );
    assert_eq!(planned["outcome"], "changes", "{planned}");
    assert_eq!(
        planned["message"],
        "Wrote 1 description to models/staging/stg_orders_stream.yml."
    );
    let created = client.uri("models/staging/stg_orders_stream.yml");
    assert_eq!(planned["files"], json!([created]));
    let operations = planned["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(operations.len(), 2, "{planned}");
    assert_eq!(operations[0]["kind"], "create");
    assert_eq!(operations[0]["uri"], created);
    assert!(operations[0]["annotationId"].is_null());
    assert_eq!(
        operations[1]["edits"][0]["newText"],
        "version: 2\n\nmodels:\n  - name: stg_orders_stream\n    description: The orders as the stream gives them.\n"
    );
    assert!(operations[1]["edits"][0]["annotationId"].is_null());
    assert!(
        !client
            .root
            .join("models/staging/stg_orders_stream.yml")
            .exists()
    );
    // A model with columns known, in a folder whose one list takes the entry.
    let totals = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.order_totals",
               "columns": [{"name": "amount", "description": "The total."}]}),
    );
    assert_eq!(totals["outcome"], "changes", "{totals}");
    assert_eq!(
        totals["message"],
        "Wrote 1 description to models/marts/_marts.yml."
    );
    let written = apply_text_edits(
        &client.text(MARTS_YAML),
        &totals["edit"]["documentChanges"][0]["edits"],
    );
    assert!(
        written.ends_with("  - name: order_totals\n    description: \"\"\n    columns:\n      - name: hub_order_hkey\n        description: \"\"\n      - name: amount\n        description: The total.\n"),
        "{written}"
    );
    assert!(
        client
            .text(MARTS_YAML)
            .ends_with("data_type: decimal(18,2)\n")
    );
    client.shutdown();
}

fn describe_refuses_with_a_sentence_and_says_when_there_is_nothing_to_write() {
    let mut client = start_documented("describe-refused");
    let nothing = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer",
               "description": "One row per customer.",
               "columns": [{"name": "customer_bk", "description": "The customer number,\nas the shop gives it."}]}),
    );
    assert_eq!(nothing["outcome"], "nothing", "{nothing}");
    assert_eq!(
        nothing["message"],
        "Nothing to write: the descriptions are as the project has them already."
    );
    assert_eq!(nothing["edit"], Value::Null);
    assert_eq!(nothing["files"], json!([]));
    let unknown = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer",
               "columns": [{"name": "nobody", "description": "x"}]}),
    );
    assert_eq!(unknown["outcome"], "refused");
    assert_eq!(
        unknown["message"],
        "nobody is not a column of dim_customer: the model does not return it and its properties file does not list it."
    );
    assert_eq!(unknown["edit"], Value::Null);
    let no_model = client.request(
        "dbtS2/describe",
        json!({"node": "source.lint_vault.raw.hub_customer", "description": "x", "columns": []}),
    );
    assert_eq!(no_model["outcome"], "refused");
    assert_eq!(
        no_model["message"],
        "source.lint_vault.raw.hub_customer is not a model or snapshot of this project, so there is nothing to describe in it."
    );
    let long = "x".repeat(8193);
    let over = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer", "description": long, "columns": []}),
    );
    assert_eq!(over["outcome"], "refused");
    assert_eq!(
        over["message"],
        "The description of dim_customer is 8193 bytes long: a description is at most 8192 bytes."
    );
    // A file saved since the project was read is not what the columns come from.
    let saved = client.text(DIM);
    write_later(&client.root.join(DIM), &format!("{saved}\n"));
    let unread = client.request(
        "dbtS2/describe",
        json!({"node": "model.lint_vault.dim_customer", "description": "Changed.", "columns": []}),
    );
    assert_eq!(unread["outcome"], "refused", "{unread}");
    assert_eq!(
        unread["message"],
        "models/marts/dim_customer.sql changed since dbt S2 last read the project. Try again once it is read."
    );
    client.shutdown();
}
