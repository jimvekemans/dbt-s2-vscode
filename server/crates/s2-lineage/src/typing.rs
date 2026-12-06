//! The type of a select item, as `s2-types` proves it from the columns in scope.

use s2_sql::sqlparser::ast::{Expr, Ident};
use s2_types::{
    ColumnTypes, SqlType, TypeAnswer, WhyNot, infer_expression_type, read_column_type,
};

use crate::expr::{ExprScope, find_alias};
use crate::scope::ColumnMatch;

/// In SingleStore's spelling, or as declared for a copy; else why it is not known.
pub(crate) type ColumnType = Result<String, WhyNot>;

pub(crate) fn infer_item_type(expr: &Expr, scope: &ExprScope) -> ColumnType {
    match infer_expression_type(expr, &ScopeTypes { scope }) {
        TypeAnswer::Known(sql_type) => Ok(sql_type.to_string()),
        TypeAnswer::NotKnown(why) => Err(why),
    }
}

/// The type of a union's column: what every branch has. What the engine makes of two
/// different types is not measured.
pub(crate) fn agree_on_type(left: &ColumnType, right: &ColumnType) -> ColumnType {
    match (left, right) {
        (Ok(left_type), Ok(right_type))
            if read_column_type(left_type) == read_column_type(right_type) =>
        {
            Ok(left_type.clone())
        }
        (Ok(_), Ok(_)) => Err(WhyNot::BranchesDiffer),
        (Err(why), _) | (_, Err(why)) => Err(*why),
    }
}

/// Names resolve as the tracer resolves them; an ambiguous or unknown one has no type.
struct ScopeTypes<'a, 's> {
    scope: &'a ExprScope<'s>,
}

impl ColumnTypes for ScopeTypes<'_, '_> {
    fn find_column_type(&self, name: &[Ident]) -> Option<SqlType> {
        let data_type = match name {
            [column] => self.find_unqualified(&column.value)?,
            [qualifier @ .., column] if (1..=2).contains(&qualifier.len()) => {
                let names: Vec<&str> =
                    qualifier.iter().map(|part| part.value.as_str()).collect();
                let relation = self.scope.frame.find_relation(&names)?;
                read_match(relation.column_match(&column.value)?)?
            }
            _ => return None,
        };
        Some(read_column_type(&data_type))
    }
}

impl ScopeTypes<'_, '_> {
    /// In the order `Tracer::reference_unqualified` looks.
    fn find_unqualified(&self, name: &str) -> Option<String> {
        if let Some(alias) = find_alias(self.scope.aliases, name) {
            return alias.lineage.data_type.clone().ok();
        }
        let frame = self.scope.frame;
        let known = frame.resolve_known_here(name);
        if known.is_none()
            && let Some(alias) = find_alias(self.scope.earlier_aliases, name)
        {
            return alias.lineage.data_type.clone().ok();
        }
        read_match(known.or_else(|| frame.resolve_unqualified(name))?)
    }
}

fn read_match(found: ColumnMatch) -> Option<String> {
    match found.issue {
        Some(_) => None,
        None => found.lineage.data_type.ok(),
    }
}
