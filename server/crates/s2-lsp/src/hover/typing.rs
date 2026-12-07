//! The type of a select item or a call inside the file, from the columns the analysis
//! resolved: what `s2_types` proves, and nothing it does not.

use std::cell::RefCell;
use std::collections::HashMap;

use s2_graph::ColumnId;
use s2_lineage::SymbolKind;
use s2_sourcemap::TextSpan;
use s2_sql::sqlparser::ast::{Expr, Ident};
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::parser::Parser;
use s2_types::{
    ColumnTypes, SqlType, TypeAnswer, infer_expression_type, read_column_type,
};

use crate::analysis::{Analysis, LocatedTarget, RenderIndex};
use crate::navigate::{gather_item_sources, name_of_item, split_alias};

/// A chain of copies this long is a loop.
const MAX_DEPTH: usize = 32;

/// One render of a model, with the project around it.
pub struct ItemTypes<'a> {
    analysis: &'a Analysis,
    render: &'a RenderIndex,
    node: &'a s2_project::NodeId,
    /// A column read several times by each step of a chain of CTEs costs one answer
    /// per step, not one per path. An item still being read answers none.
    answers: RefCell<HashMap<TextSpan, Option<SqlType>>>,
}

impl<'a> ItemTypes<'a> {
    pub fn new(
        analysis: &'a Analysis,
        render: &'a RenderIndex,
        node: &'a s2_project::NodeId,
    ) -> Self {
        ItemTypes {
            analysis,
            render,
            node,
            answers: RefCell::new(HashMap::new()),
        }
    }
}

impl ItemTypes<'_> {
    /// An output has the type of its column; any other item is inferred.
    pub fn find_item_type(&self, item: TextSpan) -> Option<SqlType> {
        self.find_item_type_at(item, 0)
    }

    /// The type of the expression written at `at`, such as a call.
    pub fn find_expression_type(&self, at: TextSpan) -> Option<SqlType> {
        let text = self.render.compiled.slice(at);
        self.infer_text(text, at, 0)
    }

    fn find_item_type_at(&self, item: TextSpan, depth: usize) -> Option<SqlType> {
        if depth > MAX_DEPTH {
            return None;
        }
        let known = self.answers.borrow().get(&item).cloned();
        if let Some(answer) = known {
            return answer;
        }
        self.answers.borrow_mut().insert(item, None);
        let answer = self.read_item_type(item, depth);
        self.answers.borrow_mut().insert(item, answer.clone());
        answer
    }

    fn read_item_type(&self, item: TextSpan, depth: usize) -> Option<SqlType> {
        if let Some(output) = self.render.find_output(item) {
            let column = ColumnId::new(self.node, &output.name);
            return self.find_column_type(&column);
        }
        let text = self.render.compiled.slice(item).trim();
        let (expression, _) = split_alias(text);
        if expression.ends_with('*') {
            let name = name_of_item(self.render, item);
            return self.find_type_through_star(item, &name);
        }
        self.infer_text(expression, item, depth)
    }

    fn infer_text(
        &self,
        text: &str,
        within: TextSpan,
        depth: usize,
    ) -> Option<SqlType> {
        let expression = parse_expression(text)?;
        let columns = SymbolTypes {
            types: self,
            within,
            depth,
        };
        match infer_expression_type(&expression, &columns) {
            TypeAnswer::Known(sql_type) => Some(sql_type),
            TypeAnswer::NotKnown(_) => None,
        }
    }

    fn find_column_type(&self, column: &ColumnId) -> Option<SqlType> {
        let found = self.analysis.find_lineage(&column.node)?;
        let data_type = found.find_column(&column.column)?.data_type.as_deref()?;
        Some(read_column_type(data_type))
    }

    /// The column a star passes on, when exactly one model column is behind it.
    fn find_type_through_star(&self, at: TextSpan, name: &str) -> Option<SqlType> {
        let sources = gather_item_sources(self.analysis, self.render, at);
        match sources.as_slice() {
            [only] if only.column.eq_ignore_ascii_case(name) => {
                self.find_column_type(only)
            }
            [only] => self.find_column_type(only),
            _ => None,
        }
    }
}

pub fn parse_expression(text: &str) -> Option<Expr> {
    let dialect = SingleStoreDialect {};
    let mut parser = Parser::new(&dialect).try_with_sql(text).ok()?;
    let expression = parser.parse_expr().ok()?;
    let rest = parser.peek_token();
    (rest.token == s2_sql::sqlparser::tokenizer::Token::EOF).then_some(expression)
}

/// Names resolve to the symbols the analysis found inside `within`.
struct SymbolTypes<'a, 'b> {
    types: &'a ItemTypes<'b>,
    within: TextSpan,
    depth: usize,
}

impl ColumnTypes for SymbolTypes<'_, '_> {
    fn find_column_type(&self, name: &[Ident]) -> Option<SqlType> {
        let column = &name.last()?.value;
        let render = self.types.render;
        let symbol = render.symbols_within(self.within).find(|symbol| {
            matches!(symbol.kind, SymbolKind::Column | SymbolKind::ColumnAlias)
                && symbol.name.eq_ignore_ascii_case(column)
        })?;
        match symbol.targets.as_slice() {
            [LocatedTarget::Column(found)] => self.types.find_column_type(found),
            [LocatedTarget::Definition(definition)] if render.is_star(*definition) => {
                self.types.find_type_through_star(symbol.at, column)
            }
            [LocatedTarget::Definition(definition)] => {
                self.types.find_item_type_at(*definition, self.depth + 1)
            }
            _ => None,
        }
    }
}
