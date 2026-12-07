//! A missing upstream model: read from the shared build when its table is there, else
//! computed on the fly as a CTE. Names are swapped and CTEs inserted at the token
//! positions the parser gives; the result is guarded and read again before it is sent.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use s2_catalog::RelationKey;
use s2_project::{NodeId, ProjectNode, RenderVariant};
use s2_sourcemap::TextSpan;
use s2_sql::sqlparser::ast::{
    ObjectNamePart, Query, Statement, TableFactor, Visit, Visitor,
};
use s2_sql::{locate_span, parse_statements};
use s2_warehouse::{ReadOnlySql, prepare_read_only_statement};

use crate::statement::{
    CannotResolve, CteScopes, MissingTables, StatementRequest, TableLookup, TableReads,
    fold, gather_cte_names, gather_spelled_reads, gather_table_reads,
    read_model_statement, resolve_key,
};

/// Models computed on the fly at most, unless the request says otherwise.
pub const INLINE_LIMIT: usize = 20;
const CTE_PREFIX: &str = "__s2__";

/// What to do when an upstream model's table is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamPolicy {
    pub shared: Option<SharedBuild>,
    pub on_the_fly: OnTheFly,
}

impl Default for UpstreamPolicy {
    fn default() -> Self {
        UpstreamPolicy {
            shared: None,
            on_the_fly: OnTheFly::UpTo(INLINE_LIMIT),
        }
    }
}

impl UpstreamPolicy {
    /// A missing upstream table stops the statement.
    pub fn stop_at_missing() -> Self {
        UpstreamPolicy {
            shared: None,
            on_the_fly: OnTheFly::Off,
        }
    }

    pub fn shared(mut self, shared: Option<SharedBuild>) -> Self {
        self.shared = shared;
        self
    }

    pub fn on_the_fly(mut self, on_the_fly: OnTheFly) -> Self {
        self.on_the_fly = on_the_fly;
        self
    }
}

/// Where each model lives under another target, e.g. the team's nightly build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedBuild {
    pub target: String,
    pub relations: BTreeMap<NodeId, RelationKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnTheFly {
    Off,
    UpTo(usize),
}

/// A table the statement names that was swapped for another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Substitution {
    SharedBuild {
        model: NodeId,
        read: RelationKey,
        shared: RelationKey,
    },
    OnTheFly {
        model: NodeId,
        read: RelationKey,
        cte: String,
        /// The model's own statement, before the tables it reads were swapped.
        sql: String,
    },
}

/// `2 tables from the shared build (run), 1 computed on the fly`; `None` without any.
pub fn describe_substitutions(
    substitutions: &[Substitution],
    shared_target: Option<&str>,
) -> Option<String> {
    let shared = substitutions
        .iter()
        .filter(|substitution| matches!(substitution, Substitution::SharedBuild { .. }))
        .count();
    let computed = substitutions.len() - shared;
    let mut parts = Vec::new();
    if shared > 0 {
        let tables = match shared {
            1 => "1 table".to_string(),
            count => format!("{count} tables"),
        };
        parts.push(format!(
            "{tables} from the shared build ({})",
            shared_target.unwrap_or_default()
        ));
    }
    if computed > 0 {
        parts.push(format!("{computed} computed on the fly"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The statement with every substitution made, guarded and read again.
pub(crate) struct Spliced {
    pub statement: ReadOnlySql,
    pub reads: TableReads,
    pub substitutions: Vec<Substitution>,
}

#[derive(Debug, Clone)]
enum Replacement {
    Shared(RelationKey),
    Cte(String),
}

impl Replacement {
    fn render(&self) -> String {
        match self {
            Replacement::Shared(relation) => format!(
                "{}.{}",
                quote_name(&relation.database),
                quote_name(&relation.table)
            ),
            Replacement::Cte(name) => quote_name(name),
        }
    }
}

struct Inlined<'a> {
    node: &'a ProjectNode,
    cte: String,
    text: String,
    /// The tables its compiled SQL reads, as spelled.
    reads: Vec<RelationKey>,
}

/// Swaps every missing model table for its shared build or a CTE computing it, level by
/// level: one table lookup per level. Stops past the inline limit, at a missing source,
/// and at a model that cannot be computed here (a seed, one that did not compile).
pub(crate) fn substitute_upstream(
    request: &StatementRequest,
    node: &ProjectNode,
    lineage: &s2_graph::ProjectLineage,
    tables: &dyn TableLookup,
    text: &str,
    missing: Vec<RelationKey>,
    existing: &mut BTreeSet<RelationKey>,
) -> Result<Spliced, CannotResolve> {
    let session_database = session_database_of(request, node);
    let policy = &request.upstream;
    let no_anchor = |reason: &str| CannotResolve::NoAnchor {
        model: node.name.clone(),
        reason: reason.to_string(),
    };
    let writer = |read: &RelationKey| find_model_writer(request, node, read);
    let shared_name = |model: &ProjectNode| {
        policy
            .shared
            .as_ref()
            .and_then(|shared| shared.relations.get(&model.id))
            .cloned()
    };
    let missing_folded: BTreeSet<RelationKey> = missing.iter().map(fold).collect();
    let missing: Vec<RelationKey> = gather_spelled_reads(text, &session_database)
        .ok_or_else(|| no_anchor("the statement could not be read again"))?
        .into_iter()
        .filter(|read| missing_folded.contains(&fold(read)))
        .collect();
    let mut first_shared: Vec<RelationKey> = Vec::new();
    for read in &missing {
        first_shared.extend(writer(read)?.and_then(shared_name));
    }
    look_up(tables, &first_shared, existing)?;

    let mut renames: BTreeMap<NodeId, Replacement> = BTreeMap::new();
    let mut inlined: Vec<Inlined> = Vec::new();
    let mut substitutions: Vec<Substitution> = Vec::new();
    let mut level = missing;
    while !level.is_empty() {
        let mut writers: Vec<(&RelationKey, &ProjectNode)> = Vec::new();
        for read in &level {
            match writer(read)? {
                Some(model) => writers.push((read, model)),
                None => {
                    return Err(crate::statement::refuse_missing(
                        request, node, lineage, &level,
                    ));
                }
            }
        }
        let mut cannot: Vec<RelationKey> = Vec::new();
        let mut asked: Vec<RelationKey> = Vec::new();
        for (read, model) in writers {
            if renames.contains_key(&model.id) {
                continue;
            }
            if let Some(shared) = shared_name(model)
                && existing.contains(&fold(&shared))
            {
                renames.insert(model.id.clone(), Replacement::Shared(shared.clone()));
                substitutions.push(Substitution::SharedBuild {
                    model: model.id.clone(),
                    read: read.clone(),
                    shared,
                });
                continue;
            }
            if policy.on_the_fly == OnTheFly::Off {
                cannot.push(read.clone());
                continue;
            }
            let Some(inline_text) = read_inline_text(model) else {
                cannot.push(read.clone());
                continue;
            };
            let Some(reads) = gather_spelled_reads(&inline_text, &session_database)
            else {
                cannot.push(read.clone());
                continue;
            };
            let cte = name_cte(model, &inlined);
            renames.insert(model.id.clone(), Replacement::Cte(cte.clone()));
            substitutions.push(Substitution::OnTheFly {
                model: model.id.clone(),
                read: read.clone(),
                cte: cte.clone(),
                sql: inline_text.clone(),
            });
            asked.extend(reads.iter().cloned());
            inlined.push(Inlined {
                node: model,
                cte,
                text: inline_text,
                reads,
            });
        }
        if !cannot.is_empty() {
            return Err(crate::statement::refuse_missing(
                request, node, lineage, &cannot,
            ));
        }
        if let OnTheFly::UpTo(limit) = policy.on_the_fly
            && inlined.len() > limit
        {
            return Err(refuse_over_limit(node, lineage, &inlined, limit));
        }
        let mut next: Vec<RelationKey> = Vec::new();
        for read in asked {
            let renamed =
                writer(&read)?.is_some_and(|model| renames.contains_key(&model.id));
            if !existing.contains(&fold(&read)) && !renamed && !next.contains(&read) {
                next.push(read);
            }
        }
        let mut names = next.clone();
        for read in &next {
            names.extend(writer(read)?.and_then(shared_name));
        }
        look_up(tables, &names, existing)?;
        level = next
            .into_iter()
            .filter(|read| !existing.contains(&fold(read)))
            .collect();
    }

    let order: Vec<&NodeId> = lineage.nodes().map(|node| &node.summary.id).collect();
    inlined.sort_by_key(|known| order.iter().position(|id| **id == known.node.id));
    let replace = |read: &RelationKey| -> Result<Option<Replacement>, CannotResolve> {
        if existing.contains(&fold(read)) {
            return Ok(None);
        }
        Ok(writer(read)?.and_then(|model| renames.get(&model.id).cloned()))
    };
    let holds =
        |sql: &str, cte: &str| gather_cte_names(sql).contains(&cte.to_lowercase());
    let clash = inlined
        .iter()
        .find(|known| holds(text, &known.cte))
        .map(|known| (None, known))
        .or_else(|| {
            inlined.iter().find_map(|known| {
                let holder =
                    inlined.iter().find(|other| holds(&other.text, &known.cte));
                holder.map(|holder| (Some(holder), known))
            })
        });
    if let Some((holder, known)) = clash {
        let holder = match holder {
            Some(holder) => format!("upstream model {}", holder.node.name),
            None => "it".to_string(),
        };
        return Err(no_anchor(&format!(
            "{holder} has a CTE named {}, the name dbt S2 gives {} when it computes it on \
             the fly; rename that CTE",
            known.cte, known.node.name
        )));
    }
    let inlined = order_by_reads(inlined, &replace, node)?;
    let mut definitions = Vec::new();
    for known in &inlined {
        let body = rename_tables(&known.text, &session_database, &replace, &no_anchor)?;
        definitions.push(format!("{} as (\n{body}\n)", quote_name(&known.cte)));
    }
    let renamed = rename_tables(text, &session_database, &replace, &no_anchor)?;
    let spliced = insert_ctes(&renamed, &definitions).map_err(no_anchor)?;
    let statement = prepare_read_only_statement(&spliced).map_err(|refusal| {
        CannotResolve::NotReadOnly {
            sql: spliced.clone(),
            refusal,
        }
    })?;
    let reads = gather_table_reads(statement.as_str(), &session_database)
        .ok_or_else(|| no_anchor("the statement could not be read again"))?;
    let unknown = reads
        .relations
        .iter()
        .find(|read| !existing.contains(&fold(read)));
    if let Some(unknown) = unknown {
        return Err(no_anchor(&format!(
            "after its upstream tables were substituted it still reads {}.{}, which was \
             not found",
            unknown.database, unknown.table
        )));
    }
    Ok(Spliced {
        statement,
        reads,
        substitutions,
    })
}

/// Each CTE after the ones its SQL reads; in lineage order where that leaves a choice.
fn order_by_reads<'a>(
    inlined: Vec<Inlined<'a>>,
    replace: &dyn Fn(&RelationKey) -> Result<Option<Replacement>, CannotResolve>,
    node: &ProjectNode,
) -> Result<Vec<Inlined<'a>>, CannotResolve> {
    let mut needs: Vec<BTreeSet<String>> = Vec::new();
    for known in &inlined {
        let mut ctes = BTreeSet::new();
        for read in &known.reads {
            if let Some(Replacement::Cte(cte)) = replace(read)?
                && cte != known.cte
            {
                ctes.insert(cte);
            }
        }
        needs.push(ctes);
    }
    let mut left: Vec<(Inlined, BTreeSet<String>)> =
        inlined.into_iter().zip(needs).collect();
    let mut ordered: Vec<Inlined> = Vec::new();
    while !left.is_empty() {
        let ready = left.iter().position(|(_, needs)| {
            needs
                .iter()
                .all(|cte| ordered.iter().any(|done| done.cte == *cte))
        });
        let Some(ready) = ready else {
            let names = find_cycle(&left);
            let (last, first) = names.split_last().unwrap_or((&"", &[]));
            return Err(CannotResolve::NoAnchor {
                model: node.name.clone(),
                reason: format!(
                    "upstream models {} and {last} read each other's tables, so they \
                     cannot be computed on the fly",
                    first.join(", ")
                ),
            });
        };
        ordered.push(left.remove(ready).0);
    }
    Ok(ordered)
}

/// The names, sorted, of the models of the first cycle among those that wait for each
/// other; a model that only reads a cycle is not on it.
fn find_cycle<'a>(left: &'a [(Inlined, BTreeSet<String>)]) -> Vec<&'a str> {
    let reached = |from: usize| {
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut open = vec![from];
        while let Some(at) = open.pop() {
            for cte in &left[at].1 {
                let next = left.iter().position(|(known, _)| known.cte == *cte);
                if let Some(next) = next
                    && seen.insert(next)
                {
                    open.push(next);
                }
            }
        }
        seen
    };
    let reach: Vec<BTreeSet<usize>> = (0..left.len()).map(reached).collect();
    let name = |at: usize| left[at].0.node.name.as_str();
    let first = (0..left.len())
        .filter(|at| reach[*at].contains(at))
        .min_by_key(|at| name(*at));
    let mut names: Vec<&str> = match first {
        Some(first) => (0..left.len())
            .filter(|at| {
                *at == first || reach[first].contains(at) && reach[*at].contains(&first)
            })
            .map(name)
            .collect(),
        None => (0..left.len()).map(name).collect(),
    };
    names.sort_unstable();
    names
}

/// `__s2__<model>`, unique without case among the CTEs added.
fn name_cte(model: &ProjectNode, inlined: &[Inlined]) -> String {
    let base = format!("{CTE_PREFIX}{}", model.name);
    let taken = |name: &str| {
        inlined
            .iter()
            .any(|known| known.cte.eq_ignore_ascii_case(name))
    };
    let mut name = base.clone();
    let mut count = 1;
    while taken(&name) {
        count += 1;
        name = format!("{base}_{count}");
    }
    name
}

pub(crate) fn session_database_of(
    request: &StatementRequest,
    node: &ProjectNode,
) -> String {
    request
        .session_database
        .as_deref()
        .filter(|database| !database.is_empty())
        .unwrap_or(&node.relation.database)
        .to_string()
}

fn look_up(
    tables: &dyn TableLookup,
    names: &[RelationKey],
    existing: &mut BTreeSet<RelationKey>,
) -> Result<(), CannotResolve> {
    let unknown: Vec<RelationKey> = names
        .iter()
        .filter(|name| !existing.contains(&fold(name)))
        .cloned()
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let found = tables
        .find_existing(&unknown)
        .map_err(CannotResolve::Lookup)?;
    existing.extend(found.iter().map(fold));
    Ok(())
}

/// The model or snapshot whose table `read` names: the one it spells exactly, else the
/// only one that matches without case. `None` for a source or an unknown table.
fn find_model_writer<'a>(
    request: &StatementRequest<'a>,
    node: &ProjectNode,
    read: &RelationKey,
) -> Result<Option<&'a ProjectNode>, CannotResolve> {
    let not_source = |found: &'a ProjectNode| {
        (found.kind != s2_project::NodeKind::Source).then_some(found)
    };
    let nodes = || request.project.enabled_nodes();
    if let Some(exact) = nodes().find(|found| found.relation == *read) {
        return Ok(not_source(exact));
    }
    let alike: Vec<&ProjectNode> = nodes()
        .filter(|found| fold(&found.relation) == fold(read))
        .collect();
    match alike.as_slice() {
        [] => Ok(None),
        [one] => Ok(not_source(one)),
        several => {
            let names: Vec<&str> =
                several.iter().map(|found| found.name.as_str()).collect();
            let (last, first) = names.split_last().unwrap_or((&"", &[]));
            Err(CannotResolve::NoAnchor {
                model: node.name.clone(),
                reason: format!(
                    "{}.{} may be the table of {} or of {last}, whose names differ only in \
                     case; write it as one of them spells it",
                    read.database,
                    read.table,
                    first.join(", ")
                ),
            })
        }
    }
}

/// The full refresh when the model has one: what its table holds after a first build.
fn read_inline_text(model: &ProjectNode) -> Option<String> {
    let render = model
        .find_render(RenderVariant::FullRefresh)
        .or_else(|| model.find_render(RenderVariant::Normal))?;
    read_model_statement(&render.sql)
}

fn refuse_over_limit(
    node: &ProjectNode,
    lineage: &s2_graph::ProjectLineage,
    inlined: &[Inlined],
    limit: usize,
) -> CannotResolve {
    let order: Vec<&NodeId> = lineage.nodes().map(|node| &node.summary.id).collect();
    let mut models: Vec<&ProjectNode> =
        inlined.iter().map(|known| known.node).collect();
    models.sort_by_key(|model| order.iter().position(|id| **id == model.id));
    let names: Vec<&str> = models.iter().map(|model| model.name.as_str()).collect();
    CannotResolve::TableMissing(MissingTables {
        message: format!(
            "Cannot preview {}: {} upstream models are not built, and dbt S2 computes at \
             most {limit} on the fly. Build them first:",
            node.name,
            models.len()
        ),
        command: Some(format!("dbt run --select {}", names.join(" "))),
        sql: String::new(),
        models: models.iter().map(|model| model.id.clone()).collect(),
    })
}

/// Every table factor naming a renamed relation gets the new name, and the name it had
/// as its alias when it had none, so that `stg_orders.order_id` still reads.
fn rename_tables(
    sql: &str,
    session_database: &str,
    replace: &dyn Fn(&RelationKey) -> Result<Option<Replacement>, CannotResolve>,
    cannot_rename: &dyn Fn(&str) -> CannotResolve,
) -> Result<String, CannotResolve> {
    let parsed = parse_statements(sql);
    let [statement] = parsed.statements.as_slice() else {
        return Err(cannot_rename(
            "a statement to substitute in could not be read",
        ));
    };
    let mut walk = FactorWalk::default();
    let _ = statement.statement.visit(&mut walk);
    let mut edits: Vec<(TextSpan, String)> = Vec::new();
    for factor in &walk.factors {
        let Some(key) = resolve_key(&factor.parts, session_database) else {
            continue;
        };
        let Some(replacement) = replace(&key)? else {
            continue;
        };
        let unknown = || cannot_rename("the position of a table name is unknown");
        let (Some(first), Some(last)) = (factor.spans.first(), factor.spans.last())
        else {
            return Err(unknown());
        };
        let start = locate_span(&parsed.text, *first).ok_or_else(unknown)?;
        let end = locate_span(&parsed.text, *last).ok_or_else(unknown)?;
        let mut new_text = replacement.render();
        if !factor.has_alias {
            new_text.push_str(" as ");
            new_text.push_str(&sql[end.start..end.end]);
        }
        edits.push((TextSpan::new(start.start, end.end), new_text));
    }
    edits.sort_by_key(|(span, _)| span.start);
    let overlapping = edits.windows(2).any(|pair| pair[1].0.start < pair[0].0.end);
    if overlapping {
        return Err(cannot_rename("two table names to substitute overlap"));
    }
    let mut text = sql.to_string();
    for (span, new_text) in edits.iter().rev() {
        text.replace_range(span.start..span.end, new_text);
    }
    Ok(text)
}

/// The definitions go first in the statement's own `WITH`, or in a new one.
fn insert_ctes(sql: &str, definitions: &[String]) -> Result<String, &'static str> {
    if definitions.is_empty() {
        return Ok(sql.to_string());
    }
    let parsed = parse_statements(sql);
    let [statement] = parsed.statements.as_slice() else {
        return Err("the statement could not be read before the CTEs were inserted");
    };
    let Statement::Query(query) = &statement.statement else {
        return Err("the statement is not a query");
    };
    let joined = definitions.join(",\n");
    let first_cte = query.with.as_ref().and_then(|with| with.cte_tables.first());
    match first_cte {
        Some(cte) => {
            let at = locate_span(&parsed.text, cte.alias.name.span)
                .ok_or("the position of its first CTE is unknown")?
                .start;
            Ok(format!("{}{joined},\n{}", &sql[..at], &sql[at..]))
        }
        None => {
            let at = statement.span.start;
            Ok(format!("{}with {joined}\n{}", &sql[..at], &sql[at..]))
        }
    }
}

fn quote_name(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

#[derive(Default)]
struct FactorWalk {
    factors: Vec<NamedFactor>,
    scopes: CteScopes,
}

struct NamedFactor {
    parts: Vec<String>,
    spans: Vec<s2_sql::sqlparser::tokenizer::Span>,
    has_alias: bool,
}

impl Visitor for FactorWalk {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        self.scopes.enter(query);
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<()> {
        self.scopes.leave();
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        if let TableFactor::Table { name, alias, .. } = factor {
            let mut parts = Vec::new();
            let mut spans = Vec::new();
            for part in &name.0 {
                match part {
                    ObjectNamePart::Identifier(ident) => {
                        parts.push(ident.value.clone());
                        spans.push(ident.span);
                    }
                    other => parts.push(other.to_string()),
                }
            }
            if spans.len() == parts.len() && !self.scopes.is_cte(&parts) {
                self.factors.push(NamedFactor {
                    parts,
                    spans,
                    has_alias: alias.is_some(),
                });
            }
        }
        ControlFlow::Continue(())
    }
}
