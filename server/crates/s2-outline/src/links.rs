//! Ctrl+click targets and the hint after a star.

use s2_draft::{CallArgument, CalledName, TagKind, TextSpan, scan_jinja};

use crate::{LinkCandidate, LinkTarget, StarHint};

/// The quoted names of `ref`, `source` and `doc` calls; a name that is no string
/// literal links nowhere.
pub fn gather_link_candidates(template: &str) -> Vec<LinkCandidate> {
    scan_jinja(template)
        .tags
        .iter()
        .filter(|tag| tag.kind != TagKind::Comment)
        .flat_map(|tag| &tag.calls)
        .flat_map(read_call_targets)
        .collect()
}

fn read_call_targets(call: &CalledName) -> Vec<LinkCandidate> {
    let texts: Option<Vec<(&str, TextSpan)>> = call
        .arguments
        .iter()
        .map(|argument| match argument {
            CallArgument::Text { value, at } => Some((value.as_str(), *at)),
            CallArgument::Other { .. } => None,
        })
        .collect();
    let candidate = |at: TextSpan, target: LinkTarget| LinkCandidate { at, target };
    match (call.name.as_str(), texts.as_deref()) {
        ("ref", Some([(name, at)])) => vec![candidate(*at, model_target(None, name))],
        ("ref", Some([(package, _), (name, at)])) => {
            vec![candidate(*at, model_target(Some(package), name))]
        }
        ("source", Some([(source, source_at), (table, table_at)])) => vec![
            candidate(
                *source_at,
                LinkTarget::Source {
                    source: source.to_string(),
                },
            ),
            candidate(
                *table_at,
                LinkTarget::SourceTable {
                    source: source.to_string(),
                    table: table.to_string(),
                },
            ),
        ],
        ("doc", Some([(name, at)])) => vec![candidate(*at, doc_target(None, name))],
        ("doc", Some([(package, _), (name, at)])) => {
            vec![candidate(*at, doc_target(Some(package), name))]
        }
        _ => Vec::new(),
    }
}

fn model_target(package: Option<&str>, name: &str) -> LinkTarget {
    LinkTarget::Model {
        package: package.map(str::to_string),
        name: name.to_string(),
    }
}

fn doc_target(package: Option<&str>, name: &str) -> LinkTarget {
    LinkTarget::Doc {
        package: package.map(str::to_string),
        name: name.to_string(),
    }
}

/// The tooltip of a link: `Open models/sources.yml, line 8`; the line is 1-based.
pub fn describe_link(path: &str, line: Option<u32>) -> String {
    match line {
        Some(line) => format!("Open {path}, line {line}"),
        None => format!("Open {path}"),
    }
}

/// `None` for a star whose columns are not known.
pub fn describe_star(columns: &[&str]) -> Option<StarHint> {
    let label = match columns.len() {
        0 => return None,
        1 => "1 column".to_string(),
        count => format!("{count} columns"),
    };
    Some(StarHint {
        label,
        tooltip: columns.join("\n"),
    })
}
