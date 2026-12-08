//! Every column, every place, and a column that very many models read.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use s2_catalog::SchemaLookup;

use super::column::{apply_change_for_tests, round_trip};
use super::golden::golden;
use super::vault::{Vault, read_fixture_files};

const WRITTEN_OUT: &str = "the * is written out";
use crate::{
    Refusal, describe_refusal, find_column, find_thing, plan_rename, verify_change_set,
};

/// Whether a sentence is one of the golden's, with its blanks filled in.
fn is_golden_sentence(sentence: &str) -> bool {
    let mut templates: Vec<String> =
        golden("refused", 3).lines().map(str::to_string).collect();
    // The two sentences the golden shows with their words, and their blanks.
    templates.push(
        "The CTE {cte} is written by {call} on line {line}, not in this file.".into(),
    );
    templates.push(
        "After the rename, {name} at {file}:{line}:{column} could be a column of {a} or of {b}."
            .into(),
    );
    templates.push("{model} already has a column {column}.".into());
    templates.iter().any(|template| {
        let pieces: Vec<&str> = template
            .split(['{', '}'])
            .enumerate()
            .filter(|(index, _)| index % 2 == 0)
            .map(|(_, piece)| piece)
            .collect();
        let mut rest = sentence;
        for (index, piece) in pieces.iter().enumerate() {
            match rest.find(piece) {
                Some(at) if index > 0 || at == 0 => rest = &rest[at + piece.len()..],
                _ => return false,
            }
        }
        pieces.last().is_none_or(|last| sentence.ends_with(last))
    })
}

#[test]
fn every_column_of_the_fixture_renames_or_is_refused_with_a_sentence() {
    let vault = Vault::rename_vault();
    let world = vault.world();
    let (mut proven, mut refused, mut round_trips) = (0, 0, 0);
    for node in vault.project.snapshot.enabled_nodes() {
        let shown = crate::column::display_node(node);
        let columns = vault
            .project
            .catalog
            .find_relation(&node.relation)
            .map(|(_, schema)| schema.columns.clone())
            .unwrap_or_default();
        for column in columns {
            let new = format!("{}_x", column.name);
            let place = format!("{shown}.{}", column.name);
            let planned = find_column(&world, &shown, &column.name)
                .and_then(|thing| plan_rename(&world, &thing, &new));
            match planned {
                Ok(changes) => {
                    proven += 1;
                    let verdict = verify_change_set(&world, &changes);
                    assert!(verdict.is_proven(), "{place}: {:?}", verdict.differences);
                    if let Some((_, end)) =
                        round_trip(&vault, &shown, &column.name, &new)
                    {
                        round_trips += 1;
                        // A `*` that was written out stays written out.
                        let written_out: Vec<&std::path::Path> = changes
                            .edits
                            .iter()
                            .filter(|edit| edit.reason.as_deref() == Some(WRITTEN_OUT))
                            .map(|edit| edit.file.as_path())
                            .collect();
                        for (path, text) in &vault.files {
                            if !written_out.contains(&path.as_path()) {
                                assert_eq!(
                                    &end.files[path],
                                    text,
                                    "{place} renamed back: {}",
                                    path.display()
                                );
                            }
                        }
                    }
                }
                Err(refusal) => {
                    refused += 1;
                    let sentence = describe_refusal(&refusal);
                    assert!(is_golden_sentence(&sentence), "{place}: {sentence}");
                }
            }
        }
    }
    println!("{proven} proven, {refused} refused, {round_trips} renamed back");
    assert!(proven > 40);
}

#[test]
fn every_place_of_every_fixture_file_answers() {
    let sentences = ["There is no name here to rename."];
    let mut answered = (0usize, 0usize);
    for project in ["rename_vault", "lint_vault"] {
        let vault = Vault::from_files(read_fixture_files(project));
        let world = vault.world();
        for (file, text) in &vault.files {
            let mut offsets: Vec<usize> =
                text.char_indices().map(|(at, _)| at).collect();
            offsets.push(text.len());
            for offset in offsets {
                match find_thing(&world, file, offset) {
                    Ok(_) => answered.0 += 1,
                    Err(refusal) => {
                        answered.1 += 1;
                        let sentence = describe_refusal(&refusal);
                        let known = sentences.contains(&sentence.as_str())
                            || is_golden_sentence(&sentence);
                        assert!(known, "{}@{offset}: {sentence}", file.display());
                    }
                }
            }
        }
    }
    println!("{} things, {} sentences", answered.0, answered.1);
    assert!(answered.0 > 1000);
}

/// One hub and `readers` models that each read its column `k`.
fn wide_project(readers: usize) -> Vault {
    let mut files: BTreeMap<PathBuf, String> = BTreeMap::new();
    files.insert(
        "models/sources.yml".into(),
        "version: 2\n\nsources:\n  - name: raw\n    database: raw_vault\n    tables:\n      - name: t\n        columns:\n          - name: k\n          - name: v\n".into(),
    );
    files.insert(
        "models/hub.sql".into(),
        "select k, v from {{ source('raw', 't') }}\n".into(),
    );
    for index in 0..readers {
        files.insert(
            format!("models/reader_{index}.sql").into(),
            "select k, v from {{ ref('hub') }}\n".into(),
        );
    }
    Vault::from_files(files)
}

#[test]
fn a_column_read_by_300_models_is_planned_in_time() {
    let vault = wide_project(300);
    let world = vault.world();
    let before = vault.renderer.renders.get();
    let started = Instant::now();
    let thing = find_column(&world, "hub", "k").unwrap();
    let changes = match plan_rename(&world, &thing, "hub_key") {
        Ok(changes) => changes,
        Err(refusal) => panic!("{}", describe_refusal(&refusal)),
    };
    let took = started.elapsed();
    let renders = vault.renderer.renders.get() - before;
    println!("300 readers: planned in {took:?} with {renders} renders");
    assert_eq!(changes.edits.len(), 1 + 300);
    assert_eq!(renders, 301);
    assert!(took.as_secs() < 30, "{took:?}");
    let _ = (apply_change_for_tests, Refusal::NoName);
}
