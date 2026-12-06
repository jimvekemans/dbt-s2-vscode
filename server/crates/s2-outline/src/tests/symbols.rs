use std::time::{Duration, Instant};

use super::*;

fn symbol(
    name: &str,
    kind: SymbolKind,
    container: Option<&str>,
    file: &str,
    line: Option<u32>,
) -> ProjectSymbol {
    ProjectSymbol {
        name: name.to_string(),
        kind,
        container: container.map(str::to_string),
        file: file.to_string(),
        line,
    }
}

/// What the server would know of `lint_vault`: its models from the files, its source
/// tables and their columns from `models/sources.yml`, the columns of the raw vault
/// models, and its macro.
fn lint_vault_symbols() -> SymbolTable {
    let mut symbols = Vec::new();
    for (path, _) in fixture_sql_files() {
        let Some(file) = path.strip_prefix("lint_vault/") else {
            continue;
        };
        if !file.starts_with("models/") {
            continue;
        }
        let name = Path::new(file).file_stem().unwrap().to_str().unwrap();
        symbols.push(symbol(name, SymbolKind::Model, None, file, None));
    }
    let sources = read_fixture("lint_vault/models/sources.yml");
    let mut table = None;
    for (index, line) in sources.lines().enumerate() {
        let number = index as u32 + 1;
        let Some(name) = line.trim_start().strip_prefix("- name: ") else {
            continue;
        };
        let indent = line.len() - line.trim_start().len();
        match indent {
            6 => {
                table = Some(name);
                symbols.push(symbol(
                    name,
                    SymbolKind::Source,
                    Some("raw"),
                    "models/sources.yml",
                    Some(number),
                ));
            }
            10 => symbols.push(symbol(
                name,
                SymbolKind::Column(Owner::Source),
                Some(&format!("raw.{}", table.unwrap())),
                "models/sources.yml",
                Some(number),
            )),
            _ => {}
        }
    }
    let model_columns: &[(&str, &[&str])] = &[
        (
            "hub_customer",
            &["hub_customer_hkey", "customer_bk", "dv_load_ts"],
        ),
        (
            "sat_customer",
            &[
                "hub_customer_hkey",
                "customer_name",
                "country_code",
                "segment",
                "dv_load_ts",
            ],
        ),
    ];
    for (model, columns) in model_columns {
        let file = format!("models/raw_vault/{model}.sql");
        for column in *columns {
            symbols.push(symbol(
                column,
                SymbolKind::Column(Owner::Model),
                Some(model),
                &file,
                None,
            ));
        }
    }
    symbols.push(symbol(
        "import_chunked",
        SymbolKind::Macro,
        None,
        "macros/import_chunked.sql",
        Some(2),
    ));
    SymbolTable::new(symbols)
}

fn describe_kind(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Model => "model",
        SymbolKind::Source => "source",
        SymbolKind::Seed => "seed",
        SymbolKind::Snapshot => "snapshot",
        SymbolKind::Macro => "macro",
        SymbolKind::Column(_) => "column",
    }
}

fn describe_found(found: &[&ProjectSymbol]) -> Vec<String> {
    found
        .iter()
        .map(|symbol| {
            let place = match symbol.line {
                Some(line) => format!("{}:{line}", symbol.file),
                None => symbol.file.clone(),
            };
            format!(
                "{} {} {place}",
                symbol.display_name(),
                describe_kind(symbol.kind)
            )
        })
        .collect()
}

#[test]
fn symbols_are_found_in_the_goldens_order() {
    let table = lint_vault_symbols();
    let blocks = golden_blocks("symbols");
    for (query, block) in ["hub_cust", "chunk", "sat_c.seg"].iter().zip(&blocks) {
        let found = search_symbols(query, &table, 200);
        assert_eq!(describe_found(&found), squeeze(block), "{query}");
    }
}

#[test]
fn a_name_that_starts_with_the_text_comes_first() {
    let table = lint_vault_symbols();
    let found = describe_found(&search_symbols("customer", &table, 200));
    let first_contained = found
        .iter()
        .position(|line| !line.starts_with("customer"))
        .unwrap();
    assert!(
        found[..first_contained]
            .iter()
            .all(|line| line.starts_with("customer"))
    );
    assert!(
        found[first_contained..]
            .iter()
            .all(|line| !line.starts_with("customer"))
    );
    assert_eq!(search_symbols("CUSTOMER", &table, 3).len(), 3);
}

#[test]
fn columns_are_searched_only_with_a_dot() {
    let table = lint_vault_symbols();
    let without_dot = describe_found(&search_symbols("segment", &table, 200));
    assert_eq!(
        without_dot,
        ["ref_segment model models/marts/ref_segment.sql"]
    );
    let with_dot = describe_found(&search_symbols(".segment", &table, 200));
    assert_eq!(
        with_dot,
        [
            "sat_customer.segment column models/raw_vault/sat_customer.sql",
            "raw.sat_customer.segment column models/sources.yml:24",
        ]
    );
    let source = describe_found(&search_symbols("raw.hub", &table, 200));
    assert_eq!(source[0], "raw.hub_customer source models/sources.yml:8");
    assert!(source[1..].iter().all(|line| line.contains(" column ")));
}

/// 2,000 models, 200 macros and 35,000 columns, named like a real project.
fn generate_large_table() -> SymbolTable {
    let words = [
        "customer", "order", "payment", "shipment", "product", "invoice", "account",
    ];
    let layers = ["hub", "sat", "link", "stg", "dim", "fct", "int", "ref"];
    let mut symbols = Vec::new();
    for index in 0..2_000 {
        let name = format!(
            "{}_{}_{index:04}",
            layers[index % layers.len()],
            words[index % words.len()]
        );
        let file = format!("models/{}/{name}.sql", layers[index % layers.len()]);
        for column in 0..17 + index % 2 {
            let column_name = format!(
                "{}_{column}_{}",
                words[(index + column) % words.len()],
                ["hkey", "bk", "ts", "amount"][column % 4]
            );
            symbols.push(symbol(
                &column_name,
                SymbolKind::Column(Owner::Model),
                Some(&name),
                &file,
                None,
            ));
        }
        symbols.push(symbol(&name, SymbolKind::Model, None, &file, None));
    }
    for index in 0..200 {
        let name = format!("{}_macro_{index}", words[index % words.len()]);
        symbols.push(symbol(
            &name,
            SymbolKind::Macro,
            None,
            &format!("macros/{name}.sql"),
            Some(1),
        ));
    }
    SymbolTable::new(symbols)
}

#[test]
fn a_search_over_a_large_project_is_fast() {
    let table = generate_large_table();
    assert!(table.len() >= 2_000 + 200 + 35_000, "{}", table.len());
    let budget = match cfg!(debug_assertions) {
        true => Duration::from_millis(100),
        false => Duration::from_millis(5),
    };
    for query in [
        "c",
        "customer",
        "sat_order_00",
        "zzz",
        "hub.order",
        ".",
        "dim_customer.customer_1",
    ] {
        let started = Instant::now();
        let found = search_symbols(query, &table, 200);
        let took = started.elapsed();
        println!("{query:>24}: {} found in {took:?}", found.len());
        assert!(found.len() <= 200);
        assert!(took < budget, "{query} took {took:?}");
    }
}
