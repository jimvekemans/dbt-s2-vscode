//! Go to Symbol in Workspace over the names of a project.

use crate::ProjectSymbol;

/// Built once per project; searched on every keystroke.
#[derive(Debug, Clone, Default)]
pub struct SymbolTable {
    symbols: Vec<ProjectSymbol>,
}

impl SymbolTable {
    pub fn new(symbols: Vec<ProjectSymbol>) -> SymbolTable {
        SymbolTable { symbols }
    }

    pub fn len(&self) -> usize {
        self.symbols.len()
    }

    pub fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }
}

pub fn search_symbols<'t>(
    query: &str,
    table: &'t SymbolTable,
    limit: usize,
) -> Vec<&'t ProjectSymbol> {
    let _ = (query, table, limit);
    Vec::new()
}
