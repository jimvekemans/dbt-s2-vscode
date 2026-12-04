//! Relations visible to a select, and how a column name resolves among them.

use s2_catalog::{ColumnOrder, Completeness, RelationKey, RelationSchema};
use s2_sql::sqlparser::tokenizer::Span;

use crate::{
    BaseColumn, ColumnInput, ColumnUsage, Confidence, InputRole, IssueKind,
    SymbolTarget, Transform,
};

/// A column's lineage inside the query, already expressed in base columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lineage {
    pub inputs: Vec<ColumnInput>,
    pub transform: Transform,
    pub data_type: Option<String>,
}

impl Lineage {
    pub fn base(column: BaseColumn, data_type: Option<String>) -> Lineage {
        let input = ColumnInput {
            column,
            role: InputRole::Value,
            confidence: Confidence::Certain,
        };
        Lineage {
            inputs: vec![input],
            transform: Transform::Copied,
            data_type,
        }
    }

    pub fn unknown() -> Lineage {
        Lineage {
            inputs: Vec::new(),
            transform: Transform::Computed,
            data_type: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ScopeColumn {
    pub name: String,
    pub lineage: Lineage,
    /// Where go-to-definition on a reference to this column jumps.
    pub target: SymbolTarget,
    pub expression: String,
}

/// Columns a relation may have beyond the known ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnknownColumns {
    /// Each alternative supplies an unknown column jointly (a union); several
    /// alternatives make it ambiguous (a join). An empty alternative is opaque.
    pub alternatives: Vec<Vec<RelationKey>>,
    /// The star that carried them; `None` for a base relation itself.
    pub star_at: Option<Span>,
}

impl UnknownColumns {
    pub fn of_base(key: RelationKey) -> UnknownColumns {
        UnknownColumns {
            alternatives: vec![vec![key]],
            star_at: None,
        }
    }

    pub fn opaque() -> UnknownColumns {
        UnknownColumns {
            alternatives: vec![Vec::new()],
            star_at: None,
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &RelationKey> {
        self.alternatives.iter().flatten()
    }

    fn inputs_for(&self, name: &str, confidence: Confidence) -> Vec<ColumnInput> {
        self.keys()
            .map(|key| ColumnInput {
                column: BaseColumn {
                    relation: key.clone(),
                    column: name.to_string(),
                },
                role: InputRole::Value,
                confidence,
            })
            .collect()
    }

    fn targets_for(&self, name: &str) -> Vec<SymbolTarget> {
        match self.star_at {
            Some(star_at) => vec![SymbolTarget::Definition(star_at)],
            None => self
                .keys()
                .map(|key| {
                    SymbolTarget::Column(BaseColumn {
                        relation: key.clone(),
                        column: name.to_string(),
                    })
                })
                .collect(),
        }
    }
}

/// A relation in a `from` clause or a `with` list.
#[derive(Debug, Clone)]
pub(crate) struct Relation {
    /// What qualifies its columns: the alias, else the table or CTE name.
    pub name: String,
    /// Set for base relations only.
    pub key: Option<RelationKey>,
    pub columns: Vec<ScopeColumn>,
    pub unknown: Option<UnknownColumns>,
    pub order: ColumnOrder,
    pub defined_at: Span,
    /// Of the scopes inside it (a CTE or derived table); added wherever it is read.
    pub row_dependencies: Vec<ColumnUsage>,
}

impl Relation {
    pub fn from_schema(
        key: RelationKey,
        schema: &RelationSchema,
        defined_at: Span,
    ) -> Self {
        let columns = schema
            .columns
            .iter()
            .map(|column| {
                let base = BaseColumn {
                    relation: key.clone(),
                    column: column.name.clone(),
                };
                ScopeColumn {
                    name: column.name.clone(),
                    lineage: Lineage::base(base.clone(), column.data_type.clone()),
                    target: SymbolTarget::Column(base),
                    expression: column.name.clone(),
                }
            })
            .collect();
        let unknown = match schema.completeness {
            Completeness::Open => Some(UnknownColumns::of_base(key.clone())),
            Completeness::Closed => None,
        };
        Relation {
            name: key.table.clone(),
            key: Some(key),
            columns,
            unknown,
            order: schema.order,
            defined_at,
            row_dependencies: Vec::new(),
        }
    }

    pub fn opaque(name: &str, defined_at: Span) -> Relation {
        Relation {
            name: name.to_string(),
            key: None,
            columns: Vec::new(),
            unknown: Some(UnknownColumns::opaque()),
            order: ColumnOrder::Untrusted,
            defined_at,
            row_dependencies: Vec::new(),
        }
    }

    pub fn find_column(&self, name: &str) -> Option<&ScopeColumn> {
        self.columns
            .iter()
            .find(|column| column.name.eq_ignore_ascii_case(name))
    }

    /// A known column, else an unknown one when the relation is open.
    pub fn column_match(&self, name: &str) -> Option<ColumnMatch> {
        if let Some(column) = self.find_column(name) {
            return Some(ColumnMatch::of(column));
        }
        let unknown = self.unknown.as_ref()?;
        let confidence = match unknown.alternatives.len() {
            1 => Confidence::ThroughUnknownColumns,
            _ => Confidence::Ambiguous,
        };
        let issue = match confidence {
            Confidence::Ambiguous => Some((
                IssueKind::AmbiguousColumn,
                format!(
                    "`{name}` may come from several relations behind {}",
                    self.name
                ),
            )),
            _ => None,
        };
        Some(ColumnMatch {
            lineage: Lineage {
                inputs: unknown.inputs_for(name, confidence),
                transform: Transform::Copied,
                data_type: None,
            },
            targets: unknown.targets_for(name),
            issue,
        })
    }
}

/// What a column reference resolved to.
#[derive(Debug, Clone)]
pub(crate) struct ColumnMatch {
    pub lineage: Lineage,
    pub targets: Vec<SymbolTarget>,
    pub issue: Option<(IssueKind, String)>,
}

impl ColumnMatch {
    fn of(column: &ScopeColumn) -> ColumnMatch {
        ColumnMatch {
            lineage: column.lineage.clone(),
            targets: vec![column.target.clone()],
            issue: None,
        }
    }

    pub fn unresolved(message: String) -> ColumnMatch {
        ColumnMatch {
            lineage: Lineage::unknown(),
            targets: Vec::new(),
            issue: Some((IssueKind::UnknownColumn, message)),
        }
    }

    /// Several matches feeding one name: all inputs, with the given confidence.
    fn combined(matches: Vec<ColumnMatch>, confidence: Confidence) -> ColumnMatch {
        let mut inputs = Vec::new();
        let mut targets = Vec::new();
        for found in matches {
            for mut input in found.lineage.inputs {
                input.confidence = input.confidence.max(confidence);
                inputs.push(input);
            }
            targets.extend(found.targets);
        }
        ColumnMatch {
            lineage: Lineage {
                inputs,
                transform: Transform::Copied,
                data_type: None,
            },
            targets,
            issue: None,
        }
    }
}

/// Columns merged by `using (...)` or `natural join`.
#[derive(Debug, Clone)]
pub(crate) struct MergedColumn {
    pub name: String,
    pub relations: Vec<usize>,
}

/// One level of name visibility: a query's CTEs, or a select's `from` relations.
pub(crate) struct Frame<'p> {
    pub ctes: Vec<Relation>,
    pub relations: Vec<Relation>,
    pub merged: Vec<MergedColumn>,
    pub parent: Option<&'p Frame<'p>>,
}

impl<'p> Frame<'p> {
    pub fn child_of(parent: Option<&'p Frame<'p>>) -> Frame<'p> {
        Frame {
            ctes: Vec::new(),
            relations: Vec::new(),
            merged: Vec::new(),
            parent,
        }
    }

    /// Exact name first, then case-insensitive, nearest query first.
    pub fn find_cte(&self, name: &str) -> Option<&Relation> {
        let exact = self.ctes.iter().rev().find(|cte| cte.name == name);
        let folded = || {
            self.ctes
                .iter()
                .rev()
                .find(|cte| cte.name.eq_ignore_ascii_case(name))
        };
        exact
            .or_else(folded)
            .or_else(|| self.parent?.find_cte(name))
    }

    /// `alias` or `database.table`, nearest select first.
    pub fn find_relation(&self, qualifier: &[&str]) -> Option<&Relation> {
        let found = self.relations.iter().find(|relation| match qualifier {
            [name] => relation.name.eq_ignore_ascii_case(name),
            [database, table] => relation.key.as_ref().is_some_and(|key| {
                key.database.eq_ignore_ascii_case(database)
                    && key.table.eq_ignore_ascii_case(table)
            }),
            _ => false,
        });
        found.or_else(|| self.parent?.find_relation(qualifier))
    }

    /// Known columns first, then open relations, then the enclosing scope.
    pub fn resolve_unqualified(&self, name: &str) -> Option<ColumnMatch> {
        self.resolve_known_here(name)
            .or_else(|| self.resolve_open_here(name))
            .or_else(|| self.parent?.resolve_unqualified(name))
    }

    /// A `using` column or a known column of this select's relations.
    pub fn resolve_known_here(&self, name: &str) -> Option<ColumnMatch> {
        if let Some(merged) = self.resolve_merged(name) {
            return Some(merged);
        }
        let known: Vec<(&Relation, ColumnMatch)> = self
            .relations
            .iter()
            .filter_map(|relation| {
                let column = relation.find_column(name)?;
                Some((relation, ColumnMatch::of(column)))
            })
            .collect();
        match known.is_empty() {
            true => None,
            false => Some(Self::pick(name, known, "matches")),
        }
    }

    fn resolve_open_here(&self, name: &str) -> Option<ColumnMatch> {
        let open: Vec<(&Relation, ColumnMatch)> = self
            .relations
            .iter()
            .filter(|relation| relation.unknown.is_some())
            .filter_map(|relation| Some((relation, relation.column_match(name)?)))
            .collect();
        match open.is_empty() {
            true => None,
            false => Some(Self::pick(name, open, "may come from")),
        }
    }

    fn pick(
        name: &str,
        mut candidates: Vec<(&Relation, ColumnMatch)>,
        verb: &str,
    ) -> ColumnMatch {
        if candidates.len() == 1
            && let Some((_, found)) = candidates.pop()
        {
            return found;
        }
        let relation_names: Vec<&str> = candidates
            .iter()
            .map(|(relation, _)| relation.name.as_str())
            .collect();
        let message = format!("`{name}` {verb} {}", relation_names.join(", "));
        let matches = candidates.into_iter().map(|(_, found)| found).collect();
        let mut combined = ColumnMatch::combined(matches, Confidence::Ambiguous);
        combined.issue = Some((IssueKind::AmbiguousColumn, message));
        combined
    }

    fn resolve_merged(&self, name: &str) -> Option<ColumnMatch> {
        let merged = self
            .merged
            .iter()
            .find(|merged| merged.name.eq_ignore_ascii_case(name))?;
        let matches = merged
            .relations
            .iter()
            .filter_map(|index| self.relations.get(*index)?.column_match(name))
            .collect();
        Some(ColumnMatch::combined(matches, Confidence::Certain))
    }
}
