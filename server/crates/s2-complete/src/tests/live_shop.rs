//! `live_shop` offline: sources as its YAML lists them, a source the models prove to
//! have more columns than listed opened as dbt S2 opens it, models traced from their
//! SQL. Written by hand: what `count_shared_columns` renders to (a number).

use std::collections::BTreeMap;

use s2_catalog::{Catalog, Column, Completeness, RelationKey, RelationSchema};
use s2_draft::{ProjectNames, ScratchModel, ScratchSource};

use super::fixture::*;
use crate::*;

const DATABASE: &str = MODEL_DATABASE_NAME;

/// Each table of `sources.yml` with the columns it lists.
fn read_sources() -> Vec<(String, Vec<String>)> {
    let text = std::fs::read_to_string(fixtures().join("live_shop/models/sources.yml"))
        .unwrap();
    let mut tables: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let Some(name) = line.trim().strip_prefix("- name: ") else {
            continue;
        };
        match line.len() - line.trim_start().len() {
            6 => tables.push((name.to_string(), Vec::new())),
            10 => tables
                .last_mut()
                .expect("a table before its columns")
                .1
                .push(name.to_string()),
            _ => {}
        }
    }
    tables
}

fn prepare_catalog(tables: &[(String, Vec<String>)], partial: &[String]) -> Catalog {
    let mut catalog = Catalog::new();
    for (table, columns) in tables {
        let mut schema = RelationSchema::declared(
            columns.iter().map(|name| Column::named(name)).collect(),
        );
        if partial.contains(table) {
            schema.completeness = Completeness::Open;
        }
        catalog.update_or_create_relation(RelationKey::new(DATABASE, table), schema);
    }
    catalog
}

pub(crate) fn prepare_live_shop() -> Fixture {
    let tables = read_sources();
    let sources = tables
        .iter()
        .map(|(table, columns)| SourceInfo {
            source: "shop".into(),
            table: table.clone(),
            relation: RelationKey::new(DATABASE, table),
            columns: match columns.is_empty() {
                true => DeclaredColumns::NotDeclared,
                false => DeclaredColumns::Declared(columns.clone()),
            },
        })
        .collect::<Vec<_>>();
    let project = fixtures().join("live_shop");
    let mut files = Vec::new();
    gather_files(&project.join("models"), &mut files);
    files.sort();
    let mut templates = BTreeMap::new();
    let mut models = Vec::new();
    for path in files.iter().filter(|path| has_extension(path, "sql")) {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let template = std::fs::read_to_string(path).unwrap();
        let materialized = ["ephemeral", "incremental"]
            .into_iter()
            .find(|kind| template.contains(&format!("materialized='{kind}'")))
            .unwrap_or("view");
        templates.insert(name.clone(), template);
        models.push(ModelInfo {
            kind: ModelKind::Model,
            relation: RelationKey::new(DATABASE, &name),
            materialized: materialized.into(),
            key_columns: Vec::new(),
            file: path
                .strip_prefix(&project)
                .unwrap()
                .to_string_lossy()
                .to_string(),
            columns: Vec::new(),
            name,
        });
    }
    let names = ProjectNames {
        models: models
            .iter()
            .map(|model| ScratchModel {
                name: model.name.clone(),
                relation: format!("{DATABASE}.{}", model.name),
            })
            .collect(),
        sources: sources
            .iter()
            .map(|source| ScratchSource {
                source: source.source.clone(),
                table: source.table.clone(),
                relation: format!("{DATABASE}.{}", source.table),
            })
            .collect(),
    };
    // As dbt S2 does: every listed source open once; one the models read an unlisted
    // column of stays open.
    let every_table: Vec<String> =
        tables.iter().map(|(table, _)| table.clone()).collect();
    let mut fixture = Fixture {
        catalog: prepare_catalog(&tables, &every_table),
        models,
        sources,
        macros: Vec::new(),
        variables: Vec::new(),
        usage: UsageCounts::default(),
        functions: TestFunctions,
        names,
        templates,
    };
    trace_models(&mut fixture);
    let partial: Vec<String> = tables
        .iter()
        .filter(|(table, columns)| {
            let read = fixture
                .usage
                .gather_columns_read(&[RelationKey::new(DATABASE, table)]);
            read.iter().any(|(column, _)| {
                !columns
                    .iter()
                    .any(|listed| listed.eq_ignore_ascii_case(column))
            })
        })
        .map(|(table, _)| table.clone())
        .collect();
    fixture.catalog = prepare_catalog(&tables, &partial);
    trace_models(&mut fixture);
    fixture
}
