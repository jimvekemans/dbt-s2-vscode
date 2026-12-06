//! A generated dbt project shaped like `lint_vault`: sources with typed columns, stars,
//! CTEs with joins, chunked models and YAML entries.

use std::fmt::Write as _;
use std::path::Path;

/// How big a project to make.
pub struct Size {
    pub models: usize,
    pub source_tables: usize,
    pub columns_per_table: usize,
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A tenth of the models read a source; every other model reads one to three of the
/// models made before it. Names and shapes are fixed: the same size gives the same
/// project.
pub fn generate_project(root: &Path, size: &Size) {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lint_vault");
    write(
        &root.join("macros/import_chunked.sql"),
        &std::fs::read_to_string(fixture.join("macros/import_chunked.sql")).unwrap(),
    );
    write(
        &root.join("profiles.yml"),
        &std::fs::read_to_string(fixture.join("profiles.yml")).unwrap(),
    );
    write(
        &root.join("dbt_project.yml"),
        "name: big\nversion: \"1.0.0\"\nconfig-version: 2\nprofile: lint_vault\n\nmodel-paths: [\"models\"]\nmacro-paths: [\"macros\"]\n\nmodels:\n  big:\n    +materialized: view\n",
    );
    write(&root.join(".gitignore"), "target/\nlogs/\ndbt_packages/\n");
    let mut sources = String::from(
        "version: 2\n\nsources:\n  - name: raw\n    database: raw_vault\n    schema: raw_vault\n    tables:\n",
    );
    let mut tables: Vec<(String, Vec<String>)> = Vec::new();
    for table in 0..size.source_tables {
        let mut columns = vec![
            ("key", "char(32)"),
            ("name", "varchar(120)"),
            ("amount", "decimal(18,2)"),
            ("created_ts", "datetime(6)"),
        ]
        .into_iter()
        .map(|(name, kind)| (name.to_string(), kind.to_string()))
        .collect::<Vec<_>>();
        while columns.len() < size.columns_per_table {
            columns.push((format!("extra_{}", columns.len()), "varchar(40)".into()));
        }
        let name = format!("raw_t{table}");
        let _ = writeln!(sources, "      - name: {name}\n        columns:");
        for (column, kind) in &columns {
            let _ = writeln!(
                sources,
                "          - name: {column}\n            data_type: {kind}"
            );
        }
        tables.push((name, columns.into_iter().map(|(name, _)| name).collect()));
    }
    write(&root.join("models/sources.yml"), &sources);

    let mut models: Vec<(String, Vec<String>)> = Vec::new();
    let mut entries: Vec<(String, String, Vec<String>)> = Vec::new();
    let first_layer = (size.models / 10).max(1);
    for index in 0..first_layer {
        let (table, columns) = &tables[index % tables.len()];
        let name = format!("hub_{index}");
        let columns: Vec<String> = columns.iter().take(8).cloned().collect();
        let text = match index % 5 {
            0 => format!("select * from {{{{ source('raw', '{table}') }}}}\n"),
            _ => format!(
                "select {} from {{{{ source('raw', '{table}') }}}}\n",
                columns.join(", ")
            ),
        };
        write(&root.join(format!("models/raw_vault/{name}.sql")), &text);
        let shard = columns[0].clone();
        entries.push((
            "raw_vault".into(),
            name.clone(),
            vec!["materialized: table".into(), format!("shard_key: {shard}")],
        ));
        models.push((name, columns));
    }
    for index in 0..size.models.saturating_sub(first_layer) {
        let name = format!("m_{index}");
        let folder = if index % 3 == 0 { "staging" } else { "marts" };
        let reads: Vec<(String, Vec<String>)> = (0..[1, 2, 2, 3][index % 4])
            .map(|step| models[(index * 7 + step * 13 + 1) % models.len()].clone())
            .collect();
        let chunked = index % 4 == 0;
        let mut ctes = Vec::new();
        for (step, (read, columns)) in reads.iter().enumerate() {
            let filter = match chunked && step == 0 {
                true => format!("\n    {{{{ chunk_where('{}') }}}}", columns[0]),
                false => String::new(),
            };
            ctes.push(format!(
                "{read} as (\n    select * from {{{{ ref('{read}') }}}}{filter}\n)"
            ));
        }
        let (first, first_columns) = &reads[0];
        let mut items: Vec<String> = first_columns
            .iter()
            .take(4)
            .map(|column| format!("{first}.{column}"))
            .collect();
        let mut joins = String::new();
        for (read, columns) in reads.iter().skip(1) {
            let _ = writeln!(
                joins,
                "    join {read} on {read}.{} = {first}.{}",
                columns[0], first_columns[0]
            );
            items.push(format!("{read}.{} as {read}_{}", columns[1], columns[1]));
        }
        let mut names: Vec<String> = first_columns.iter().take(4).cloned().collect();
        names.extend(
            reads
                .iter()
                .skip(1)
                .map(|(read, c)| format!("{read}_{}", c[1])),
        );
        if first_columns.iter().any(|column| column == "amount") {
            items.push(format!(
                "sum({first}.amount) over (partition by {first}.{}) as total",
                first_columns[0]
            ));
            names.push("total".into());
        }
        let text = format!(
            "with {},\njoined as (\n    select\n        {}\n    from {first}\n{joins})\nselect * from joined\n",
            ctes.join(",\n"),
            items.join(",\n        "),
        );
        write(&root.join(format!("models/{folder}/{name}.sql")), &text);
        let mut config = vec!["materialized: table".to_string()];
        if chunked {
            config.extend([
                "chunks: 4".into(),
                "full_refresh_strategy: swap".into(),
                format!("shard_key: {}", names[0]),
            ]);
        }
        entries.push((folder.into(), name.clone(), config));
        models.push((name, names));
    }
    for folder in ["raw_vault", "staging", "marts"] {
        let mut yaml = String::from("version: 2\n\nmodels:\n");
        for (_, name, config) in entries.iter().filter(|(found, ..)| found == folder) {
            let _ = writeln!(yaml, "  - name: {name}\n    config:");
            for line in config {
                let _ = writeln!(yaml, "      {line}");
            }
        }
        write(&root.join(format!("models/{folder}/_{folder}.yml")), &yaml);
    }
}

/// A model of about 820 lines of the shape the data-vault teams write: ninety import
/// CTEs of one `ref` each, one CTE that joins them all and renames their columns, and
/// the select over it. Reads the models `hub_0` to `hub_89` of `generate_project`.
pub fn generate_large_model() -> String {
    const READS: usize = 90;
    let mut text = String::from("with\n");
    let mut items = Vec::new();
    let mut joins = Vec::new();
    for index in 0..READS {
        let name = format!("hub_{index}");
        let _ = writeln!(
            text,
            "{name} as (\n    select * from {{{{ ref('{name}') }}}}\n    where key is not null\n),"
        );
        for column in ["key", "name", "amount", "created_ts"] {
            items.push(format!("        {name}.{column} as {name}_{column}"));
        }
        if index > 0 {
            joins.push(format!("    join {name} on {name}.key = hub_0.key"));
        }
    }
    let _ = writeln!(
        text,
        "joined as (\n    select\n{}\n    from hub_0\n{}\n)\nselect * from joined",
        items.join(",\n"),
        joins.join("\n"),
    );
    text
}
