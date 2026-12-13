//! The SQL read with every relation written in full, so that two texts are compared as
//! trees: a name without a database has the default one, and quotes do not matter.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{Ident, ObjectName, ObjectNamePart, VisitMut, VisitorMut};
use s2_sql::{Statement, parse_statements};

use crate::style::Likeness;

/// Whether the SQL before and after is one tree once every name of a relation is
/// written in full, without quotes: a name without a database has the default one.
pub(super) fn compare_in_relation_form(
    default_database: &str,
    before: &str,
    after: &str,
) -> Likeness {
    let (Some(before), Some(after)) = (
        read_in_relation_form(default_database, before),
        read_in_relation_form(default_database, after),
    ) else {
        return Likeness::Unreadable;
    };
    match before == after {
        true => Likeness::Same,
        false => Likeness::Differs,
    }
}

pub(super) fn read_in_relation_form(
    default_database: &str,
    sql: &str,
) -> Option<Vec<Statement>> {
    let parsed = parse_statements(sql);
    if !parsed.problems.is_empty() {
        return None;
    }
    let mut trees: Vec<Statement> = parsed
        .statements
        .into_iter()
        .map(|parsed| parsed.statement)
        .collect();
    for tree in &mut trees {
        let _ = tree.visit(&mut RelationForm { default_database });
    }
    Some(trees)
}

/// The name of a relation in full: its parts with no quotes, the database first. The
/// case of a name stays: SingleStore compares table names exactly.
struct RelationForm<'d> {
    default_database: &'d str,
}

impl VisitorMut for RelationForm<'_> {
    type Break = ();

    fn pre_visit_relation(&mut self, relation: &mut ObjectName) -> ControlFlow<()> {
        let mut parts: Vec<Ident> = relation
            .0
            .iter()
            .filter_map(|part| match part {
                ObjectNamePart::Identifier(ident) => Some(Ident::new(&ident.value)),
                _ => None,
            })
            .collect();
        if parts.len() != relation.0.len() {
            return ControlFlow::Continue(());
        }
        if parts.len() == 1 {
            parts.insert(0, Ident::new(self.default_database));
        }
        relation.0 = parts.into_iter().map(ObjectNamePart::Identifier).collect();
        ControlFlow::Continue(())
    }
}
