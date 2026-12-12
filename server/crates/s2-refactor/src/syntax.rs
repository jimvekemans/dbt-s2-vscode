//! What the lineage does not say about the compiled SQL of a render: where a name is
//! defined, which select items only pass a column on, and what reads the name of an
//! item.

use std::collections::HashMap;
use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    Expr, GroupByExpr, Ident, InTarget, JoinConstraint, JoinOperator, ObjectNamePart,
    OrderByKind, Query, Select, SelectItem, SetExpr, Spanned, TableFactor, Visit,
    Visitor,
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
    /// Where its `group by` and `having` begin, which may read an alias of the select.
    pub grouping_from: Option<usize>,
    /// Where the `order by` of the query stands, when the select is all of the query's
    /// body: the `order by` is not part of the select's span.
    pub ordering: Option<TextSpan>,
    /// What stands after `select` and changes the rows or the plan, in lower case:
    /// ` distinct straight_join`.
    pub modifiers: String,
}

impl Item {
    /// The item as written. The parser's span of an expression stops short of a closing
    /// parenthesis (`upper(c)`), of what follows its last operand (`c is null`), and
    /// starts after the opening one of a cast (`cast(c as char)`).
    pub fn find_extent(&self, sql: &str) -> TextSpan {
        let start = find_item_start(sql, self.span.start);
        TextSpan::new(start, find_item_end(sql, start, self.span.end))
    }
}

/// Words that stand before a parenthesis without being the name of a function.
const NOT_FUNCTIONS: [&str; 14] = [
    "select", "distinct", "all", "where", "and", "or", "in", "on", "then", "else",
    "when", "case", "by", "as",
];

/// Where the item starts: before the name and the parenthesis that the parser's span
/// starts after.
fn find_item_start(sql: &str, parsed: usize) -> usize {
    let mut start = parsed;
    loop {
        let Some(open) = sql[..start].trim_end().strip_suffix('(') else {
            return start;
        };
        let before = open.trim_end();
        let length = before
            .bytes()
            .rev()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        let name = &before[before.len() - length..];
        let is_function = length > 0
            && !NOT_FUNCTIONS
                .iter()
                .any(|word| name.eq_ignore_ascii_case(word));
        if !is_function {
            return start;
        }
        start = before.len() - length;
    }
}

/// Words that start what follows a select list.
const LIST_ENDERS: [&str; 12] = [
    "from",
    "into",
    "where",
    "group",
    "having",
    "order",
    "limit",
    "union",
    "intersect",
    "except",
    "window",
    "qualify",
];

/// Where the select item that starts at `start` ends, `parsed` being where the parser
/// thinks it does: after the `)`, the operand or the operator the span stops short of,
/// before the `,`, the keyword or the bracket that ends the item.
fn find_item_end(sql: &str, start: usize, parsed: usize) -> usize {
    let bytes = sql.as_bytes();
    let mut end = parsed;
    let mut depth = 0usize;
    let mut at = start;
    while at < bytes.len() {
        let byte = bytes[at];
        let past_span = at >= parsed;
        match byte {
            b'\'' | b'"' | b'`' => {
                at = find_quote_end(bytes, at);
                end = end.max(at);
                continue;
            }
            b'-' if bytes.get(at + 1) == Some(&b'-') => {
                at = find_line_end(bytes, at);
                continue;
            }
            b'#' => {
                at = find_line_end(bytes, at);
                continue;
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = sql[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |close| at + 4 + close);
                continue;
            }
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            b',' | b';' if depth == 0 && past_span => break,
            _ if past_span && depth == 0 && starts_word(bytes, at) => {
                let word = find_word_at(sql, at);
                if LIST_ENDERS
                    .iter()
                    .any(|ender| word.eq_ignore_ascii_case(ender))
                {
                    break;
                }
            }
            _ => {}
        }
        if !byte.is_ascii_whitespace() {
            end = end.max(at + 1);
        }
        at += 1;
    }
    end
}

fn starts_word(bytes: &[u8], at: usize) -> bool {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    word(bytes[at]) && (at == 0 || !word(bytes[at - 1]))
}

fn find_word_at(sql: &str, at: usize) -> &str {
    let rest = &sql[at..];
    let length = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        .count();
    &rest[..length]
}

/// The end of the quoted text that starts at `at`: a doubled quote or a backslash does
/// not end it.
fn find_quote_end(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut next = at + 1;
    while next < bytes.len() {
        match bytes[next] {
            b'\\' if quote != b'`' => next += 2,
            byte if byte == quote && bytes.get(next + 1) == Some(&quote) => next += 2,
            byte if byte == quote => return next + 1,
            _ => next += 1,
        }
    }
    bytes.len()
}

fn find_line_end(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(bytes.len(), |line| at + line)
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
        orderings: HashMap::new(),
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
    /// The `order by` of the query whose body is the select, by the select's address.
    orderings: HashMap<usize, TextSpan>,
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
            .map(|words| format!(" {}", words.trim().to_lowercase()))
            .collect::<String>();
        let grouping_from = self.find_grouping_start(select);
        self.syntax.selects.push(SelectInfo {
            span: scope,
            inputs,
            grouping_from,
            ordering: self.orderings.get(&address(select)).copied(),
            modifiers,
        });
    }

    /// From the start of the first item of the query's `order by` to the end of the last.
    fn locate_ordering(&self, query: &Query) -> Option<TextSpan> {
        let OrderByKind::Expressions(items) = &query.order_by.as_ref()?.kind else {
            return None;
        };
        let located: Vec<TextSpan> = items
            .iter()
            .filter_map(|item| self.locate(item.expr.span()))
            .collect();
        let start = located.iter().map(|at| at.start).min()?;
        let end = located.iter().map(|at| at.end).max()?;
        Some(TextSpan::new(start, end))
    }

    fn find_grouping_start(&self, select: &Select) -> Option<usize> {
        let grouped: Vec<Span> = match &select.group_by {
            GroupByExpr::Expressions(exprs, _) => {
                exprs.iter().map(Spanned::span).collect()
            }
            GroupByExpr::All(_) => Vec::new(),
        };
        grouped
            .into_iter()
            .chain(select.having.iter().map(Spanned::span))
            .filter_map(|span| self.locate(span))
            .map(|at| at.start)
            .min()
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
        if let SetExpr::Select(select) = query.body.as_ref()
            && let Some(ordering) = self.locate_ordering(query)
        {
            self.orderings.insert(address(select.as_ref()), ordering);
        }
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
