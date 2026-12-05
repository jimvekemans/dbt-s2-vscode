//! `replay`: name positions of real models, replayed as if typed, through
//! `s2-complete`: is the original name offered, and at which rank once the first 0 to
//! 3 characters are typed?

use std::collections::{BTreeMap, HashSet};
use std::ops::ControlFlow;
use std::path::Path;
use std::time::{Duration, Instant};

use s2_catalog::{Completeness, RelationKey, SchemaLookup};
use s2_complete::{
    Candidate, CompletionList, Cursor, DeclaredColumns, FileKind, FunctionCatalogue,
    ModelColumn, ModelInfo, ModelUse, SourceInfo, Subject, UsageCounts, World,
    gather_candidates, gather_usage_counts, locate_sql_cursor, prepare_model_use,
};
use s2_graph::IndexedProject;
use s2_lineage::{InjectedModel, Symbol, SymbolKind, SymbolTarget};
use s2_project::{Materialization, NodeKind, ProjectNode, RenderVariant};
use s2_sql::sqlparser::ast::{Query, Visit, Visitor};
use s2_sql::{Clause, SqlText, TextSpan, find_model_query, locate_span};

use crate::load::{gather_injected_models, gather_models};
use crate::stats::{
    DetailsFile, SeededRandom, describe_times, prepare_context as prepare_sql_context,
    split_fair_shares,
};

/// Ranks are measured after this many characters typed, from none on.
const TYPED_STEPS: usize = 4;
const TOP: [usize; 3] = [1, 5, 10];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NameKind {
    Table,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Way {
    Forward,
    InPlace,
}

/// What the wanted item is.
enum Wanted {
    Relation(RelationKey),
    Cte(String),
    Column(String),
}

struct Position<'p> {
    node: &'p ProjectNode,
    sql: &'p str,
    span: TextSpan,
    kind: NameKind,
    /// The name as typed: the model, the source table, the CTE or the column.
    typed_name: String,
    wanted: Wanted,
}

pub struct ReplayOptions<'a> {
    pub positions: usize,
    pub seed: u64,
    pub details: Option<&'a Path>,
    pub project: Option<&'a Path>,
}

/// What the project gives `s2-complete`.
struct Project<'p> {
    indexed: &'p IndexedProject,
    models: Vec<ModelInfo>,
    sources: Vec<SourceInfo>,
    usage: UsageCounts,
    injected: Vec<InjectedModel>,
}

/// The replay measures names; functions only follow them in a list.
struct NoFunctions;

impl FunctionCatalogue for NoFunctions {
    fn find_function(&self, _name: &str) -> Option<&str> {
        None
    }
    fn list_functions(&self) -> Vec<&str> {
        Vec::new()
    }
    fn describe_signature(&self, _name: &str) -> String {
        String::new()
    }
    fn prepare_snippet(&self, _name: &str) -> String {
        String::new()
    }
    fn describe_kind(&self, _name: &str) -> String {
        String::new()
    }
    fn list_parameters(&self, _name: &str) -> Vec<String> {
        Vec::new()
    }
    fn describe_purpose(&self, _name: &str) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Columns {
    Known,
    NotKnown,
    /// Typed forward in a select list whose FROM is not written yet.
    NoFromYet,
}

struct Measured {
    columns: Columns,
    offered: bool,
    /// Per characters typed: `None` when the name is shorter; else the rank, if found.
    ranks: [Option<Option<usize>>; TYPED_STEPS],
    times: Vec<Duration>,
}

#[derive(Default)]
struct Row {
    positions: usize,
    no_from_yet: usize,
    known: usize,
    offered: usize,
    offered_known: usize,
    /// Per characters typed: positions measured, and how many in each top.
    measured: [usize; TYPED_STEPS],
    top: [[usize; TOP.len()]; TYPED_STEPS],
}

pub fn run_replay(
    indexed: &IndexedProject,
    options: &ReplayOptions,
) -> Result<(), String> {
    let mut details =
        DetailsFile::open(options.details).map_err(|error| error.to_string())?;
    let models = gather_models(indexed);
    let per_model: Vec<Vec<Position>> = models
        .iter()
        .map(|node| gather_positions(indexed, node))
        .collect();
    let available: Vec<usize> = per_model.iter().map(Vec::len).collect();
    let shares = split_fair_shares(&available, options.positions);
    let mut random = SeededRandom::new(options.seed);
    let mut sampled: Vec<Position> = Vec::new();
    for (mut positions, share) in per_model.into_iter().zip(shares) {
        random.shuffle(&mut positions);
        positions.truncate(share);
        sampled.extend(positions);
    }

    let project = prepare_project(indexed, options.project);
    println!(
        "replay: {} models, {} eligible positions, {} sampled (seed {})",
        models.len(),
        available.iter().sum::<usize>(),
        sampled.len(),
        options.seed,
    );
    let mut panics = 0;
    for way in [Way::Forward, Way::InPlace] {
        let mut rows: BTreeMap<NameKind, Row> = BTreeMap::new();
        let mut times = Vec::new();
        for position in &sampled {
            let measured =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    measure_position(&project, position, way, &mut details)
                }));
            let Ok(measured) = measured else {
                panics += 1;
                continue;
            };
            times.extend(measured.times.iter().copied());
            let row = rows.entry(position.kind).or_default();
            row.positions += 1;
            row.offered += usize::from(measured.offered);
            row.no_from_yet += usize::from(measured.columns == Columns::NoFromYet);
            if measured.columns == Columns::Known {
                row.known += 1;
                row.offered_known += usize::from(measured.offered);
                for (typed, rank) in measured.ranks.iter().enumerate() {
                    let Some(rank) = rank else {
                        continue;
                    };
                    row.measured[typed] += 1;
                    for (index, top) in TOP.iter().enumerate() {
                        if rank.is_some_and(|rank| rank < *top) {
                            row.top[typed][index] += 1;
                        }
                    }
                }
            }
        }
        print_rows(way, &rows, &times);
    }
    println!("panics caught: {panics}");
    Ok(())
}

fn prepare_project<'p>(
    indexed: &'p IndexedProject,
    folder: Option<&Path>,
) -> Project<'p> {
    let snapshot = &indexed.snapshot;
    let mut models = Vec::new();
    let mut sources = Vec::new();
    let mut uses = Vec::new();
    for node in snapshot.enabled_nodes() {
        match node.kind {
            NodeKind::Model => {
                models.push(describe_model(indexed, node));
                if let Some(model_use) = describe_use(indexed, node, folder) {
                    uses.push(model_use);
                }
            }
            NodeKind::Source => sources.push(describe_source(indexed, node)),
            NodeKind::Seed | NodeKind::Snapshot => {}
        }
    }
    Project {
        indexed,
        models,
        sources,
        usage: gather_usage_counts(&uses),
        injected: gather_injected_models(indexed),
    }
}

fn describe_model(indexed: &IndexedProject, node: &ProjectNode) -> ModelInfo {
    let config = &node.config;
    let materialized = match config.materialization {
        Materialization::Table => "table",
        Materialization::View => "view",
        Materialization::Incremental => "incremental",
        Materialization::Ephemeral => "ephemeral",
        Materialization::Seed => "seed",
        Materialization::Other => "model",
    };
    let key_columns = [
        &config.shard_key,
        &config.sort_key,
        &config.primary_key,
        &config.unique_key,
        &config.unique_table_key,
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect();
    let columns = indexed
        .catalog
        .find_relation(&node.relation)
        .map(|(_, schema)| {
            schema
                .columns
                .iter()
                .map(|column| ModelColumn {
                    name: column.name.clone(),
                    data_type: column.data_type.clone(),
                    copies: None,
                })
                .collect()
        })
        .unwrap_or_default();
    ModelInfo {
        name: node.name.clone(),
        relation: node.relation.clone(),
        materialized: materialized.to_string(),
        key_columns,
        file: node
            .file_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        columns,
    }
}

/// `source.<package>.<source>.<table>`.
fn describe_source(indexed: &IndexedProject, node: &ProjectNode) -> SourceInfo {
    let parts: Vec<&str> = node.id.0.split('.').collect();
    let source = parts.get(2).copied().unwrap_or_default().to_string();
    let columns = match indexed.catalog.find_relation(&node.relation) {
        Some((_, schema)) if !schema.columns.is_empty() => DeclaredColumns::Declared(
            schema
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect(),
        ),
        _ => DeclaredColumns::NotDeclared,
    };
    SourceInfo {
        source,
        table: node.name.clone(),
        relation: node.relation.clone(),
        columns,
    }
}

fn describe_use(
    indexed: &IndexedProject,
    node: &ProjectNode,
    folder: Option<&Path>,
) -> Option<ModelUse> {
    let render = node.find_render(RenderVariant::Normal)?;
    let lineage = indexed.lineage.find_node(&node.id)?;
    let variant = lineage
        .variants
        .iter()
        .find(|variant| variant.variant == RenderVariant::Normal)?;
    let parsed = s2_sql::parse_statements(&render.sql);
    let query = find_model_query(&parsed)?;
    let template = match (folder, &node.file_path) {
        (Some(folder), Some(path)) => {
            std::fs::read_to_string(folder.join(path)).unwrap_or_default()
        }
        _ => String::new(),
    };
    Some(prepare_model_use(
        &node.name,
        &template,
        query,
        &variant.lineage,
    ))
}

fn gather_positions<'p>(
    indexed: &'p IndexedProject,
    node: &'p ProjectNode,
) -> Vec<Position<'p>> {
    let Some(render) = node.find_render(RenderVariant::Normal) else {
        return Vec::new();
    };
    let Some(lineage) = indexed.lineage.find_node(&node.id) else {
        return Vec::new();
    };
    let Some(variant) = lineage
        .variants
        .iter()
        .find(|variant| variant.variant == RenderVariant::Normal)
    else {
        return Vec::new();
    };
    let sql = render.sql.as_str();
    let parsed = s2_sql::parse_statements(sql);
    let Some(query) = find_model_query(&parsed) else {
        return Vec::new();
    };
    let cte_names = gather_cte_names(query, &parsed.text);
    let snapshot = &indexed.snapshot;
    variant
        .lineage
        .symbols
        .iter()
        .filter_map(|symbol| {
            let span = locate_span(&parsed.text, symbol.at)?;
            let (kind, typed_name, wanted) = match symbol.kind {
                SymbolKind::Relation if cte_names.contains(&span) => return None,
                SymbolKind::Relation => {
                    let key = relation_target(symbol)?;
                    // `{{ this }}`: never offered, the model is not offered to itself.
                    if same_key(&key, &node.relation) {
                        return None;
                    }
                    let named = snapshot.enabled_nodes().find(|known| {
                        known.relation.database.eq_ignore_ascii_case(&key.database)
                            && known.relation.table.eq_ignore_ascii_case(&key.table)
                    })?;
                    (NameKind::Table, named.name.clone(), Wanted::Relation(key))
                }
                SymbolKind::Cte => (
                    NameKind::Table,
                    symbol.name.clone(),
                    Wanted::Cte(symbol.name.clone()),
                ),
                SymbolKind::Column => (
                    NameKind::Column,
                    symbol.name.clone(),
                    Wanted::Column(symbol.name.clone()),
                ),
                _ => return None,
            };
            Some(Position {
                node,
                sql,
                span,
                kind,
                typed_name,
                wanted,
            })
        })
        .collect()
}

fn relation_target(symbol: &Symbol) -> Option<RelationKey> {
    symbol.targets.iter().find_map(|target| match target {
        SymbolTarget::Relation(key) => Some(key.clone()),
        _ => None,
    })
}

fn gather_cte_names(query: &Query, text: &SqlText) -> HashSet<TextSpan> {
    struct Names<'t> {
        text: &'t SqlText,
        found: HashSet<TextSpan>,
    }
    impl Visitor for Names<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
            for cte in query.with.iter().flat_map(|with| &with.cte_tables) {
                if let Some(name) = locate_span(self.text, cte.alias.name.span) {
                    self.found.insert(name);
                }
            }
            ControlFlow::Continue(())
        }
    }
    let mut names = Names {
        text,
        found: HashSet::new(),
    };
    let _ = query.visit(&mut names);
    names.found
}

fn measure_position(
    project: &Project,
    position: &Position,
    way: Way,
    details: &mut DetailsFile,
) -> Measured {
    let world = World {
        schemas: &project.indexed.catalog,
        default_database: project.indexed.snapshot.default_database.clone(),
        file: FileKind::Model {
            name: position.node.name.clone(),
            relation: position.node.relation.clone(),
        },
        models: &project.models,
        sources: &project.sources,
        macros: &[],
        variables: &[],
        usage: &project.usage,
        functions: &NoFunctions,
        injected_models: &project.injected,
    };
    let before = &position.sql[..position.span.start];
    let after = match way {
        Way::Forward => "",
        Way::InPlace => &position.sql[position.span.end..],
    };
    let name: Vec<char> = position.typed_name.chars().collect();
    let mut measured = Measured {
        columns: Columns::Known,
        offered: false,
        ranks: [None; TYPED_STEPS],
        times: Vec::new(),
    };
    for typed_count in 0..TYPED_STEPS {
        if typed_count > name.len() {
            break;
        }
        let typed: String = name[..typed_count].iter().collect();
        let text = format!("{before}{typed}{after}");
        let started = Instant::now();
        let cursor = Cursor::Sql(Box::new(locate_sql_cursor(
            &text,
            before.len() + typed.len(),
            &world,
        )));
        let list = gather_candidates(&cursor, &world);
        measured.times.push(started.elapsed());
        let matching: Vec<&Candidate> = list
            .items
            .iter()
            .filter(|item| starts_with_typed(item, &typed))
            .collect();
        let rank = matching
            .iter()
            .position(|item| is_wanted(item, &position.wanted, &world));
        if typed_count == 0 {
            measured.offered = rank.is_some();
            if rank.is_none()
                && let Cursor::Sql(cursor) = &cursor
            {
                measured.columns = decide_columns(cursor);
            }
            if rank.is_none() && details.is_open() {
                write_case(details, position, way, &list);
            }
        }
        measured.ranks[typed_count] = Some(rank);
    }
    measured
}

/// Whether a name that is not offered could still be one nobody knows.
fn decide_columns(cursor: &s2_complete::SqlCursor) -> Columns {
    let visible = &cursor.visible;
    let no_from_yet = visible.clause == Clause::SelectList
        && visible.inputs.is_empty()
        && visible.qualified.is_none();
    let open = match &visible.qualified {
        Some(input) => input.completeness == Completeness::Open,
        None => visible
            .inputs
            .iter()
            .chain(&visible.outer_inputs)
            .any(|input| input.completeness == Completeness::Open),
    };
    match (no_from_yet, open) {
        (true, _) => Columns::NoFromYet,
        (false, true) => Columns::NotKnown,
        (false, false) => Columns::Known,
    }
}

/// As an editor filters: the start of the name, or of a part after a dot.
fn starts_with_typed(item: &Candidate, typed: &str) -> bool {
    let typed = typed.to_lowercase();
    let starts = |text: &str| text.trim_matches('`').to_lowercase().starts_with(&typed);
    starts(&item.filter) || item.label.split('.').any(starts)
}

fn is_wanted(item: &Candidate, wanted: &Wanted, world: &World) -> bool {
    match (wanted, &item.subject) {
        (Wanted::Column(name), Subject::Column { column, .. }) => {
            column.name.eq_ignore_ascii_case(name)
        }
        (Wanted::Column(name), Subject::Plain) => item.label.eq_ignore_ascii_case(name),
        (Wanted::Cte(name), Subject::Cte { name: cte, .. }) => {
            cte.eq_ignore_ascii_case(name)
        }
        (Wanted::Relation(key), Subject::Model { name }) => world
            .models
            .iter()
            .any(|model| model.name == *name && same_key(&model.relation, key)),
        (Wanted::Relation(key), Subject::Source { source, table }) => {
            world.sources.iter().any(|known| {
                known.source == *source
                    && known.table == *table
                    && same_key(&known.relation, key)
            })
        }
        (Wanted::Relation(key), Subject::Cte { .. }) => {
            item.label.eq_ignore_ascii_case(&key.table)
        }
        _ => false,
    }
}

fn same_key(left: &RelationKey, right: &RelationKey) -> bool {
    left.database.eq_ignore_ascii_case(&right.database)
        && left.table.eq_ignore_ascii_case(&right.table)
}

fn write_case(
    details: &mut DetailsFile,
    position: &Position,
    way: Way,
    list: &CompletionList,
) {
    let shown: Vec<&str> = list
        .items
        .iter()
        .take(30)
        .map(|item| item.label.as_str())
        .collect();
    details.write_line(&format!(
        "{way:?} {:?} not offered: model={} name={} items({})=[{}] empty_because={:?}\n    {}",
        position.kind,
        position.node.id.0,
        position.typed_name,
        list.items.len(),
        shown.join(", "),
        list.empty_because,
        prepare_sql_context(position.sql, position.span.start, position.span.end, 160),
    ));
}

fn share(part: usize, whole: usize) -> String {
    match whole {
        0 => "-".to_string(),
        whole => format!("{:.1}%", part as f64 * 100.0 / whole as f64),
    }
}

fn print_rows(way: Way, rows: &BTreeMap<NameKind, Row>, times: &[Duration]) {
    let title = match way {
        Way::Forward => "forward (text up to the cursor only)",
        Way::InPlace => "in place (the name removed, the rest kept)",
    };
    println!("\n{title}");
    for (kind, row) in rows {
        let kind = match kind {
            NameKind::Table => "table",
            NameKind::Column => "column",
        };
        println!(
            "  {kind}: {} positions, offered {} ({}); no FROM yet at {}; columns known at {}, offered there {} ({})",
            row.positions,
            row.offered,
            share(row.offered, row.positions),
            row.no_from_yet,
            row.known,
            row.offered_known,
            share(row.offered_known, row.known),
        );
        for typed in 0..TYPED_STEPS {
            let measured = row.measured[typed];
            println!(
                "    {typed} typed: {measured} positions; first 1 {}, first 5 {}, first 10 {}",
                share(row.top[typed][0], measured),
                share(row.top[typed][1], measured),
                share(row.top[typed][2], measured),
            );
        }
    }
    println!(
        "  time per request (cursor and list): {}",
        describe_times(times)
    );
}
