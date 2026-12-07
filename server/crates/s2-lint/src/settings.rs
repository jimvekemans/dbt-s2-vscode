//! Rules on the model's settings: `chunk-no-key`, `chunk-output`, `key-column`,
//! `table-keys`.

use s2_catalog::Completeness;
use s2_graph::{NodeLineage, NodeStatus};
use s2_project::{Materialization, ProjectNode, Storage, TableKind, Uniqueness};

use crate::chunks::{find_first_build, has_chunk_tags, is_rebuilt_in_chunks};
use crate::messages;
use crate::{Finding, Place, Rule};

fn finding(node: &ProjectNode, rule: Rule, message: String, at: Place) -> Finding {
    Finding {
        rule,
        severity: rule.severity(),
        node: node.id.clone(),
        message,
        at,
        related: Vec::new(),
    }
}

fn setting(key: &str, item: Option<&str>) -> Place {
    Place::Setting {
        key: key.to_string(),
        item: item.map(str::to_string),
    }
}

/// The settings the chunk rules need: one the snapshot did not keep, because something
/// that reads the environment set it, silences them for the model.
const CHUNK_SETTINGS: [&str; 5] = [
    "chunks",
    "unique_key",
    "chunk_output_by",
    "incremental_strategy",
    "materialized",
];

fn is_table(node: &ProjectNode) -> bool {
    matches!(
        node.config.materialization,
        Materialization::Table | Materialization::Incremental
    )
}

/// `chunks` with neither chunk filters nor a column to split the result on.
pub(crate) fn check_chunk_setup(
    node: &ProjectNode,
    _lineage: &NodeLineage,
) -> Vec<Finding> {
    if node.config.has_dropped(&CHUNK_SETTINGS) {
        return Vec::new();
    }
    let config = &node.config;
    if !is_rebuilt_in_chunks(node)
        || config.incremental_strategy.as_deref() == Some("microbatch")
    {
        return Vec::new();
    }
    let Some(render) =
        find_first_build(node).and_then(|variant| node.find_render(variant))
    else {
        return Vec::new();
    };
    if has_chunk_tags(&render.sql) || config.chunk_output_by.is_some() {
        return Vec::new();
    }
    let chunks = config.chunks.unwrap_or(1);
    let (rule, message) = match config.unique_key.as_slice() {
        [single] => (
            Rule::ChunkOutput,
            messages::chunk_output(&node.name, chunks, single),
        ),
        _ => (Rule::ChunkNoKey, messages::chunk_no_key(&node.name, chunks)),
    };
    vec![finding(node, rule, message, setting("chunks", None))]
}

/// Without backticks or quotes; `None` for an expression or a sort direction.
fn standardize_identifier(name: &str) -> Option<String> {
    let name = name.trim().trim_matches(['`', '"', '\'']);
    let plain = !name.is_empty()
        && !name.starts_with(|character: char| character.is_ascii_digit())
        && name.chars().all(|character| {
            character.is_alphanumeric() || character == '_' || character == '$'
        });
    plain.then(|| name.to_string())
}

pub(crate) fn edit_distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (row, left_char) in left.chars().enumerate() {
        let mut current = vec![row + 1];
        for (column, right_char) in right.iter().enumerate() {
            let substitution = previous[column] + usize::from(left_char != *right_char);
            let deletion = previous[column + 1] + 1;
            let insertion = current[column] + 1;
            current.push(substitution.min(deletion).min(insertion));
        }
        previous = current;
    }
    previous[right.len()]
}

/// A returned column that contains the name or is contained in it, else one within a
/// few edits.
fn find_nearest<'a>(name: &str, returned: &'a [String]) -> Option<&'a str> {
    let name = name.to_lowercase();
    let containing = returned
        .iter()
        .filter(|column| {
            let column = column.to_lowercase();
            column.contains(&name) || name.contains(&column)
        })
        .min_by_key(|column| column.len().abs_diff(name.len()));
    if let Some(column) = containing {
        return Some(column);
    }
    let limit = 2.max(name.chars().count() / 3);
    returned
        .iter()
        .map(|column| (edit_distance(&name, &column.to_lowercase()), column))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, column)| column.as_str())
}

/// Key settings that name a column the model does not return.
pub(crate) fn check_key_columns(
    node: &ProjectNode,
    lineage: &NodeLineage,
) -> Vec<Finding> {
    let config = &node.config;
    let all_known = lineage.status == NodeStatus::Traced
        && lineage.completeness == Completeness::Closed;
    if !is_table(node) || !all_known {
        return Vec::new();
    }
    let returned: Vec<String> = lineage
        .columns
        .iter()
        .map(|column| column.name.clone())
        .collect();
    let returns = |name: &str| {
        returned
            .iter()
            .any(|column| column.eq_ignore_ascii_case(name))
    };
    let mut named: Vec<(&str, &str)> = Vec::new();
    for (key, names) in [
        ("shard_key", &config.shard_key),
        ("sort_key", &config.sort_key),
        ("primary_key", &config.primary_key),
        ("unique_table_key", &config.unique_table_key),
        ("fulltext_key", &config.fulltext_key),
    ] {
        named.extend(names.iter().map(|name| (key, name.as_str())));
    }
    for index in &config.indexes {
        named.extend(index.columns.iter().map(|name| ("indexes", name.as_str())));
    }
    if config.materialization == Materialization::Incremental {
        named.extend(
            config
                .unique_key
                .iter()
                .map(|name| ("unique_key", name.as_str())),
        );
    }
    if let (Some(column), Some(chunks)) = (&config.chunk_output_by, config.chunks)
        && chunks > 1
    {
        named.push(("chunk_output_by", column.as_str()));
    }
    let mut findings = Vec::new();
    for (key, written) in named {
        let Some(name) = standardize_identifier(written) else {
            continue;
        };
        if returns(&name) {
            continue;
        }
        let message = match key {
            "unique_key" => messages::key_column_unique_key(&name, &node.name),
            "chunk_output_by" => {
                messages::key_column_chunk_output_by(&name, &node.name)
            }
            _ => messages::key_column_table(key, &name, &node.name),
        } + &messages::did_you_mean(find_nearest(&name, &returned));
        findings.push(finding(
            node,
            Rule::KeyColumn,
            message,
            setting(key, Some(&name)),
        ));
    }
    findings
}

fn fold(columns: &[String]) -> Vec<String> {
    columns
        .iter()
        .map(|column| column.trim().trim_matches(['`', '"']).to_lowercase())
        .collect()
}

fn contains_all(columns: &[String], required: &[String]) -> bool {
    let columns = fold(columns);
    fold(required).iter().all(|column| columns.contains(column))
}

/// Combinations of key settings SingleStore 10.10 refuses.
pub(crate) fn check_table_keys(node: &ProjectNode) -> Vec<Finding> {
    let config = &node.config;
    if !is_table(node) {
        return Vec::new();
    }
    // A finding is made only when none of the settings it reads was dropped.
    let kept = |keys: &[&str]| !config.has_dropped(keys);
    let model = node.name.as_str();
    let reference = config.table_kind == TableKind::Reference;
    let columnstore = config.storage == Storage::Columnstore;
    let mut findings = Vec::new();
    let refused = |key: &str, message: String| {
        finding(node, Rule::TableKeys, message, setting(key, None))
    };
    if reference && !config.shard_key.is_empty() {
        findings.push(refused("shard_key", messages::table_keys_reference(model)));
    }
    let shard_key = match (
        config.shard_key.is_empty(),
        config.unique_table_key.is_empty(),
    ) {
        (false, _) if !reference => Some((&config.shard_key, ShardKeyFrom::ShardKey)),
        (true, false) if !reference => {
            Some((&config.unique_table_key, ShardKeyFrom::UniqueTableKey))
        }
        _ => None,
    }
    .filter(|_| kept(&["shard_key", "reference"]));
    let mut refused_1744 = false;
    if let Some((shard_key, from)) = shard_key {
        let mut unique: Vec<(&str, &Vec<String>)> = Vec::new();
        if !config.primary_key.is_empty() {
            unique.push(("primary_key", &config.primary_key));
        }
        if from == ShardKeyFrom::ShardKey
            && !config.unique_table_key.is_empty()
            && fold(&config.unique_table_key) != fold(&config.primary_key)
            && kept(&["primary_key"])
        {
            unique.push(("unique_table_key", &config.unique_table_key));
        }
        for index in &config.indexes {
            if index.unique == Uniqueness::Unique {
                unique.push(("indexes", &index.columns));
            }
        }
        for (key, columns) in unique {
            if contains_all(columns, shard_key) {
                continue;
            }
            let listed = messages::list_columns(columns);
            let shard_listed = messages::list_columns(shard_key);
            let message = match from {
                ShardKeyFrom::ShardKey => {
                    messages::table_keys_shard_key(key, &listed, &shard_listed)
                }
                ShardKeyFrom::UniqueTableKey => {
                    messages::table_keys_unique_table_key(key, &listed, &shard_listed)
                }
            };
            findings.push(refused(key, message));
            refused_1744 = true;
        }
    }
    let two_unique_keys = !config.primary_key.is_empty()
        && !config.unique_table_key.is_empty()
        && fold(&config.primary_key) != fold(&config.unique_table_key)
        && (config.primary_key.len() > 1 || config.unique_table_key.len() > 1);
    if two_unique_keys
        && columnstore
        && !reference
        && !refused_1744
        && kept(&["shard_key", "reference", "storage_type"])
    {
        findings.push(refused(
            "primary_key",
            messages::table_keys_two_unique_keys(),
        ));
    }
    let unique_index = config
        .indexes
        .iter()
        .any(|index| index.unique == Uniqueness::Unique);
    if unique_index && columnstore && !reference && kept(&["reference", "storage_type"])
    {
        findings.push(refused("indexes", messages::table_keys_unique_index(model)));
    }
    if !config.fulltext_key.is_empty() && config.storage == Storage::Rowstore {
        findings.push(refused(
            "fulltext_key",
            messages::table_keys_fulltext(model),
        ));
    }
    findings
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShardKeyFrom {
    ShardKey,
    UniqueTableKey,
}
