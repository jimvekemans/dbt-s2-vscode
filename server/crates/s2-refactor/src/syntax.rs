//! What the lineage does not say about the compiled SQL of a render: where a name is
//! defined, which select items only pass a column on, and what reads the name of an
//! item.

use std::collections::HashMap;
use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    Expr, Ident, InTarget, JoinConstraint, JoinOperator, ObjectNamePart, Query, Select,
    SelectItem, SetExpr, Spanned, TableFactor, Visit, Visitor,
};
use s2_sql::sqlparser::tokenizer::Span;
use s2_sql::{
    ParsedSql, SqlText, TextSpan, find_model_query, locate_span, parse_statements,
};

/// How a report names a subquery in `from` that has no alias.
pub(crate) const UNNAMED_SUBQUERY: &str = "the subquery";

/// Where a select stands among the branches of a set operation.
#[derive(Debug, Clone, Copy)]
enum Branch {
    First,
    Later,
}

/// Who reads the names of the items of a select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reader {
    /// The model's last select: the model's columns.
    Model,
    /// A CTE or a derived table, by its name.
    Named(String),
    /// A branch of a set operation after the first: its names are not read.
    Position,
    /// A subquery that is only compared: `in ( )`, `exists ( )`, one value.
    Compared,
    /// A select that nothing is known to read.
    Nobody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ItemShape {
    /// A column name and nothing else: `x` or `t.x`.
    Bare {
        name: TextSpan,
    },
    /// `bare` is the column name when the expression is only that.
    Aliased {
        alias: TextSpan,
        expr: TextSpan,
        bare: Option<TextSpan>,
    },
    Computed,
    Wildcard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub span: TextSpan,
    pub shape: ItemShape,
    pub reader: Reader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefinitionKind {
    Cte,
    TableAlias,
}

/// Where a name that other places read is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Definition {
    pub kind: DefinitionKind,
    pub name: String,
    pub at: TextSpan,
    /// The select the name is visible in: the whole statement for a CTE.
    pub scope: TextSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsingName {
    pub name: String,
    pub at: TextSpan,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Syntax {
    pub items: Vec<Item>,
    pub definitions: Vec<Definition>,
    pub usings: Vec<UsingName>,
    pub functions: Vec<(TextSpan, String)>,
    /// Every select, from its `select` to its end, with the number of its inputs.
    pub selects: Vec<SelectInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SelectInfo {
    pub span: TextSpan,
    pub inputs: usize,
    /// What stands after `select` and changes the rows or the plan, as written back:
    /// ` DISTINCT STRAIGHT_JOIN`.
    pub modifiers: String,
}

impl Syntax {
    pub fn find_item_at(&self, span: TextSpan) -> Option<&Item> {
        self.items
            .iter()
            .filter(|item| item.span.contains(span))
            .min_by_key(|item| item.span.len())
    }

    pub fn find_definition_at(&self, at: TextSpan) -> Option<&Definition> {
        self.definitions
            .iter()
            .find(|definition| definition.at == at)
    }
}

pub(crate) struct ParsedRender {
    pub text: SqlText,
    pub syntax: Syntax,
}

/// The syntax of the model's query in `sql`; empty when it does not parse.
pub(crate) fn read_syntax(sql: &str) -> ParsedRender {
    let parsed = parse_statements(sql);
    let syntax = find_model_query(&parsed)
        .map(|query| collect_syntax(query, &parsed))
        .unwrap_or_default();
    ParsedRender {
        text: parsed.text,
        syntax,
    }
}

fn collect_syntax(query: &Query, parsed: &ParsedSql) -> Syntax {
    let mut collector = Collector {
        text: &parsed.text,
        syntax: Syntax::default(),
        query_readers: HashMap::new(),
        select_readers: HashMap::new(),
        statement_span: locate_span(&parsed.text, query.span())
            .unwrap_or(TextSpan::new(0, 0)),
    };
    collector
        .query_readers
        .insert(address(query), Reader::Model);
    let _ = query.visit(&mut collector);
    collector.syntax
}

struct Collector<'t> {
    text: &'t SqlText,
    syntax: Syntax,
    query_readers: HashMap<usize, Reader>,
    select_readers: HashMap<usize, Reader>,
    statement_span: TextSpan,
}

fn address<T>(value: &T) -> usize {
    value as *const T as usize
}

impl Collector<'_> {
    fn locate(&self, span: Span) -> Option<TextSpan> {
        locate_span(self.text, span)
    }

    fn assign_readers(&mut self, body: &SetExpr, reader: Reader, branch: Branch) {
        let reader = match branch {
            Branch::First => reader,
            Branch::Later => Reader::Position,
        };
        match body {
            SetExpr::Select(select) => {
                self.select_readers.insert(address(select.as_ref()), reader);
            }
            SetExpr::Query(query) => {
                self.query_readers.insert(address(query.as_ref()), reader);
            }
            SetExpr::SetOperation { left, right, .. } => {
                self.assign_readers(left, reader.clone(), branch);
                self.assign_readers(right, reader, Branch::Later);
            }
            _ => {}
        }
    }

    fn define(&mut self, kind: DefinitionKind, name: &Ident, scope: TextSpan) {
        if let Some(at) = self.locate(name.span) {
            self.syntax.definitions.push(Definition {
                kind,
                name: name.value.clone(),
                at,
                scope,
            });
        }
    }

    fn collect_select(&mut self, select: &Select, reader: Reader) {
        let scope = self.locate(select.span()).unwrap_or(self.statement_span);
        for item in &select.projection {
            let Some(span) = self.locate(item.span()) else {
                continue;
            };
            let shape = match item {
                SelectItem::UnnamedExpr(expr) => self.read_shape(expr),
                SelectItem::ExprWithAlias { expr, alias } => {
                    let bare = match self.read_shape(expr) {
                        ItemShape::Bare { name } => Some(name),
                        _ => None,
                    };
                    let located = self.locate(alias.span).zip(self.locate(expr.span()));
                    match located {
                        Some((alias, expr)) => ItemShape::Aliased { alias, expr, bare },
                        None => ItemShape::Computed,
                    }
                }
                SelectItem::ExprWithAliases { .. } => ItemShape::Computed,
                SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(..) => {
                    ItemShape::Wildcard
                }
            };
            self.syntax.items.push(Item {
                span,
                shape,
                reader: reader.clone(),
            });
        }
        let mut inputs = 0;
        for from in &select.from {
            inputs += 1 + from.joins.len();
            self.collect_factor(&from.relation, scope);
            for join in &from.joins {
                self.collect_factor(&join.relation, scope);
                self.collect_using(&join.join_operator);
            }
        }
        let modifiers = select
            .distinct
            .iter()
            .map(ToString::to_string)
            .chain(select.select_modifiers.iter().map(ToString::to_string))
            .collect::<String>();
        self.syntax.selects.push(SelectInfo {
            span: scope,
            inputs,
            modifiers,
        });
    }

    fn read_shape(&self, expr: &Expr) -> ItemShape {
        let name = match expr {
            Expr::Identifier(ident) => Some(ident),
            Expr::CompoundIdentifier(parts) => parts.last(),
            _ => None,
        };
        match name.and_then(|ident| self.locate(ident.span)) {
            Some(name) => ItemShape::Bare { name },
            None => ItemShape::Computed,
        }
    }

    fn collect_factor(&mut self, factor: &TableFactor, scope: TextSpan) {
        let alias = match factor {
            TableFactor::Table { alias, .. } | TableFactor::Derived { alias, .. } => {
                alias
            }
            _ => &None,
        };
        if let Some(alias) = alias {
            self.define(DefinitionKind::TableAlias, &alias.name, scope);
        }
    }

    fn collect_using(&mut self, operator: &JoinOperator) {
        let constraint = match operator {
            JoinOperator::Join(constraint)
            | JoinOperator::Inner(constraint)
            | JoinOperator::Left(constraint)
            | JoinOperator::LeftOuter(constraint)
            | JoinOperator::Right(constraint)
            | JoinOperator::RightOuter(constraint)
            | JoinOperator::FullOuter(constraint) => constraint,
            _ => return,
        };
        let (JoinConstraint::Using(names) | JoinConstraint::UsingAlias(names, _)) =
            constraint
        else {
            return;
        };
        for name in names {
            for part in &name.0 {
                let ObjectNamePart::Identifier(ident) = part else {
                    continue;
                };
                if let Some(at) = self.locate(ident.span) {
                    self.syntax.usings.push(UsingName {
                        name: ident.value.clone(),
                        at,
                    });
                }
            }
        }
    }
}

impl Visitor for Collector<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        let reader = self
            .query_readers
            .get(&address(query))
            .cloned()
            .unwrap_or(Reader::Nobody);
        if let Some(with) = &query.with {
            for cte in &with.cte_tables {
                self.query_readers.insert(
                    address(cte.query.as_ref()),
                    Reader::Named(cte.alias.name.value.clone()),
                );
                let scope = self.statement_span;
                self.define(DefinitionKind::Cte, &cte.alias.name, scope);
            }
        }
        self.assign_readers(&query.body, reader, Branch::First);
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        let reader = self
            .select_readers
            .get(&address(select))
            .cloned()
            .unwrap_or(Reader::Nobody);
        self.collect_select(select, reader);
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        if let TableFactor::Derived {
            subquery, alias, ..
        } = factor
        {
            let reader = match alias {
                Some(alias) => Reader::Named(alias.name.value.clone()),
                None => Reader::Named(UNNAMED_SUBQUERY.to_string()),
            };
            self.query_readers
                .insert(address(subquery.as_ref()), reader);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        match expr {
            Expr::Subquery(query)
            | Expr::Exists {
                subquery: query, ..
            } => {
                self.query_readers
                    .insert(address(query.as_ref()), Reader::Compared);
            }
            Expr::In {
                target: InTarget::Subquery(query),
                ..
            } => {
                self.query_readers
                    .insert(address(query.as_ref()), Reader::Compared);
            }
            Expr::Function(function) => {
                let written: Vec<&Ident> = function
                    .name
                    .0
                    .iter()
                    .filter_map(|part| part.as_ident())
                    .collect();
                if let Some(last) = written.last()
                    && let Some(at) = self.locate(last.span)
                {
                    self.syntax.functions.push((at, last.value.clone()));
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}
