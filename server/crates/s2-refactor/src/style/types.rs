//! The offline type of an expression in the compiled SQL of a render: what `s2-types`
//! proves from the columns the trace resolved, and nothing it does not.

use s2_graph::ProjectLineage;
use s2_lineage::{BaseColumn, SymbolKind};
use s2_sql::TextSpan;
use s2_sql::sqlparser::ast::Ident;
use s2_types::{
    ColumnTypes, SqlType, TypeAnswer, WhyNot, infer_expression_type, read_column_type,
};

use super::sql::parse_expression;
use crate::syntax::{Item, ItemShape, Reader};
use crate::view::{RenderView, Symbol, Target};

/// A chain of CTE columns this long is a loop.
const LONGEST_CHAIN: usize = 32;

/// One render of the model, traced, with the columns of the project around it.
#[derive(Clone, Copy)]
pub(crate) struct RenderTypes<'a> {
    pub render: &'a RenderView<'a>,
    pub project: &'a ProjectLineage,
}

impl RenderTypes<'_> {
    /// The type of the expression written at `at` in the compiled SQL.
    pub fn infer_at(&self, at: TextSpan) -> TypeAnswer {
        self.infer_within(at, 0)
    }

    fn infer_within(&self, at: TextSpan, depth: usize) -> TypeAnswer {
        let Some(expression) = parse_expression(self.render.compiled.slice(at)) else {
            return TypeAnswer::NotKnown(WhyNot::ExpressionNotCovered);
        };
        let scope = Scope {
            types: self,
            within: at,
            depth,
        };
        infer_expression_type(&expression, &scope)
    }

    fn find_base_type(&self, column: &BaseColumn) -> Option<SqlType> {
        let id = self.project.resolve_column(column);
        let node = self.project.find_node(&id.node)?;
        let data_type = node.find_column(&id.column)?.data_type.as_deref()?;
        Some(read_column_type(data_type))
    }

    /// The type of the select item at `at`, or of the column `name` that a star there
    /// passes on.
    fn find_definition_type(
        &self,
        at: TextSpan,
        name: &str,
        depth: usize,
    ) -> Option<SqlType> {
        if depth > LONGEST_CHAIN {
            return None;
        }
        if self.render.is_star(at) {
            return self.find_type_through_star(at, name, depth);
        }
        let item = self.find_item(at)?;
        let written = match &item.shape {
            ItemShape::Bare { name } => *name,
            ItemShape::Aliased { expr, .. } => *expr,
            ItemShape::Computed => item.find_extent(self.render.compiled.as_str()),
            ItemShape::Wildcard => return None,
        };
        match self.infer_within(written, depth + 1) {
            TypeAnswer::Known(sql_type) => Some(sql_type),
            TypeAnswer::NotKnown(_) => None,
        }
    }

    fn find_item(&self, at: TextSpan) -> Option<&Item> {
        let sql = self.render.compiled.as_str();
        let items = &self.render.syntax.items;
        items
            .iter()
            .find(|item| item.span == at || item.find_extent(sql) == at)
            .or_else(|| items.iter().find(|item| at.contains(item.span)))
    }

    /// A column that comes through `select *`: from the relations and CTEs named right
    /// after the star, before the next column. Sources that disagree give no type.
    fn find_type_through_star(
        &self,
        star: TextSpan,
        column: &str,
        depth: usize,
    ) -> Option<SqlType> {
        let following = self
            .render
            .symbols
            .iter()
            .filter(|symbol| symbol.at.start >= star.end)
            .take_while(|symbol| !is_column(symbol))
            .filter(|symbol| {
                matches!(symbol.kind, SymbolKind::Relation | SymbolKind::Cte)
            });
        let mut found: Vec<Option<SqlType>> = Vec::new();
        for symbol in following {
            for target in &symbol.targets {
                let answer = match target {
                    Target::Relation(relation) => self.find_base_type(&BaseColumn {
                        relation: relation.clone(),
                        column: column.to_string(),
                    }),
                    Target::Definition(_) => {
                        self.find_cte_column_type(&symbol.name, column, depth)
                    }
                    Target::Column(_) => None,
                };
                found.push(answer);
            }
        }
        agree(found)
    }

    fn find_cte_column_type(
        &self,
        cte: &str,
        column: &str,
        depth: usize,
    ) -> Option<SqlType> {
        let sql = self.render.compiled.as_str();
        let named = |item: &&Item| {
            item.reader == Reader::Named(cte.to_string())
                && name_of_item(item, sql)
                    .is_some_and(|name| name.eq_ignore_ascii_case(column))
        };
        let item = self.render.syntax.items.iter().find(named);
        match item {
            Some(item) => self.find_definition_type(item.span, column, depth + 1),
            None => {
                let star = self.render.syntax.items.iter().find(|item| {
                    item.reader == Reader::Named(cte.to_string())
                        && item.shape == ItemShape::Wildcard
                })?;
                self.find_type_through_star(star.span, column, depth + 1)
            }
        }
    }
}

fn is_column(symbol: &Symbol) -> bool {
    matches!(symbol.kind, SymbolKind::Column | SymbolKind::ColumnAlias)
}

/// The one type every source gives, when each gives one.
fn agree(found: Vec<Option<SqlType>>) -> Option<SqlType> {
    let mut types = found.into_iter();
    let first = types.next()??;
    types
        .all(|other| other.as_ref() == Some(&first))
        .then_some(first)
}

/// The name a select item gives its column, when it gives one.
fn name_of_item<'s>(item: &Item, sql: &'s str) -> Option<&'s str> {
    let span = match &item.shape {
        ItemShape::Bare { name } => *name,
        ItemShape::Aliased { alias, .. } => *alias,
        ItemShape::Computed | ItemShape::Wildcard => return None,
    };
    let written = sql.get(span.start..span.end)?;
    let last = written.rsplit('.').next()?;
    Some(last.trim_matches(|c| c == '`' || c == '"'))
}

/// The names inside one expression, as the trace resolved them.
struct Scope<'a, 'b> {
    types: &'a RenderTypes<'b>,
    within: TextSpan,
    depth: usize,
}

impl ColumnTypes for Scope<'_, '_> {
    fn find_column_type(&self, name: &[Ident]) -> Option<SqlType> {
        let column = &name.last()?.value;
        let found: Vec<Option<SqlType>> = self
            .types
            .render
            .symbols
            .iter()
            .filter(|symbol| {
                is_column(symbol)
                    && self.within.contains(symbol.at)
                    && symbol.name.eq_ignore_ascii_case(column)
            })
            .map(|symbol| self.find_symbol_type(symbol, column))
            .collect();
        agree(found)
    }
}

impl Scope<'_, '_> {
    fn find_symbol_type(&self, symbol: &Symbol, column: &str) -> Option<SqlType> {
        match symbol.targets.as_slice() {
            [Target::Column(base)] => self.types.find_base_type(base),
            [Target::Definition(at)] => {
                self.types.find_definition_type(*at, column, self.depth + 1)
            }
            _ => None,
        }
    }
}
