//! Statement resolution: which render, which part of it, and whether every table it
//! reads exists. The statement is cut from the compiled text, never printed again.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use s2_catalog::RelationKey;
use s2_project::{
    Materialization, NodeId, NodeKind, ProjectNode, ProjectSnapshot, RenderVariant,
};
use s2_sourcemap::TextSpan;
use s2_sql::sqlparser::ast::{
    ObjectName, ObjectNamePart, Query, SelectItem, SetExpr, Statement, TableFactor,
    Visit, Visitor,
};
use s2_sql::{ParsedSql, locate_span, parse_statements};
use s2_warehouse::{
    Channel, NotReadOnly, QueryLimits, ReadOnlySql, RefusalReason, Warehouse,
    WarehouseError, list_tables_statement, prepare_read_only_statement,
    standardize_database_name,
};

use crate::relations::describe_source;
use crate::upstream::{
    Substitution, UpstreamPolicy, describe_substitutions, substitute_upstream,
};

const EPHEMERAL_CTE_PREFIX: &str = "__dbt__cte__";
const WRAPPER_START: &str = "-- EPHEMERAL-SELECT-WRAPPER-START\nselect * from (\n";
const WRAPPER_END: &str = "-- EPHEMERAL-SELECT-WRAPPER-END";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariantChoice {
    /// The incremental run when the model's own table exists, else the full refresh.
    Auto,
    Incremental,
    FullRefresh,
}

/// A position in the model's template, with the template's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateSpot {
    pub template: String,
    /// Byte offset.
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatementScope {
    Model,
    /// A CTE of the model's main query, by name.
    Cte(String),
    /// The main-query CTE at this spot, else the whole model.
    At(TemplateSpot),
}

#[derive(Debug, Clone)]
pub struct StatementRequest<'a> {
    pub project: &'a ProjectSnapshot,
    pub model: NodeId,
    pub variant: VariantChoice,
    pub scope: StatementScope,
    /// What one-part table names resolve to: the database of the session the
    /// statement runs in (the profile's `database`). `None`: the model's own.
    pub session_database: Option<String>,
    /// For messages: the dbt target and the warehouse user.
    pub target: String,
    pub user: String,
    pub upstream: UpstreamPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStatement {
    pub model: NodeId,
    pub model_name: String,
    /// The CTE previewed; `None` for the whole model.
    pub cte: Option<String>,
    pub variant: RenderVariant,
    /// Every variant the model renders in.
    pub variants: Vec<RenderVariant>,
    pub materialization: Materialization,
    pub statement: ReadOnlySql,
    /// Every table the statement reads, spelled as it reads them.
    pub reads: Vec<RelationKey>,
    /// Those of `reads` it names without a database.
    pub unqualified_reads: Vec<RelationKey>,
    /// Upstream tables read from the shared build or computed on the fly.
    pub substitutions: Vec<Substitution>,
    pub shared_target: Option<String>,
}

impl ResolvedStatement {
    /// The header's variant segment: only incremental models have one.
    pub fn describe_variant(&self) -> Option<&'static str> {
        if self.materialization != Materialization::Incremental {
            return None;
        }
        match self.variant {
            RenderVariant::Normal => Some("incremental run"),
            RenderVariant::FullRefresh => Some("full refresh"),
        }
    }

    /// The header's substitution segment.
    pub fn describe_substitutions(&self) -> Option<String> {
        describe_substitutions(&self.substitutions, self.shared_target.as_deref())
    }
}

/// Which of the relations exist and may be read.
pub trait TableLookup {
    /// Compared as the server compares them: the database as written, the table
    /// without case. The keys returned may be in any case.
    fn find_existing(
        &self,
        relations: &[RelationKey],
    ) -> Result<BTreeSet<RelationKey>, WarehouseError>;
}

/// `information_schema.tables` on the metadata channel.
pub struct WarehouseTables<'a> {
    pub warehouse: &'a dyn Warehouse,
}

impl TableLookup for WarehouseTables<'_> {
    fn find_existing(
        &self,
        relations: &[RelationKey],
    ) -> Result<BTreeSet<RelationKey>, WarehouseError> {
        let mut existing = BTreeSet::new();
        for statement in list_tables_statement(relations) {
            let result = self.warehouse.query(
                &statement,
                Channel::Metadata,
                &QueryLimits::catalog(),
            )?;
            existing.extend(crate::sync::read_table_rows(&result.batches)?);
        }
        Ok(existing)
    }
}

/// Why nothing can be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CannotResolve {
    UnknownModel {
        name: String,
    },
    NotCompiled {
        model: String,
        message: String,
    },
    NoSuchCte {
        model: String,
        cte: String,
        known: Vec<String>,
    },
    /// The compiled text does not have the shape the cut relies on.
    NoAnchor {
        model: String,
        reason: String,
    },
    /// The guard refused the statement.
    NotReadOnly {
        sql: String,
        refusal: NotReadOnly,
    },
    TableMissing(MissingTables),
    Lookup(WarehouseError),
}

/// A source, an upstream model, or the model's own table is not there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingTables {
    pub message: String,
    /// A command that builds what is missing.
    pub command: Option<String>,
    /// The statement that was not sent.
    pub sql: String,
    /// The missing models, in dependency order.
    pub models: Vec<NodeId>,
}

impl CannotResolve {
    pub fn message(&self) -> String {
        match self {
            CannotResolve::UnknownModel { name } => {
                format!("{name} is not a model of this project (or is disabled).")
            }
            CannotResolve::NotCompiled { model, message } => {
                format!("Cannot preview {model}: it did not compile ({message}).")
            }
            CannotResolve::NoSuchCte { model, cte, known } => match known.is_empty() {
                true => format!("{model} has no CTE {cte}: its main query has none."),
                false => format!(
                    "{model} has no CTE {cte} in its main query; it has {}.",
                    known.join(", ")
                ),
            },
            CannotResolve::NoAnchor { model, reason } => {
                format!("Cannot preview {model}: {reason}.")
            }
            CannotResolve::NotReadOnly { refusal, .. } => {
                format!("Not sent: {refusal}")
            }
            CannotResolve::TableMissing(missing) => missing.message.clone(),
            CannotResolve::Lookup(error) => error.to_string(),
        }
    }

    pub fn command(&self) -> Option<&str> {
        match self {
            CannotResolve::TableMissing(missing) => missing.command.as_deref(),
            _ => None,
        }
    }

    /// The statement as it would have been sent, when one was built.
    pub fn sql(&self) -> Option<&str> {
        match self {
            CannotResolve::NotReadOnly { sql, .. } => Some(sql),
            CannotResolve::TableMissing(missing) => Some(&missing.sql),
            _ => None,
        }
    }
}

/// A CTE of the model's main query, in compiled-text byte offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainQueryCte {
    pub name: String,
    /// The name as written.
    pub name_span: TextSpan,
    /// From the name through the closing parenthesis.
    pub span: TextSpan,
}

/// The CTEs of the model's main query, ephemeral models' CTEs left out.
pub fn gather_main_query_ctes(compiled: &str) -> Vec<MainQueryCte> {
    let parsed = parse_statements(compiled);
    let Ok(model) = find_model_statement(&parsed) else {
        return Vec::new();
    };
    gather_ctes(&parsed, model.main)
        .into_iter()
        .filter(|cte| !is_ephemeral_cte(&cte.name))
        .collect()
}

/// One table lookup for every name the statement may need; nothing is sent when a
/// table is missing or the guard refuses.
pub fn resolve_statement(
    request: &StatementRequest,
    lineage: &s2_graph::ProjectLineage,
    tables: &dyn TableLookup,
) -> Result<ResolvedStatement, CannotResolve> {
    let node = find_model(request)?;
    let candidates = gather_candidate_variants(node, request.variant);
    let built: Vec<(RenderVariant, Result<Built, CannotResolve>)> = candidates
        .iter()
        .map(|variant| {
            let session = request.session_database.as_deref();
            (
                *variant,
                build_statement(node, *variant, &request.scope, session),
            )
        })
        .collect();
    let own = fold(&node.relation);
    let mut names: BTreeMap<RelationKey, RelationKey> = BTreeMap::new();
    for (_, outcome) in &built {
        if let Ok(statement) = outcome {
            for read in &statement.reads {
                names.entry(fold(read)).or_insert_with(|| read.clone());
            }
        }
    }
    if candidates.contains(&RenderVariant::Normal)
        && node.config.materialization == Materialization::Incremental
    {
        names
            .entry(own.clone())
            .or_insert_with(|| node.relation.clone());
    }
    let names: Vec<RelationKey> = names.into_values().collect();
    let existing: BTreeSet<RelationKey> = match names.is_empty() {
        true => BTreeSet::new(),
        false => tables
            .find_existing(&names)
            .map_err(CannotResolve::Lookup)?
            .iter()
            .map(fold)
            .collect(),
    };
    let chosen = match candidates.as_slice() {
        [only] => *only,
        _ if existing.contains(&own) => RenderVariant::Normal,
        _ => RenderVariant::FullRefresh,
    };
    let (_, outcome) = built
        .into_iter()
        .find(|(variant, _)| *variant == chosen)
        .expect("the chosen variant is a candidate");
    let statement = outcome?;
    if request.variant == VariantChoice::Incremental
        && node.config.materialization == Materialization::Incremental
        && !existing.contains(&own)
    {
        return Err(describe_missing_own_table(request, node, &statement));
    }
    let missing: Vec<RelationKey> = statement
        .reads
        .iter()
        .filter(|relation| !existing.contains(&fold(relation)))
        .cloned()
        .collect();
    let variants = node.renders.iter().map(|render| render.variant).collect();
    if missing.is_empty() {
        return Ok(ResolvedStatement {
            model: node.id.clone(),
            model_name: node.name.clone(),
            cte: statement.cte,
            variant: chosen,
            variants,
            materialization: node.config.materialization,
            statement: statement.statement,
            reads: statement.reads,
            unqualified_reads: statement.unqualified_reads,
            substitutions: Vec::new(),
            shared_target: None,
        });
    }
    let mut existing = existing;
    let text = statement.statement.as_str().to_string();
    let spliced = substitute_upstream(
        request,
        node,
        lineage,
        tables,
        &text,
        missing,
        &mut existing,
    )
    .map_err(|refused| match refused {
        CannotResolve::TableMissing(missing) => {
            CannotResolve::TableMissing(MissingTables {
                sql: text.clone(),
                ..missing
            })
        }
        other => other,
    })?;
    Ok(ResolvedStatement {
        model: node.id.clone(),
        model_name: node.name.clone(),
        cte: statement.cte,
        variant: chosen,
        variants,
        materialization: node.config.materialization,
        statement: spliced.statement,
        reads: spliced.reads.relations,
        unqualified_reads: spliced.reads.unqualified,
        substitutions: spliced.substitutions,
        shared_target: request
            .upstream
            .shared
            .as_ref()
            .map(|shared| shared.target.clone()),
    })
}

/// The models' tables, or the sources, that stop the statement.
pub(crate) fn refuse_missing(
    request: &StatementRequest,
    node: &ProjectNode,
    lineage: &s2_graph::ProjectLineage,
    missing: &[RelationKey],
) -> CannotResolve {
    CannotResolve::TableMissing(describe_missing_tables(
        request, node, lineage, missing,
    ))
}

/// The text of the compiled model's own statement: its query, without header
/// statements.
pub(crate) fn read_model_statement(compiled: &str) -> Option<String> {
    let parsed = parse_statements(compiled);
    let model = find_model_statement(&parsed).ok()?;
    Some(compiled[model.statement.start..model.statement.end].to_string())
}

struct Built {
    cte: Option<String>,
    statement: ReadOnlySql,
    reads: Vec<RelationKey>,
    unqualified_reads: Vec<RelationKey>,
}

fn find_model<'a>(
    request: &StatementRequest<'a>,
) -> Result<&'a ProjectNode, CannotResolve> {
    let node = request
        .project
        .nodes
        .get(&request.model)
        .filter(|node| node.config.enabled)
        .filter(|node| matches!(node.kind, NodeKind::Model | NodeKind::Snapshot));
    node.ok_or_else(|| CannotResolve::UnknownModel {
        name: request.model.0.clone(),
    })
}

/// An incremental model asked for `Auto` has two candidates; every other request
/// one. A model that is not incremental renders once.
fn gather_candidate_variants(
    node: &ProjectNode,
    choice: VariantChoice,
) -> Vec<RenderVariant> {
    if node.config.materialization != Materialization::Incremental {
        return vec![RenderVariant::Normal];
    }
    match choice {
        VariantChoice::Auto => vec![RenderVariant::Normal, RenderVariant::FullRefresh],
        VariantChoice::Incremental => vec![RenderVariant::Normal],
        VariantChoice::FullRefresh => vec![RenderVariant::FullRefresh],
    }
}

fn build_statement(
    node: &ProjectNode,
    variant: RenderVariant,
    scope: &StatementScope,
    session_database: Option<&str>,
) -> Result<Built, CannotResolve> {
    let Some(render) = node.find_render(variant) else {
        return Err(CannotResolve::NotCompiled {
            model: node.name.clone(),
            message: "it has no compiled SQL for this variant".to_string(),
        });
    };
    let compiled = render.sql.as_str();
    let parsed = parse_statements(compiled);
    let no_anchor = |reason: &str| CannotResolve::NoAnchor {
        model: node.name.clone(),
        reason: reason.to_string(),
    };
    let model = find_model_statement(&parsed).map_err(|reason| {
        match prepare_read_only_statement(compiled) {
            Err(refusal)
                if matches!(refusal.reason, RefusalReason::Unreadable { .. }) =>
            {
                CannotResolve::NotReadOnly {
                    sql: compiled.to_string(),
                    refusal,
                }
            }
            _ => no_anchor(reason),
        }
    })?;
    let ctes = gather_ctes(&parsed, model.main);
    let cte = match scope {
        StatementScope::Model => None,
        StatementScope::Cte(name) => Some(find_cte_named(node, &ctes, name)?),
        StatementScope::At(spot) => find_cte_at(render, &ctes, spot),
    };
    let text = match &cte {
        None => compiled[model.statement.start..model.statement.end].to_string(),
        Some(cte) => {
            cut_cte_statement(compiled, &model, &parsed, cte).map_err(no_anchor)?
        }
    };
    let statement = prepare_read_only_statement(&text).map_err(|refusal| {
        CannotResolve::NotReadOnly {
            sql: text.clone(),
            refusal,
        }
    })?;
    let session_database = session_database
        .filter(|database| !database.is_empty())
        .unwrap_or(&node.relation.database);
    let reads = gather_table_reads(statement.as_str(), session_database)
        .ok_or_else(|| no_anchor("the statement could not be read again"))?;
    Ok(Built {
        cte: cte.map(|cte| cte.name),
        statement,
        reads: reads.relations,
        unqualified_reads: reads.unqualified,
    })
}

/// The model's statement, and its main query: the query itself, or the one dbt's
/// ephemeral wrapper holds.
struct ModelStatement<'p> {
    statement: TextSpan,
    main: MainQuery<'p>,
}

#[derive(Clone, Copy)]
struct MainQuery<'p> {
    query: &'p Query,
    span: TextSpan,
}

fn find_model_statement(
    parsed: &ParsedSql,
) -> Result<ModelStatement<'_>, &'static str> {
    let found = parsed.statements.iter().rev().find_map(|parsed_statement| {
        match &parsed_statement.statement {
            Statement::Query(query) => Some((query.as_ref(), parsed_statement.span)),
            _ => None,
        }
    });
    let Some((query, statement)) = found else {
        return Err("its compiled SQL holds no query");
    };
    let main = match find_wrapped_query(parsed, query, statement) {
        Some(inner) => inner,
        None => MainQuery {
            query,
            span: statement,
        },
    };
    Ok(ModelStatement { statement, main })
}

/// `with __dbt__cte__… as (…) -- EPHEMERAL-SELECT-WRAPPER-START select * from (
/// <model> -- EPHEMERAL-SELECT-WRAPPER-END ) as <name>`: the model is the inner query.
fn find_wrapped_query<'p>(
    parsed: &ParsedSql,
    outer: &'p Query,
    statement: TextSpan,
) -> Option<MainQuery<'p>> {
    let text = parsed.text.as_str();
    let body = &text[statement.start..statement.end];
    let start = statement.start + body.find(WRAPPER_START)? + WRAPPER_START.len();
    let end = statement.start + body.rfind(WRAPPER_END)?;
    if body.matches(WRAPPER_START).count() != 1 || start > end {
        return None;
    }
    let SetExpr::Select(select) = outer.body.as_ref() else {
        return None;
    };
    let [SelectItem::Wildcard(_)] = select.projection.as_slice() else {
        return None;
    };
    let [from] = select.from.as_slice() else {
        return None;
    };
    let TableFactor::Derived { subquery, .. } = &from.relation else {
        return None;
    };
    let inner_end = start + text[start..end].trim_end().len();
    Some(MainQuery {
        query: subquery.as_ref(),
        span: TextSpan::new(start, inner_end),
    })
}

fn gather_ctes(parsed: &ParsedSql, main: MainQuery) -> Vec<MainQueryCte> {
    let Some(with) = &main.query.with else {
        return Vec::new();
    };
    let mut ctes = Vec::new();
    for cte in &with.cte_tables {
        let name = locate_span(&parsed.text, cte.alias.name.span);
        let close = locate_span(&parsed.text, cte.closing_paren_token.0.span);
        let (Some(name_span), Some(close)) = (name, close) else {
            continue;
        };
        ctes.push(MainQueryCte {
            name: cte.alias.name.value.clone(),
            name_span,
            span: TextSpan::new(name_span.start, close.end),
        });
    }
    ctes
}

fn is_ephemeral_cte(name: &str) -> bool {
    name.to_lowercase().starts_with(EPHEMERAL_CTE_PREFIX)
}

fn find_cte_named(
    node: &ProjectNode,
    ctes: &[MainQueryCte],
    name: &str,
) -> Result<MainQueryCte, CannotResolve> {
    let found = ctes.iter().find(|cte| cte.name.eq_ignore_ascii_case(name));
    found.cloned().ok_or_else(|| CannotResolve::NoSuchCte {
        model: node.name.clone(),
        cte: name.to_string(),
        known: ctes
            .iter()
            .filter(|cte| !is_ephemeral_cte(&cte.name))
            .map(|cte| cte.name.clone())
            .collect(),
    })
}

/// The CTE whose text holds the spot; for a spot that maps only to a macro call's
/// whole output, the CTE that output lies in, else the one named by the word there.
fn find_cte_at(
    render: &s2_project::CompiledRender,
    ctes: &[MainQueryCte],
    spot: &TemplateSpot,
) -> Option<MainQueryCte> {
    let point = TextSpan::new(spot.offset, spot.offset);
    let hits = match &render.source_map {
        Some(source_map) => source_map.locate_in_compiled(point),
        None if spot.template == render.sql => vec![point],
        None => Vec::new(),
    };
    let word = find_word_at(&spot.template, spot.offset);
    for hit in hits {
        let holding: Vec<&MainQueryCte> = ctes
            .iter()
            .filter(|cte| match hit.is_empty() {
                true => cte.span.start <= hit.start && hit.start < cte.span.end,
                false => cte.span.start < hit.end && hit.start < cte.span.end,
            })
            .collect();
        let inside_one = holding
            .iter()
            .find(|cte| cte.span.start <= hit.start && hit.end <= cte.span.end);
        if let Some(cte) = inside_one {
            return Some((*cte).clone());
        }
        let named = holding.iter().find(|cte| {
            word.as_deref()
                .is_some_and(|word| cte.name.eq_ignore_ascii_case(word))
        });
        if let Some(cte) = named {
            return Some((*cte).clone());
        }
    }
    None
}

/// The identifier under or just before the offset; quotes are not part of it.
fn find_word_at(text: &str, offset: usize) -> Option<String> {
    let offset = offset.min(text.len());
    let is_word = |character: char| character.is_alphanumeric() || character == '_';
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, character)| is_word(*character))
        .last()
        .map_or(offset, |(index, _)| index);
    let end = text[offset..]
        .char_indices()
        .find(|(_, character)| !is_word(*character))
        .map_or(text.len(), |(index, _)| offset + index);
    (start < end).then(|| text[start..end].to_string())
}

/// Everything from the main query's `with` through the CTE's closing parenthesis,
/// then `select * from <cte>`; the text around the main query stays as it is.
fn cut_cte_statement(
    compiled: &str,
    model: &ModelStatement,
    parsed: &ParsedSql,
    cte: &MainQueryCte,
) -> Result<String, &'static str> {
    let with = model
        .main
        .query
        .with
        .as_ref()
        .ok_or("its main query has no WITH")?;
    let with_start = locate_span(&parsed.text, with.with_token.0.span)
        .ok_or("the position of its WITH is unknown")?
        .start;
    let main = model.main.span;
    if !(main.start <= with_start && cte.span.end <= main.end) {
        return Err("its CTE lies outside its main query");
    }
    let mut text = String::new();
    text.push_str(&compiled[model.statement.start..main.start]);
    text.push_str(&compiled[with_start..cte.span.end]);
    text.push_str("\nselect * from ");
    text.push_str(&compiled[cte.name_span.start..cte.name_span.end]);
    text.push_str(&compiled[main.end..model.statement.end]);
    Ok(text)
}

/// What a statement reads: every table name that is no CTE of it, spelled as
/// written, once each without regard to case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableReads {
    pub relations: Vec<RelationKey>,
    /// Those named without a database, resolved in `session_database`.
    pub unqualified: Vec<RelationKey>,
}

/// `None` when the statement does not parse.
pub fn gather_table_reads(sql: &str, session_database: &str) -> Option<TableReads> {
    let parsed = parse_statements(sql);
    let [statement] = parsed.statements.as_slice() else {
        return None;
    };
    let mut walk = TableWalk::default();
    let _ = statement.statement.visit(&mut walk);
    let mut reads = TableReads::default();
    let mut seen: BTreeSet<RelationKey> = BTreeSet::new();
    for name in walk.names {
        let Some(key) = resolve_key(&name, session_database) else {
            continue;
        };
        if !seen.insert(fold(&key)) {
            continue;
        }
        if name.len() == 1 {
            reads.unqualified.push(key.clone());
        }
        reads.relations.push(key);
    }
    Some(reads)
}

/// Every table the statement reads, once per spelling; `None` when it does not parse.
pub(crate) fn gather_spelled_reads(
    sql: &str,
    session_database: &str,
) -> Option<Vec<RelationKey>> {
    let parsed = parse_statements(sql);
    let [statement] = parsed.statements.as_slice() else {
        return None;
    };
    let mut walk = TableWalk::default();
    let _ = statement.statement.visit(&mut walk);
    let mut reads: Vec<RelationKey> = Vec::new();
    for key in walk
        .names
        .iter()
        .filter_map(|name| resolve_key(name, session_database))
    {
        if !reads.contains(&key) {
            reads.push(key);
        }
    }
    Some(reads)
}

/// The name of every CTE the statement defines, at any depth, lowercase.
pub(crate) fn gather_cte_names(sql: &str) -> BTreeSet<String> {
    struct Names(BTreeSet<String>);
    impl Visitor for Names {
        type Break = ();
        fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
            for cte in query.with.iter().flat_map(|with| &with.cte_tables) {
                self.0.insert(cte.alias.name.value.to_lowercase());
            }
            ControlFlow::Continue(())
        }
    }
    let mut names = Names(BTreeSet::new());
    for statement in &parse_statements(sql).statements {
        let _ = statement.statement.visit(&mut names);
    }
    names.0
}

/// The relation a table name that is no CTE reads.
pub(crate) fn resolve_key(
    name: &[String],
    session_database: &str,
) -> Option<RelationKey> {
    match name {
        [table] => Some(RelationKey::new(session_database, table)),
        [.., database, table] => Some(RelationKey::new(
            &standardize_database_name(database),
            table,
        )),
        [] => None,
    }
}

/// The CTE names in scope during a walk. A name is a CTE inside the query its `WITH`
/// belongs to: in the later CTEs of that `WITH`, its body, and their subqueries; in
/// its own definition only when the `WITH` is recursive.
#[derive(Default)]
pub(crate) struct CteScopes {
    frames: Vec<CteFrame>,
}

struct CteFrame {
    /// In scope where the query starts.
    outer: BTreeSet<String>,
    /// Its own CTEs, lowercase, and the query of each.
    names: Vec<String>,
    queries: Vec<*const Query>,
    recursive: bool,
}

impl CteScopes {
    pub(crate) fn enter(&mut self, query: &Query) {
        let outer = match self.frames.last() {
            None => BTreeSet::new(),
            Some(parent) => {
                let position = parent
                    .queries
                    .iter()
                    .position(|cte_query| std::ptr::eq(*cte_query, query));
                let visible = match position {
                    Some(at) if parent.recursive => &parent.names[..=at],
                    Some(at) => &parent.names[..at],
                    None => &parent.names[..],
                };
                let mut outer = parent.outer.clone();
                outer.extend(visible.iter().cloned());
                outer
            }
        };
        let (names, queries, recursive) = match &query.with {
            Some(with) => (
                with.cte_tables
                    .iter()
                    .map(|cte| cte.alias.name.value.to_lowercase())
                    .collect(),
                with.cte_tables
                    .iter()
                    .map(|cte| &*cte.query as *const Query)
                    .collect(),
                with.recursive,
            ),
            None => (Vec::new(), Vec::new(), false),
        };
        self.frames.push(CteFrame {
            outer,
            names,
            queries,
            recursive,
        });
    }

    pub(crate) fn leave(&mut self) {
        self.frames.pop();
    }

    /// A one-part name that is a CTE here.
    pub(crate) fn is_cte(&self, name: &[String]) -> bool {
        let [table] = name else {
            return false;
        };
        let table = table.to_lowercase();
        self.frames.last().is_some_and(|frame| {
            frame.outer.contains(&table) || frame.names.contains(&table)
        })
    }
}

#[derive(Default)]
struct TableWalk {
    names: Vec<Vec<String>>,
    scopes: CteScopes,
}

impl Visitor for TableWalk {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        self.scopes.enter(query);
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<()> {
        self.scopes.leave();
        ControlFlow::Continue(())
    }

    fn pre_visit_relation(&mut self, relation: &ObjectName) -> ControlFlow<()> {
        let parts: Vec<String> = relation
            .0
            .iter()
            .map(|part| match part {
                ObjectNamePart::Identifier(ident) => ident.value.clone(),
                other => other.to_string(),
            })
            .collect();
        if !self.scopes.is_cte(&parts) {
            self.names.push(parts);
        }
        ControlFlow::Continue(())
    }
}

pub(crate) fn fold(key: &RelationKey) -> RelationKey {
    RelationKey::new(&key.database.to_lowercase(), &key.table.to_lowercase())
}

/// Who writes a missing relation, with the relation as the statement spells it.
enum Missing<'a> {
    Source(&'a ProjectNode, &'a RelationKey),
    Built(&'a ProjectNode, &'a RelationKey),
    Unknown(&'a RelationKey),
}

/// A missing source comes first: no dbt command builds it.
fn describe_missing_tables(
    request: &StatementRequest,
    node: &ProjectNode,
    lineage: &s2_graph::ProjectLineage,
    missing: &[RelationKey],
) -> MissingTables {
    let found: Vec<Missing> = missing
        .iter()
        .map(|relation| find_writer(request.project, relation))
        .collect();
    let not_built: Vec<&RelationKey> = found
        .iter()
        .filter_map(|missing| match missing {
            Missing::Source(_, read) | Missing::Unknown(read) => Some(*read),
            Missing::Built(..) => None,
        })
        .collect();
    if !not_built.is_empty() {
        let names: Vec<String> = found
            .iter()
            .filter_map(|missing| match missing {
                Missing::Source(source, _) => {
                    Some(format!("source {}", describe_source(source).display()))
                }
                Missing::Unknown(read) => {
                    Some(format!("table {}.{}", read.database, read.table))
                }
                Missing::Built(..) => None,
            })
            .collect();
        let tables: Vec<String> = not_built
            .iter()
            .map(|relation| format!("{}.{}", relation.database, relation.table))
            .collect();
        let message = match names.len() {
            1 => format!(
                "Cannot preview {}: {} was not found (no table {} that {} may read).",
                node.name, names[0], tables[0], request.user
            ),
            count => format!(
                "Cannot preview {}: {count} tables it reads were not found: {} (no tables \
                 {} that {} may read).",
                node.name,
                names.join(", "),
                tables.join(", "),
                request.user
            ),
        };
        return MissingTables {
            message,
            command: None,
            sql: String::new(),
            models: Vec::new(),
        };
    }
    let mut models: Vec<(&ProjectNode, &RelationKey)> = found
        .iter()
        .filter_map(|missing| match missing {
            Missing::Built(model, read) => Some((*model, *read)),
            _ => None,
        })
        .collect();
    let order: Vec<&NodeId> = lineage.nodes().map(|node| &node.summary.id).collect();
    models.sort_by_key(|(model, _)| order.iter().position(|id| **id == model.id));
    let names: Vec<&str> = models
        .iter()
        .map(|(model, _)| model.name.as_str())
        .collect();
    let tables: Vec<String> = models
        .iter()
        .map(|(_, read)| format!("{}.{}", read.database, read.table))
        .collect();
    let all_seeds = models.iter().all(|(model, _)| model.kind == NodeKind::Seed);
    let message = match models.len() {
        1 if all_seeds => format!(
            "Cannot preview {}: seed {} is not loaded on target {} (no table {}).",
            node.name, names[0], request.target, tables[0]
        ),
        count if all_seeds => format!(
            "Cannot preview {}: {count} seeds are not loaded on target {} (no tables {}).",
            node.name,
            request.target,
            tables.join(", ")
        ),
        1 => format!(
            "Cannot preview {}: upstream model {} is not built on target {} (no table {}).",
            node.name, names[0], request.target, tables[0]
        ),
        count => format!(
            "Cannot preview {}: {count} upstream models are not built on target {} (no \
             tables {}).",
            node.name,
            request.target,
            tables.join(", ")
        ),
    };
    let verb = match models
        .iter()
        .all(|(model, _)| model.kind == NodeKind::Model)
    {
        _ if all_seeds => "seed",
        true => "run",
        false => "build",
    };
    MissingTables {
        message,
        command: Some(format!("dbt {verb} --select {}", names.join(" "))),
        sql: String::new(),
        models: models.iter().map(|(model, _)| model.id.clone()).collect(),
    }
}

fn find_writer<'a>(project: &'a ProjectSnapshot, read: &'a RelationKey) -> Missing<'a> {
    let writer = project
        .enabled_nodes()
        .find(|node| fold(&node.relation) == fold(read));
    match writer {
        Some(node) if node.kind == NodeKind::Source => Missing::Source(node, read),
        Some(node) => Missing::Built(node, read),
        None => Missing::Unknown(read),
    }
}

fn describe_missing_own_table(
    request: &StatementRequest,
    node: &ProjectNode,
    statement: &Built,
) -> CannotResolve {
    let table = format!("{}.{}", node.relation.database, node.relation.table);
    CannotResolve::TableMissing(MissingTables {
        message: format!(
            "Cannot preview {} as an incremental run: it is not built on target {} (no \
             table {}), so there is no table to run incrementally against.",
            node.name, request.target, table
        ),
        command: Some(format!("dbt run --select {}", node.name)),
        sql: statement.statement.as_str().to_string(),
        models: vec![node.id.clone()],
    })
}
