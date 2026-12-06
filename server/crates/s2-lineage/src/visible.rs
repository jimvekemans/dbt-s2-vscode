//! What can be written at the cursor: the tracer watches for the marker name and keeps
//! what is visible where it is read.

use s2_catalog::{Completeness, RelationKey, SchemaLookup};
use s2_sql::{
    CURSOR_MARKER, Clause, MarkedParse, ScannedStatement, Slot, find_model_query,
};

use crate::expr::ExprScope;
use crate::query::Tracer;
use crate::scope::{Frame, Relation, ScopeColumn, Sight};
use crate::shape::InputSource;
use crate::{BaseColumn, InputRole, LineageContext, Transform};

/// What a name at the cursor can refer to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleNames {
    pub clause: Clause,
    pub slot: Slot,
    /// `a` of `a.▮`, without quotes; empty when nothing is written before a dot.
    pub qualifier: Vec<String>,
    /// The input, CTE or relation the qualifier names.
    pub qualified: Option<VisibleInput>,
    /// The inputs of the select around the cursor, in the order of its FROM; in a
    /// join condition, only those joined so far.
    pub inputs: Vec<VisibleInput>,
    /// Inputs of the selects a subquery is in, nearest first.
    pub outer_inputs: Vec<VisibleInput>,
    /// CTEs that can be read here, the nearest definition first.
    pub ctes: Vec<VisibleCte>,
    /// Select aliases this clause may use.
    pub aliases: Vec<SelectAlias>,
    /// Named windows of the select.
    pub windows: Vec<String>,
    /// In a join condition: which input is joined to which.
    pub join: Option<JoinUnderCursor>,
    pub reading: Reading,
}

/// How much of the statement was understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// Traced with the marker in place.
    Traced,
    /// The statement does not parse: only the names its words give.
    Scanned,
    /// The marker is in no place the tracer reads.
    NotFound,
    /// Inside a string, a comment or a number.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputOrigin {
    Relation(RelationKey),
    Cte(String),
    /// A subquery in FROM.
    Derived,
    Opaque,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleInput {
    /// The alias, else the name as written.
    pub name: String,
    pub origin: InputOrigin,
    pub columns: Vec<VisibleColumn>,
    /// `Open` when it may have columns beyond `columns`.
    pub completeness: Completeness,
    /// The relations whose columns nobody declared it carries.
    pub unknown_from: Vec<RelationKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleColumn {
    pub name: String,
    pub data_type: Option<String>,
    pub transform: Transform,
    /// The base columns its value comes from.
    pub from: Vec<BaseColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleCte {
    pub name: String,
    pub columns: Vec<VisibleColumn>,
    pub completeness: Completeness,
    /// The relations whose columns nobody declared it carries.
    pub unknown_from: Vec<RelationKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectAlias {
    pub name: String,
    pub transform: Transform,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinUnderCursor {
    /// Index in `inputs` of the input being joined.
    pub joined: usize,
    /// The inputs before it.
    pub earlier: Vec<usize>,
}

/// What the tracer keeps where it reads the marker.
#[derive(Debug, Clone)]
pub(crate) struct MarkerScope {
    inputs: Vec<VisibleInput>,
    outer_inputs: Vec<VisibleInput>,
    ctes: Vec<VisibleCte>,
    aliases: Vec<SelectAlias>,
    windows: Vec<String>,
}

pub(crate) fn capture_marker_scope(scope: &ExprScope) -> MarkerScope {
    let ctes = gather_cte_relations(scope.frame);
    let describe = |relation: &Relation| describe_relation(relation, &ctes);
    let mut outer_inputs = Vec::new();
    let mut sight = scope.frame.sight;
    let mut current = scope.frame.parent;
    while let Some(frame) = current {
        if sight == Sight::Own {
            break;
        }
        outer_inputs.extend(frame.relations.iter().map(describe));
        sight = frame.sight;
        current = frame.parent;
    }
    let aliases = scope
        .aliases
        .iter()
        .chain(scope.earlier_aliases)
        .map(|column| SelectAlias {
            name: column.name.clone(),
            transform: column.lineage.transform,
        })
        .collect();
    MarkerScope {
        inputs: scope.frame.relations.iter().map(describe).collect(),
        outer_inputs,
        ctes: ctes
            .iter()
            .map(|cte| VisibleCte {
                name: cte.name.clone(),
                columns: cte.columns.iter().map(describe_column).collect(),
                completeness: completeness_of(cte),
                unknown_from: unknown_keys(cte),
            })
            .collect(),
        aliases,
        windows: scope
            .windows
            .iter()
            .map(|definition| definition.0.value.clone())
            .collect(),
    }
}

/// Nearest definition first; a later CTE of the same name hides an earlier one.
fn gather_cte_relations<'f>(frame: &'f Frame<'f>) -> Vec<&'f Relation> {
    let mut found: Vec<&Relation> = Vec::new();
    let mut current = Some(frame);
    while let Some(frame) = current {
        for cte in frame.ctes.iter().rev() {
            if !found
                .iter()
                .any(|known| known.name.eq_ignore_ascii_case(&cte.name))
            {
                found.push(cte);
            }
        }
        current = frame.parent;
    }
    found
}

fn unknown_keys(relation: &Relation) -> Vec<RelationKey> {
    let mut keys: Vec<RelationKey> = Vec::new();
    for key in relation.unknown.iter().flat_map(|unknown| unknown.keys()) {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    keys
}

fn completeness_of(relation: &Relation) -> Completeness {
    match relation.unknown {
        Some(_) => Completeness::Open,
        None => Completeness::Closed,
    }
}

fn describe_column(column: &ScopeColumn) -> VisibleColumn {
    VisibleColumn {
        name: column.name.clone(),
        data_type: column.lineage.data_type.clone().ok(),
        transform: column.lineage.transform,
        from: column
            .lineage
            .inputs
            .iter()
            .filter(|input| input.role == InputRole::Value)
            .map(|input| input.column.clone())
            .collect(),
    }
}

fn describe_relation(relation: &Relation, ctes: &[&Relation]) -> VisibleInput {
    let origin = match &relation.source {
        InputSource::Relation(key) => InputOrigin::Relation(key.clone()),
        InputSource::Block(block) => ctes
            .iter()
            .find(|cte| cte.source == InputSource::Block(*block))
            .map_or(InputOrigin::Derived, |cte| {
                InputOrigin::Cte(cte.name.clone())
            }),
        InputSource::Opaque => InputOrigin::Opaque,
    };
    VisibleInput {
        name: relation.name.clone(),
        origin,
        columns: relation.columns.iter().map(describe_column).collect(),
        completeness: completeness_of(relation),
        unknown_from: unknown_keys(relation),
    }
}

/// What can be written at the marker of `parse`.
pub fn gather_visible_names(
    parse: &MarkedParse,
    context: &LineageContext,
) -> VisibleNames {
    let Some(place) = parse.place() else {
        return VisibleNames {
            clause: Clause::QueryStart,
            slot: Slot::Continuation,
            qualifier: Vec::new(),
            qualified: None,
            inputs: Vec::new(),
            outer_inputs: Vec::new(),
            ctes: Vec::new(),
            aliases: Vec::new(),
            windows: Vec::new(),
            join: None,
            reading: Reading::Nothing,
        };
    };
    let empty = VisibleNames {
        clause: place.clause,
        slot: place.slot,
        qualifier: place.qualifier.clone(),
        qualified: None,
        inputs: Vec::new(),
        outer_inputs: Vec::new(),
        ctes: Vec::new(),
        aliases: Vec::new(),
        windows: Vec::new(),
        join: None,
        reading: Reading::NotFound,
    };
    let mut visible = match parse {
        MarkedParse::Parsed(statement) | MarkedParse::ParsedAfterCut(statement) => {
            let captured = find_model_query(&statement.parsed).and_then(|query| {
                let mut tracer = Tracer::new(context, &statement.parsed.text)
                    .watch_for(CURSOR_MARKER);
                let _ = tracer.trace_query(query, None);
                tracer.captured
            });
            match captured {
                Some(scope) => VisibleNames {
                    inputs: scope.inputs,
                    outer_inputs: scope.outer_inputs,
                    ctes: scope.ctes,
                    aliases: scope.aliases,
                    windows: scope.windows,
                    reading: Reading::Traced,
                    ..empty
                },
                None => empty,
            }
        }
        MarkedParse::Unreadable(scanned) => VisibleNames {
            reading: Reading::Scanned,
            ..prepare_scanned_names(scanned, context, empty)
        },
        MarkedParse::NothingHere(_) => empty,
    };
    visible.join = match visible.clause {
        Clause::JoinCondition if !visible.inputs.is_empty() => {
            let joined = visible.inputs.len() - 1;
            Some(JoinUnderCursor {
                joined,
                earlier: (0..joined).collect(),
            })
        }
        _ => None,
    };
    visible.qualified = find_qualified(&visible, context.schemas, context);
    visible
}

fn prepare_scanned_names(
    scanned: &ScannedStatement,
    context: &LineageContext,
    empty: VisibleNames,
) -> VisibleNames {
    let ctes: Vec<VisibleCte> = scanned
        .ctes
        .iter()
        .rev()
        .map(|name| VisibleCte {
            name: name.clone(),
            columns: Vec::new(),
            completeness: Completeness::Open,
            unknown_from: Vec::new(),
        })
        .collect();
    let inputs = scanned
        .tables
        .iter()
        .map(|table| {
            let cte = match table.name.as_slice() {
                [single] => ctes
                    .iter()
                    .find(|cte| cte.name.eq_ignore_ascii_case(single)),
                _ => None,
            };
            let key = match table.name.as_slice() {
                _ if cte.is_some() => None,
                [single] => Some(RelationKey::new(&context.default_database.0, single)),
                [database, single] => Some(RelationKey::new(database, single)),
                _ => None,
            };
            let name = table
                .alias
                .clone()
                .or_else(|| table.name.last().cloned())
                .unwrap_or_default();
            match (cte, key) {
                (Some(cte), _) => VisibleInput {
                    name,
                    origin: InputOrigin::Cte(cte.name.clone()),
                    columns: Vec::new(),
                    completeness: Completeness::Open,
                    unknown_from: Vec::new(),
                },
                (None, Some(key)) => describe_base(name, &key, context.schemas),
                (None, None) => VisibleInput {
                    name,
                    origin: InputOrigin::Derived,
                    columns: Vec::new(),
                    completeness: Completeness::Open,
                    unknown_from: Vec::new(),
                },
            }
        })
        .collect();
    VisibleNames {
        inputs,
        ctes,
        ..empty
    }
}

fn describe_base(
    name: String,
    key: &RelationKey,
    schemas: &dyn SchemaLookup,
) -> VisibleInput {
    match schemas.find_relation(key) {
        Some((stored, schema)) => VisibleInput {
            name,
            origin: InputOrigin::Relation(stored.clone()),
            columns: schema
                .columns
                .iter()
                .map(|column| VisibleColumn {
                    name: column.name.clone(),
                    data_type: column.data_type.clone(),
                    transform: Transform::Copied,
                    from: vec![BaseColumn {
                        relation: stored.clone(),
                        column: column.name.clone(),
                    }],
                })
                .collect(),
            completeness: schema.completeness,
            unknown_from: match schema.completeness {
                Completeness::Open => vec![stored.clone()],
                Completeness::Closed => Vec::new(),
            },
        },
        None => VisibleInput {
            name,
            origin: InputOrigin::Relation(key.clone()),
            columns: Vec::new(),
            completeness: Completeness::Open,
            unknown_from: vec![key.clone()],
        },
    }
}

/// An input by its name, else a CTE in sight, else a relation of the catalog: so a
/// qualifier typed before its FROM still has columns.
fn find_qualified(
    visible: &VisibleNames,
    schemas: &dyn SchemaLookup,
    context: &LineageContext,
) -> Option<VisibleInput> {
    let names = &visible.qualifier;
    let matches_input = |input: &&VisibleInput| match names.as_slice() {
        [alias] => input.name.eq_ignore_ascii_case(alias),
        [database, table] => matches!(&input.origin, InputOrigin::Relation(key)
            if key.database.eq_ignore_ascii_case(database)
                && key.table.eq_ignore_ascii_case(table)),
        _ => false,
    };
    if let Some(input) = visible
        .inputs
        .iter()
        .chain(&visible.outer_inputs)
        .find(matches_input)
    {
        return Some(input.clone());
    }
    match names.as_slice() {
        [single] => {
            let cte = visible
                .ctes
                .iter()
                .find(|cte| cte.name.eq_ignore_ascii_case(single));
            match cte {
                Some(cte) => Some(VisibleInput {
                    name: cte.name.clone(),
                    origin: InputOrigin::Cte(cte.name.clone()),
                    columns: cte.columns.clone(),
                    completeness: cte.completeness,
                    unknown_from: cte.unknown_from.clone(),
                }),
                None => {
                    let key = RelationKey::new(&context.default_database.0, single);
                    schemas
                        .find_relation(&key)
                        .map(|_| describe_base(single.clone(), &key, schemas))
                }
            }
        }
        [database, table] => {
            let key = RelationKey::new(database, table);
            schemas
                .find_relation(&key)
                .map(|_| describe_base(table.clone(), &key, schemas))
        }
        _ => None,
    }
}
