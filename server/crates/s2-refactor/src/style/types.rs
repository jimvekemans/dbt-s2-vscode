//! The offline type of an expression in the compiled SQL of a render: what `s2-types`
//! proves from the columns the trace resolved, and nothing it does not.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use s2_graph::ProjectLineage;
use s2_lineage::{BaseColumn, SymbolKind};
use s2_sql::TextSpan;
use s2_sql::sqlparser::ast::Ident;
use s2_types::{
    ColumnTypes, SqlType, TypeAnswer, WhyNot, infer_expression_type, read_column_type,
};

use super::sql::parse_expression;
use crate::syntax::{DefinitionKind, Item, ItemShape, Reader};
use crate::view::{RenderView, Symbol, Target};

/// A chain of CTE columns this long is a loop.
const LONGEST_CHAIN: usize = 32;

/// The most definitions one lookup reads before it gives up.
const MOST_READS: usize = 1024;

/// One render of the model, traced, with the columns of the project around it.
#[derive(Clone, Copy)]
pub(crate) struct RenderTypes<'a> {
    pub render: &'a RenderView<'a>,
    pub project: &'a ProjectLineage,
}

impl RenderTypes<'_> {
    /// The type of the expression written at `at` in the compiled SQL.
    pub fn infer_at(&self, at: TextSpan) -> TypeAnswer {
        Lookup::new(self).infer_within(at, 0)
    }

    fn find_base_type(&self, column: &BaseColumn) -> Option<SqlType> {
        let id = self.project.resolve_column(column);
        let node = self.project.find_node(&id.node)?;
        let data_type = node.find_column(&id.column)?.data_type.as_deref()?;
        Some(read_column_type(data_type))
    }

    fn find_item(&self, at: TextSpan) -> Option<&Item> {
        let sql = self.render.compiled.as_str();
        let items = &self.render.syntax.items;
        items
            .iter()
            .find(|item| item.span == at || item.find_extent(sql) == at)
            .or_else(|| items.iter().find(|item| at.contains(item.span)))
    }

    /// The relations and CTEs that the select of `star` reads in its own `from` and
    /// joins: not those of a subquery inside it, nor of any select after it.
    fn find_sources_of_star(&self, star: TextSpan) -> Vec<&Symbol> {
        let selects = &self.render.syntax.selects;
        let Some(own) = selects
            .iter()
            .filter(|select| select.span.contains(star))
            .min_by_key(|select| select.span.len())
        else {
            return Vec::new();
        };
        let inside: Vec<TextSpan> = selects
            .iter()
            .map(|select| select.span)
            .filter(|span| own.span.contains(*span) && *span != own.span)
            .collect();
        self.render
            .symbols
            .iter()
            .filter(|symbol| {
                matches!(symbol.kind, SymbolKind::Relation | SymbolKind::Cte)
                    && own.span.contains(symbol.at)
                    && !inside.iter().any(|span| span.contains(symbol.at))
            })
            .collect()
    }

    /// Whether the name is a CTE defined once; a name defined again (in a nested
    /// `with`) names two CTEs and no lookup by name can tell which.
    fn is_defined_once(&self, cte: &str) -> bool {
        self.render
            .syntax
            .definitions
            .iter()
            .filter(|definition| {
                definition.kind == DefinitionKind::Cte
                    && definition.name.eq_ignore_ascii_case(cte)
            })
            .count()
            == 1
    }
}

/// What a lookup asks of the render, once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Question {
    /// The column that the select item or the star at `at` gives.
    Definition { at: TextSpan, column: String },
    /// The column of the CTE called `cte`.
    CteColumn { cte: String, column: String },
}

enum Asked {
    /// Being answered: a question that asks itself has no answer.
    Open,
    Answered(Option<SqlType>),
}

/// A lookup that has read as many definitions as it may.
struct ReadsSpent;

/// One lookup of the type of one expression. It asks each question once and reads a
/// bounded number of definitions, so no model can make it loop or run deep: a lookup
/// that reaches a bound answers *not known*.
struct Lookup<'a, 'b> {
    types: &'a RenderTypes<'b>,
    asked: RefCell<HashMap<Question, Asked>>,
    reads: Cell<usize>,
}

impl<'a, 'b> Lookup<'a, 'b> {
    fn new(types: &'a RenderTypes<'b>) -> Lookup<'a, 'b> {
        Lookup {
            types,
            asked: RefCell::new(HashMap::new()),
            reads: Cell::new(0),
        }
    }

    fn infer_within(&self, at: TextSpan, depth: usize) -> TypeAnswer {
        let Some(expression) = parse_expression(self.types.render.compiled.slice(at))
        else {
            return TypeAnswer::NotKnown(WhyNot::ExpressionNotCovered);
        };
        let scope = Scope {
            lookup: self,
            within: at,
            depth,
        };
        infer_expression_type(&expression, &scope)
    }

    fn spend_read(&self) -> Result<(), ReadsSpent> {
        let reads = self.reads.get();
        if reads >= MOST_READS {
            return Err(ReadsSpent);
        }
        self.reads.set(reads + 1);
        Ok(())
    }

    /// The answer to `question`, found by `find` the first time it is asked.
    fn answer_once(
        &self,
        question: Question,
        find: impl FnOnce() -> Option<SqlType>,
    ) -> Option<SqlType> {
        match self.asked.borrow().get(&question) {
            Some(Asked::Open) => return None,
            Some(Asked::Answered(answer)) => return answer.clone(),
            None => {}
        }
        self.spend_read().ok()?;
        self.asked
            .borrow_mut()
            .insert(question.clone(), Asked::Open);
        let answer = find();
        self.asked
            .borrow_mut()
            .insert(question, Asked::Answered(answer.clone()));
        answer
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
        let question = Question::Definition {
            at,
            column: name.to_ascii_lowercase(),
        };
        self.answer_once(question, || self.read_definition_type(at, name, depth))
    }

    fn read_definition_type(
        &self,
        at: TextSpan,
        name: &str,
        depth: usize,
    ) -> Option<SqlType> {
        if self.types.render.is_star(at) {
            return self.find_type_through_star(at, name, depth);
        }
        let item = self.types.find_item(at)?;
        let written = match &item.shape {
            ItemShape::Bare { name } => *name,
            ItemShape::Aliased { expr, .. } => *expr,
            ItemShape::Computed => {
                item.find_extent(self.types.render.compiled.as_str())
            }
            ItemShape::Wildcard => return None,
        };
        match self.infer_within(written, depth + 1) {
            TypeAnswer::Known(sql_type) => Some(sql_type),
            TypeAnswer::NotKnown(_) => None,
        }
    }

    /// A column that comes through `select *`: from the relations and CTEs that the
    /// star's select reads. Sources that disagree give no type.
    fn find_type_through_star(
        &self,
        star: TextSpan,
        column: &str,
        depth: usize,
    ) -> Option<SqlType> {
        if depth > LONGEST_CHAIN {
            return None;
        }
        let mut found: Vec<Option<SqlType>> = Vec::new();
        for symbol in self.types.find_sources_of_star(star) {
            for target in &symbol.targets {
                let answer = match target {
                    Target::Relation(relation) => {
                        self.types.find_base_type(&BaseColumn {
                            relation: relation.clone(),
                            column: column.to_string(),
                        })
                    }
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
        if depth > LONGEST_CHAIN || !self.types.is_defined_once(cte) {
            return None;
        }
        let question = Question::CteColumn {
            cte: cte.to_string(),
            column: column.to_ascii_lowercase(),
        };
        self.answer_once(question, || self.read_cte_column_type(cte, column, depth))
    }

    fn read_cte_column_type(
        &self,
        cte: &str,
        column: &str,
        depth: usize,
    ) -> Option<SqlType> {
        let sql = self.types.render.compiled.as_str();
        let items = &self.types.render.syntax.items;
        let named = |item: &&Item| {
            item.reader == Reader::Named(cte.to_string())
                && name_of_item(item, sql)
                    .is_some_and(|name| name.eq_ignore_ascii_case(column))
        };
        match items.iter().find(named) {
            Some(item) => self.find_definition_type(item.span, column, depth + 1),
            None => {
                let star = items.iter().find(|item| {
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
    lookup: &'a Lookup<'a, 'b>,
    within: TextSpan,
    depth: usize,
}

impl ColumnTypes for Scope<'_, '_> {
    fn find_column_type(&self, name: &[Ident]) -> Option<SqlType> {
        let column = &name.last()?.value;
        let found: Vec<Option<SqlType>> = self
            .lookup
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
            [Target::Column(base)] => self.lookup.types.find_base_type(base),
            [Target::Definition(at)] => {
                self.lookup
                    .find_definition_type(*at, column, self.depth + 1)
            }
            _ => None,
        }
    }
}
