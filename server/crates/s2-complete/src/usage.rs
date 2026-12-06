//! How often the project reads, calls and joins what: the "most used" of every list.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use s2_catalog::RelationKey;
use s2_lineage::{BaseColumn, QueryLineage, ReadKind};
use s2_sql::Query;
use s2_sql::sqlparser::ast::{Expr, Visit, Visitor};

/// What one model of the project reads, calls and joins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelUse {
    pub model: String,
    /// Relations it reads, each once.
    pub reads: Vec<RelationKey>,
    /// Every function call, lowercased.
    pub functions: Vec<String>,
    /// Every macro call in its template.
    pub macros: Vec<String>,
    /// Columns compared with `=` in its join conditions.
    pub join_pairs: Vec<(BaseColumn, BaseColumn)>,
    /// Columns it reads that no one declared on their relation.
    pub columns_read: Vec<BaseColumn>,
}

/// Counted over the models of the project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageCounts {
    readers: BTreeMap<RelationKey, BTreeSet<String>>,
    function_calls: BTreeMap<String, usize>,
    macro_calls: BTreeMap<String, usize>,
    joins: BTreeMap<(BaseColumn, BaseColumn), BTreeSet<String>>,
    /// Relation, then column, then the models that read it.
    columns_read: BTreeMap<RelationKey, BTreeMap<String, BTreeSet<String>>>,
}

pub fn gather_usage_counts(models: &[ModelUse]) -> UsageCounts {
    let mut counts = UsageCounts::default();
    for model in models {
        counts.add_model(model);
    }
    counts
}

/// One more, or one less, of a counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Add,
    Remove,
}

impl UsageCounts {
    pub fn add_model(&mut self, model: &ModelUse) {
        self.count_model(model, Step::Add);
    }

    /// Leaves one model's uses out, e.g. the one being edited.
    pub fn remove_model(&mut self, model: &ModelUse) {
        self.count_model(model, Step::Remove);
    }

    fn count_model(&mut self, model: &ModelUse, step: Step) {
        let name = &model.model;
        let mark = |models: &mut BTreeSet<String>| match step {
            Step::Add => {
                models.insert(name.clone());
            }
            Step::Remove => {
                models.remove(name);
            }
        };
        let tally = |count: &mut usize| match step {
            Step::Add => *count += 1,
            Step::Remove => *count = count.saturating_sub(1),
        };
        for relation in &model.reads {
            mark(self.readers.entry(fold_key(relation)).or_default());
        }
        for function in &model.functions {
            tally(
                self.function_calls
                    .entry(function.to_lowercase())
                    .or_default(),
            );
        }
        for macro_name in &model.macros {
            tally(self.macro_calls.entry(macro_name.clone()).or_default());
        }
        for (left, right) in &model.join_pairs {
            mark(self.joins.entry(order_pair(left, right)).or_default());
        }
        for column in &model.columns_read {
            let column = fold_column(column);
            mark(
                self.columns_read
                    .entry(column.relation)
                    .or_default()
                    .entry(column.column)
                    .or_default(),
            );
        }
    }

    /// The columns models read from these relations that no one declared, with how
    /// many models read each: most read first, ties by name.
    pub fn gather_columns_read(
        &self,
        relations: &[RelationKey],
    ) -> Vec<(String, usize)> {
        let mut found: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for relation in relations {
            let Some(columns) = self.columns_read.get(&fold_key(relation)) else {
                continue;
            };
            for (column, models) in columns {
                found
                    .entry(column)
                    .or_default()
                    .extend(models.iter().map(String::as_str));
            }
        }
        let mut columns: Vec<(String, usize)> = found
            .into_iter()
            .map(|(column, models)| (column.to_string(), models.len()))
            .filter(|(_, models)| *models > 0)
            .collect();
        columns.sort_by(|(left, left_models), (right, right_models)| {
            right_models.cmp(left_models).then_with(|| left.cmp(right))
        });
        columns
    }
}

impl UsageCounts {
    /// Models that read the relation.
    pub fn count_readers(&self, relation: &RelationKey) -> usize {
        self.readers
            .get(&fold_key(relation))
            .map_or(0, BTreeSet::len)
    }

    pub fn count_function_calls(&self, name: &str) -> usize {
        self.function_calls
            .get(&name.to_lowercase())
            .copied()
            .unwrap_or_default()
    }

    pub fn count_macro_calls(&self, name: &str) -> usize {
        self.macro_calls.get(name).copied().unwrap_or_default()
    }

    /// Models other than `except` that join the two columns with `=`.
    pub fn count_joins(
        &self,
        left: &BaseColumn,
        right: &BaseColumn,
        except: Option<&str>,
    ) -> usize {
        self.joins
            .get(&order_pair(left, right))
            .map_or(0, |models| {
                models
                    .iter()
                    .filter(|model| Some(model.as_str()) != except)
                    .count()
            })
    }

    /// Every joined pair with one column in each of the two relations.
    pub(crate) fn gather_joins_between(
        &self,
        first: &RelationKey,
        second: &RelationKey,
    ) -> Vec<(BaseColumn, BaseColumn)> {
        let (first, second) = (fold_key(first), fold_key(second));
        self.joins
            .keys()
            .filter_map(|(left, right)| {
                match (left.relation == first, right.relation == second) {
                    (true, true) => Some((left.clone(), right.clone())),
                    _ if right.relation == first && left.relation == second => {
                        Some((right.clone(), left.clone()))
                    }
                    _ => None,
                }
            })
            .collect()
    }
}

/// What `model` reads, calls and joins, from its template and its traced query.
pub fn prepare_model_use(
    model: &str,
    template: &str,
    query: &Query,
    lineage: &QueryLineage,
) -> ModelUse {
    prepare_model_use_from(
        model,
        lineage,
        gather_function_calls(query),
        gather_macro_calls(template),
    )
}

/// As `prepare_model_use`, for a caller that kept the calls of a query and a template
/// it read before: only the traced query is read again.
pub fn prepare_model_use_from(
    model: &str,
    lineage: &QueryLineage,
    functions: Vec<String>,
    macros: Vec<String>,
) -> ModelUse {
    let mut reads: Vec<RelationKey> = Vec::new();
    for read in &lineage.relations_read {
        if read.kind == ReadKind::Upstream && !reads.contains(&read.relation) {
            reads.push(read.relation.clone());
        }
    }
    ModelUse {
        model: model.to_string(),
        reads,
        functions,
        macros,
        join_pairs: lineage
            .join_pairs
            .iter()
            .map(|pair| (pair.left.clone(), pair.right.clone()))
            .collect(),
        columns_read: lineage.unknown_column_reads.clone(),
    }
}

/// Every macro call in a template.
pub fn gather_macro_calls(template: &str) -> Vec<String> {
    s2_draft::scan_jinja(template)
        .tags
        .iter()
        .flat_map(|tag| tag.calls.iter().map(|call| call.name.clone()))
        .collect()
}

/// Every function call of a query, lowercased.
pub fn gather_function_calls(query: &Query) -> Vec<String> {
    struct Calls(Vec<String>);
    impl Visitor for Calls {
        type Break = ();
        fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
            if let Expr::Function(function) = expr
                && let Some(name) =
                    function.name.0.last().and_then(|part| part.as_ident())
            {
                self.0.push(name.value.to_lowercase());
            }
            ControlFlow::Continue(())
        }
    }
    let mut calls = Calls(Vec::new());
    let _ = query.visit(&mut calls);
    calls.0
}

fn fold_key(key: &RelationKey) -> RelationKey {
    RelationKey::new(&key.database.to_lowercase(), &key.table.to_lowercase())
}

fn fold_column(column: &BaseColumn) -> BaseColumn {
    BaseColumn {
        relation: fold_key(&column.relation),
        column: column.column.to_lowercase(),
    }
}

fn order_pair(left: &BaseColumn, right: &BaseColumn) -> (BaseColumn, BaseColumn) {
    let (left, right) = (fold_column(left), fold_column(right));
    match left <= right {
        true => (left, right),
        false => (right, left),
    }
}
