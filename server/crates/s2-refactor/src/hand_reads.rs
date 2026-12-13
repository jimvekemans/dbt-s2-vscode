//! The relations a model names by hand: written in its template, not by Jinja.

use s2_catalog::RelationKey;
use s2_lineage::SymbolKind;
use s2_sql::TextSpan;

use crate::view::{ModelView, Place, Target};

/// A relation named in the model's own text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HandRead {
    /// As the catalog names it, or as the resolver completed it with the default
    /// database.
    pub relation: RelationKey,
    /// In the template.
    pub span: TextSpan,
    pub written: String,
}

/// Every place a render reads a relation by a name that stands in the template as it
/// is, once per place however many renders have it. The model's own relation is not
/// one: it is read by an incremental model.
pub(crate) fn gather_hand_reads(view: &ModelView) -> Vec<HandRead> {
    let mut found: Vec<HandRead> = Vec::new();
    for render in &view.renders {
        let relations = render
            .symbols
            .iter()
            .filter(|symbol| symbol.kind == SymbolKind::Relation);
        for symbol in relations {
            let Some(Target::Relation(relation)) = symbol.targets.first() else {
                continue;
            };
            if is_same_relation(relation, &view.node.relation) {
                continue;
            }
            let Place::Written(span) = view.find_place(render, symbol.at) else {
                continue;
            };
            if found.iter().any(|read| read.span == span) {
                continue;
            }
            found.push(HandRead {
                relation: relation.clone(),
                span,
                written: view.template.slice(span).to_string(),
            });
        }
    }
    found.sort_by_key(|read| read.span.start);
    found
}

/// Names of relations are compared without regard to case where the project finds
/// them; whether a rewrite keeps the name as it is, is for the proof.
pub(crate) fn is_same_relation(left: &RelationKey, right: &RelationKey) -> bool {
    left.database.eq_ignore_ascii_case(&right.database)
        && left.table.eq_ignore_ascii_case(&right.table)
}
