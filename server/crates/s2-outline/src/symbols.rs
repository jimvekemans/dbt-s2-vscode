//! Go to Symbol in Workspace over the names of a project.

use crate::{ProjectSymbol, SymbolKind};

/// In words, as the symbol picker shows it beside the path.
pub fn describe_kind(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Model => "model",
        SymbolKind::Source => "source",
        SymbolKind::Seed => "seed",
        SymbolKind::Snapshot => "snapshot",
        SymbolKind::Macro => "macro",
        SymbolKind::Column(_) => "column",
    }
}

/// Built once per project; searched on every keystroke.
#[derive(Debug, Clone, Default)]
pub struct SymbolTable {
    /// In the order of equal matches: by kind, then by name.
    symbols: Vec<ProjectSymbol>,
    keys: Vec<SearchKey>,
}

/// The names of one symbol in lower case.
#[derive(Debug, Clone, Default)]
struct SearchKey {
    name: String,
    display: String,
    container: String,
    /// After the container's last dot: `sat_customer` of `raw.sat_customer`.
    container_tail: String,
    is_column: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    Starts,
    Contains,
}

impl SymbolTable {
    pub fn new(mut symbols: Vec<ProjectSymbol>) -> SymbolTable {
        let mut keyed: Vec<(SearchKey, ProjectSymbol)> = symbols
            .drain(..)
            .map(|symbol| (prepare_key(&symbol), symbol))
            .collect();
        keyed.sort_by(|(left_key, left), (right_key, right)| {
            (left.kind, &left_key.display).cmp(&(right.kind, &right_key.display))
        });
        let (keys, symbols) = keyed.into_iter().unzip();
        SymbolTable { symbols, keys }
    }

    pub fn len(&self) -> usize {
        self.symbols.len()
    }

    pub fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }
}

fn prepare_key(symbol: &ProjectSymbol) -> SearchKey {
    let container = symbol
        .container
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    let container_tail = match container.rsplit_once('.') {
        Some((_, tail)) => tail.to_string(),
        None => container.clone(),
    };
    SearchKey {
        name: symbol.name.to_lowercase(),
        display: symbol.display_name().to_lowercase(),
        container,
        container_tail,
        is_column: matches!(symbol.kind, SymbolKind::Column(_)),
    }
}

/// Models, sources, seeds, snapshots and macros by any part of their name; columns
/// only for a text with a dot, `model.column`, each side by any part. A name that
/// starts with the text comes before one that only contains it, then by kind, then by
/// name; at most `limit`. Without case.
pub fn search_symbols<'t>(
    query: &str,
    table: &'t SymbolTable,
    limit: usize,
) -> Vec<&'t ProjectSymbol> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<(Match, usize)> = table
        .keys
        .iter()
        .enumerate()
        .filter_map(|(index, key)| match_key(key, &query).map(|found| (found, index)))
        .collect();
    if found.len() > limit && limit > 0 {
        found.select_nth_unstable(limit - 1);
    }
    found.truncate(limit);
    found.sort_unstable();
    found
        .into_iter()
        .map(|(_, index)| &table.symbols[index])
        .collect()
}

fn match_key(key: &SearchKey, query: &str) -> Option<Match> {
    match (query.rsplit_once('.'), key.is_column) {
        (None, true) => None,
        (None, false) => match_name(&key.name, &key.display, query),
        (Some(_), false) => match_name(&key.display, &key.display, query),
        (Some((container, column)), true) => {
            let contains =
                key.container.contains(container) && key.name.contains(column);
            let starts = (key.container.starts_with(container)
                || key.container_tail.starts_with(container))
                && key.name.starts_with(column);
            match (starts, contains) {
                (true, _) => Some(Match::Starts),
                (false, true) => Some(Match::Contains),
                (false, false) => None,
            }
        }
    }
}

fn match_name(name: &str, display: &str, query: &str) -> Option<Match> {
    if name.starts_with(query) || display.starts_with(query) {
        Some(Match::Starts)
    } else if display.contains(query) {
        Some(Match::Contains)
    } else {
        None
    }
}
