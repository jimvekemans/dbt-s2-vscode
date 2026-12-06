//! Links to SingleStore's own documentation pages, as its function list names them.

use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocsLink {
    /// The docs' own spelling, shown after `SingleStore: `.
    pub label: String,
    pub url: String,
}

/// `data/docs-links.tsv`: one page per line, `<label><TAB><url>`.
pub(crate) fn read_docs_links() -> &'static [DocsLink] {
    static LINKS: OnceLock<Vec<DocsLink>> = OnceLock::new();
    LINKS.get_or_init(|| {
        include_str!("../data/docs-links.tsv")
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(label, url)| DocsLink {
                label: label.trim().to_string(),
                url: url.trim().to_string(),
            })
            .collect()
    })
}

/// Any page by its label, also one that names no function (`LIKE, NOT LIKE`).
pub fn find_docs_link(label: &str) -> Option<&'static DocsLink> {
    read_docs_links().iter().find(|link| link.label == label)
}

/// The pages that cover a function: a page of its own first, then shared pages.
pub(crate) fn gather_docs_links(name: &str) -> Vec<DocsLink> {
    let mut links: Vec<&DocsLink> = read_docs_links()
        .iter()
        .filter(|link| {
            list_covered_names(&link.label)
                .iter()
                .any(|cover| cover.covers(name))
        })
        .collect();
    links.sort_by_key(|link| !link.label.eq_ignore_ascii_case(name));
    for alias in read_alias_links(name) {
        if !links.iter().any(|link| link.url == alias.url) {
            links.push(alias);
        }
    }
    links.into_iter().cloned().collect()
}

/// `data/docs-aliases.tsv`: pages that name a function by another spelling than their
/// label (the LCASE page also names LOWER), `<name><TAB><url>`.
fn read_alias_links(name: &str) -> Vec<&'static DocsLink> {
    include_str!("../data/docs-aliases.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .filter(|(alias, _)| *alias == name)
        .filter_map(|(_, url)| read_docs_links().iter().find(|link| link.url == url))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Cover {
    Name(String),
    /// `JSON_EXTRACT_<type>`, `BSON_NORMALIZE_*`: every name that starts so.
    Prefix(String),
}

impl Cover {
    fn covers(&self, name: &str) -> bool {
        match self {
            Cover::Name(covered) => covered == name,
            Cover::Prefix(prefix) => name.starts_with(prefix.as_str()),
        }
    }
}

/// `NVL and IFNULL` covers `nvl` and `ifnull`; `TRUNC (date)` covers `trunc`;
/// `JSON_INCLUDE/EXCLUDE_MASK` covers `json_include_mask` and `json_exclude_mask`.
fn list_covered_names(label: &str) -> Vec<Cover> {
    let mut parts = vec![label.to_string()];
    for separator in [", ", " and ", " And ", " or "] {
        parts = parts
            .iter()
            .flat_map(|part| {
                part.split(separator)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    parts
        .iter()
        .flat_map(|part| {
            let part = part.split(" ...").next().unwrap_or(part);
            let part = part.split(" (").next().unwrap_or(part);
            let part = part.trim().trim_end_matches("()").to_lowercase();
            expand_shared_suffix(&part)
        })
        .map(|part| match part.find(['<', '*']) {
            Some(at) => Cover::Prefix(part[..at].to_string()),
            None => Cover::Name(part),
        })
        .collect()
}

/// `json_include/exclude_mask` is `json_include_mask` and `json_exclude_mask`.
fn expand_shared_suffix(part: &str) -> Vec<String> {
    let Some((left, right)) = part.split_once('/') else {
        return vec![part.to_string()];
    };
    let (Some(left_end), Some(right_start)) = (left.rfind('_'), right.find('_')) else {
        return vec![part.to_string()];
    };
    vec![
        format!("{left}{}", &right[right_start..]),
        format!("{}{right}", &left[..=left_end]),
    ]
}
