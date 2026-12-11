//! What the tree of the compiled SQL says that the tokens do not: which names are tables
//! that the query reads, which parentheses are derived tables and what stands inside
//! them.

use std::collections::BTreeSet;
use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    Expr, ObjectNamePart, Query, Spanned, TableAlias, TableFactor, Visit, Visitor,
};
use s2_sql::{ParsedSql, TextSpan, locate_span};

/// A table that a select reads by its name, as the compiled SQL writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableRead {
    pub name: TextSpan,
    /// The parts of the name, without quotes.
    pub parts: Vec<String>,
    pub alias: AliasOfRead,
}

/// Whether a read of a table gives it an alias of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AliasOfRead {
    Aliased,
    Bare,
}

/// What a derived table (a subquery in `from` or `join`) is and what it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DerivedTable {
    /// The query inside the parentheses.
    pub query: TextSpan,
    pub lateral: bool,
    pub alias: Option<TextSpan>,
    pub alias_called: String,
    /// `as t(a, b)`: the alias names the columns too.
    pub names_columns: bool,
    /// The qualifiers of the columns written inside, that no table inside defines.
    pub reads_outside: Vec<String>,
    /// How many derived tables stand inside this one, at any depth.
    pub holds_derived: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tree {
    pub tables: Vec<TableRead>,
    pub derived: Vec<DerivedTable>,
    /// The names of every CTE of the statement, at any depth, in lower case.
    pub cte_names: Vec<String>,
}

impl Tree {
    pub fn read(parsed: &ParsedSql) -> Tree {
        let mut reader = Reader {
            text: parsed,
            tree: Tree::default(),
        };
        for statement in &parsed.statements {
            let _ = statement.statement.visit(&mut reader);
        }
        reader.tree
    }

    /// Whether a name stands for a CTE or for a table that the query reads without
    /// saying where it is: a CTE of that name would take its place.
    pub fn takes_name(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.cte_names.contains(&name)
            || self.tables.iter().any(|table| {
                table.parts.len() == 1 && table.parts[0].to_lowercase() == name
            })
    }
}

struct Reader<'a> {
    text: &'a ParsedSql,
    tree: Tree,
}

impl Reader<'_> {
    fn locate(&self, span: s2_sql::sqlparser::tokenizer::Span) -> Option<TextSpan> {
        locate_span(&self.text.text, span)
    }
}

impl Visitor for Reader<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if let Some(with) = &query.with {
            for cte in &with.cte_tables {
                self.tree
                    .cte_names
                    .push(cte.alias.name.value.to_lowercase());
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        match factor {
            TableFactor::Table { name, alias, .. } => {
                let parts: Vec<String> = name
                    .0
                    .iter()
                    .filter_map(|part| match part {
                        ObjectNamePart::Identifier(ident) => Some(ident.value.clone()),
                        ObjectNamePart::Function(_) => None,
                    })
                    .collect();
                if parts.len() == name.0.len()
                    && let Some(at) = self.locate(name.span())
                {
                    let alias = match alias {
                        Some(_) => AliasOfRead::Aliased,
                        None => AliasOfRead::Bare,
                    };
                    self.tree.tables.push(TableRead {
                        name: at,
                        parts,
                        alias,
                    });
                }
            }
            TableFactor::Derived {
                lateral,
                subquery,
                alias,
                ..
            } => {
                if let Some(at) = self.locate(subquery.span()) {
                    let inside = Inside::read(subquery);
                    self.tree.derived.push(DerivedTable {
                        query: at,
                        lateral: *lateral,
                        alias: alias
                            .as_ref()
                            .and_then(|alias| self.locate(alias.name.span)),
                        alias_called: alias
                            .as_ref()
                            .map(|alias| alias.name.value.clone())
                            .unwrap_or_default(),
                        names_columns: alias
                            .as_ref()
                            .is_some_and(|alias| !alias.columns.is_empty()),
                        reads_outside: inside.reads_outside(),
                        holds_derived: inside.derived,
                    });
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

/// What stands inside one query: the qualifiers its columns carry, the names its tables
/// and CTEs give, and how many derived tables it holds.
#[derive(Default)]
struct Inside {
    qualifiers: Vec<String>,
    defined: BTreeSet<String>,
    derived: usize,
}

impl Inside {
    fn read(query: &Query) -> Inside {
        let mut inside = Inside::default();
        let _ = query.visit(&mut inside);
        inside
    }

    fn reads_outside(&self) -> Vec<String> {
        let mut outside: Vec<String> = Vec::new();
        for qualifier in &self.qualifiers {
            if !self.defined.contains(qualifier) && !outside.contains(qualifier) {
                outside.push(qualifier.clone());
            }
        }
        outside
    }
}

fn name_of_alias(alias: &Option<TableAlias>) -> Option<String> {
    alias.as_ref().map(|alias| alias.name.value.to_lowercase())
}

impl Visitor for Inside {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if let Some(with) = &query.with {
            for cte in &with.cte_tables {
                self.defined.insert(cte.alias.name.value.to_lowercase());
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        match factor {
            TableFactor::Table { name, alias, .. } => {
                let called = name_of_alias(alias).or_else(|| {
                    name.0.last().and_then(|part| match part {
                        ObjectNamePart::Identifier(ident) => {
                            Some(ident.value.to_lowercase())
                        }
                        ObjectNamePart::Function(_) => None,
                    })
                });
                self.defined.extend(called);
            }
            TableFactor::Derived { alias, .. } => {
                self.derived += 1;
                self.defined.extend(name_of_alias(alias));
            }
            TableFactor::TableFunction { alias, .. }
            | TableFactor::Function { alias, .. }
            | TableFactor::UNNEST { alias, .. }
            | TableFactor::NestedJoin { alias, .. } => {
                self.defined.extend(name_of_alias(alias));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        if let Expr::CompoundIdentifier(parts) = expr
            && parts.len() >= 2
        {
            self.qualifiers
                .push(parts[parts.len() - 2].value.to_lowercase());
        }
        ControlFlow::Continue(())
    }
}
