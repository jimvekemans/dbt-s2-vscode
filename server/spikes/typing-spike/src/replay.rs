//! `replay`: name positions of real models, replayed as if typed, through
//! `s2-complete`: is the original name offered, and at which rank once the first
//! characters are typed? Stdout carries counts and timings only.

use std::collections::{BTreeMap, HashSet};
use std::ops::ControlFlow;
use std::path::Path;
use std::time::{Duration, Instant};

use s2_catalog::{Completeness, RelationKey, SchemaLookup};
use s2_complete::{
    Candidate, CompletionList, Cursor, DeclaredColumns, FileKind, FunctionCatalogue,
    ModelColumn, ModelInfo, ModelKind, ModelUse, ParseStep, SourceInfo, SqlCursor,
    Subject, UsageCounts, World, gather_candidates, gather_usage_counts,
    locate_sql_cursor, prepare_model_use,
};
use s2_graph::IndexedProject;
use s2_lineage::{InjectedModel, Symbol, SymbolKind, SymbolTarget};
use s2_project::{Materialization, NodeKind, ProjectNode, RenderVariant};
use s2_sql::sqlparser::ast::{
    Query, Select, SetExpr, Spanned, TableFactor, Visit, Visitor,
};
use s2_sql::{Clause, Slot, SqlText, TextSpan, find_model_query, locate_span};

use crate::load::{gather_injected_models, gather_models};
use crate::stats::{
    DetailsFile, SeededRandom, find_percentile, prepare_context as prepare_sql_context,
    split_fair_shares,
};

/// Ranks are measured after this many characters typed, from none on.
const TYPED_STEPS: usize = 4;
const TOP: [usize; 3] = [1, 5, 10];
/// How far "characters until the first five" is followed.
const MAX_TYPED: usize = 12;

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

/// Where a wanted table is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum TablePlace {
    /// A model or source, the only table of a CTE.
    ModelInOneTableCte,
    CteAfterFrom,
    CteAfterJoin,
    /// A model or source in a larger query.
    ModelDirect,
}

/// What the wanted item is.
enum Wanted {
    Relation(RelationKey),
    Cte(String),
    Column(String),
}

/// Whether a select around the position has its FROM after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FromAfter {
    Yes,
    No,
}

struct Position<'p> {
    node: &'p ProjectNode,
    sql: &'p str,
    span: TextSpan,
    kind: NameKind,
    /// The name as typed: the model, the source table, the CTE or the column.
    typed_name: String,
    wanted: Wanted,
    from_after: FromAfter,
    table_place: Option<TablePlace>,
    /// Inside a call whose own syntax has a word: `trim(x from y)`, `position(a in b)`.
    in_worded_call: bool,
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
    /// By model name, to leave the replayed model out of the counts.
    uses: BTreeMap<String, ModelUse>,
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
    /// An input the name could come from has columns nobody declared.
    NotAllKnown,
    /// Typed forward where a select around it has no FROM yet.
    NoFromYet,
}

/// What the wanted column looks like where it is missed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Shape {
    AliasOfTheSelectList,
    BehindQualifier,
    InsideOpenBrackets,
    Plain,
}

/// The cursor as the code saw it, for a missed column.
type MissKey = (ParseStep, Clause, Slot, Shape);

struct Measured {
    columns: Columns,
    offered: bool,
    /// Per characters typed: `None` when the name is shorter; else the rank, if found.
    ranks: [Option<Option<usize>>; TYPED_STEPS],
    /// Characters typed until the name is in the first five; `None` beyond the limit.
    typed_until_five: Option<usize>,
    miss: Option<MissKey>,
    times: Vec<(Duration, usize)>,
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
    /// Characters until the first five; `MAX_TYPED + 1` when never.
    typed_until_five: Vec<usize>,
}

impl Row {
    /// Counted whatever is known.
    fn add_all(&mut self, measured: &Measured) {
        self.positions += 1;
        self.offered += usize::from(measured.offered);
        for typed in 0..TYPED_STEPS {
            let Some(rank) = measured.ranks[typed] else {
                continue;
            };
            self.measured[typed] += 1;
            for (index, top) in TOP.iter().enumerate() {
                self.top[typed][index] +=
                    usize::from(rank.is_some_and(|rank| rank < *top));
            }
        }
    }

    fn add(&mut self, measured: &Measured) {
        self.positions += 1;
        self.offered += usize::from(measured.offered);
        self.no_from_yet += usize::from(measured.columns == Columns::NoFromYet);
        if measured.columns != Columns::Known {
            return;
        }
        self.known += 1;
        self.offered_known += usize::from(measured.offered);
        self.typed_until_five
            .push(measured.typed_until_five.unwrap_or(MAX_TYPED + 1));
        for typed in 0..TYPED_STEPS {
            let Some(rank) = measured.ranks[typed] else {
                continue;
            };
            self.measured[typed] += 1;
            for (index, top) in TOP.iter().enumerate() {
                self.top[typed][index] +=
                    usize::from(rank.is_some_and(|rank| rank < *top));
            }
        }
    }
}

/// The slowest request: its time and its token count.
#[derive(Default)]
struct Slowest {
    time: Duration,
    text: String,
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

    let mut project = prepare_project(indexed, options.project);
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
        let mut not_all_known = Row::default();
        let mut worded_calls = (0usize, 0usize);
        let mut left_out: Option<&str> = None;
        let mut tables: BTreeMap<TablePlace, Row> = BTreeMap::new();
        let mut misses: BTreeMap<MissKey, usize> = BTreeMap::new();
        let mut times = Vec::new();
        let mut slowest = Slowest::default();
        for position in &sampled {
            let model = position.node.name.as_str();
            if left_out != Some(model) {
                // The model being replayed reads the wanted column itself.
                if let Some(back) = left_out.and_then(|name| project.uses.get(name)) {
                    project.usage.add_model(back);
                }
                if let Some(out) = project.uses.get(model) {
                    project.usage.remove_model(out);
                }
                left_out = Some(model);
            }
            let measured =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    measure_position(&project, position, way, &mut details)
                }));
            let Ok(measured) = measured else {
                panics += 1;
                continue;
            };
            for (time, text_end) in &measured.times {
                times.push(*time);
                if *time > slowest.time {
                    let before = &position.sql[..position.span.start];
                    slowest = Slowest {
                        time: *time,
                        text: format!("{before}{}", &position.sql[*text_end..]),
                    };
                }
            }
            rows.entry(position.kind).or_default().add(&measured);
            if position.in_worded_call {
                worded_calls.0 += 1;
                worded_calls.1 += usize::from(measured.offered);
            }
            if measured.columns == Columns::NotAllKnown {
                not_all_known.add_all(&measured);
            }
            if let Some(place) = position.table_place {
                tables.entry(place).or_default().add(&measured);
            }
            if let Some(key) = measured.miss {
                *misses.entry(key).or_default() += 1;
            }
        }
        if let Some(back) = left_out.and_then(|name| project.uses.get(name)) {
            project.usage.add_model(back);
        }
        print_rows(way, &rows, &tables, &misses);
        print_not_all_known(&not_all_known);
        println!(
            "  column inside a call with its own from, for, in, using, separator or order: {} positions, offered {} ({})",
            worded_calls.0,
            worded_calls.1,
            share(worded_calls.1, worded_calls.0),
        );
        print_times(&times, &slowest);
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
    let mut uses = BTreeMap::new();
    for node in snapshot.enabled_nodes() {
        match node.kind {
            NodeKind::Model => {
                models.push(describe_model(indexed, node, ModelKind::Model));
                if let Some(model_use) = describe_use(indexed, node, folder) {
                    uses.insert(node.name.clone(), model_use);
                }
            }
            NodeKind::Seed => {
                models.push(describe_model(indexed, node, ModelKind::Seed))
            }
            NodeKind::Snapshot => {
                models.push(describe_model(indexed, node, ModelKind::Snapshot))
            }
            NodeKind::Source => sources.push(describe_source(indexed, node)),
        }
    }
    let all: Vec<ModelUse> = uses.values().cloned().collect();
    Project {
        indexed,
        models,
        sources,
        usage: gather_usage_counts(&all),
        uses,
        injected: gather_injected_models(indexed),
    }
}

fn describe_model(
    indexed: &IndexedProject,
    node: &ProjectNode,
    kind: ModelKind,
) -> ModelInfo {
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
        kind,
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

/// Facts of the whole model's query that say how a position is written.
#[derive(Default)]
struct QueryFacts {
    /// Each select's extent and where its FROM starts.
    selects: Vec<(TextSpan, Option<usize>)>,
    /// The table name of each CTE whose select reads one table and joins nothing.
    one_table: HashSet<TextSpan>,
    cte_names: HashSet<TextSpan>,
}

impl QueryFacts {
    fn find_from_after(&self, span: TextSpan) -> FromAfter {
        let after = self.selects.iter().any(|(extent, from)| {
            extent.contains(span) && from.is_some_and(|from| from > span.start)
        });
        match after {
            true => FromAfter::Yes,
            false => FromAfter::No,
        }
    }
}

fn gather_query_facts(query: &Query, text: &SqlText) -> QueryFacts {
    struct Gatherer<'t> {
        text: &'t SqlText,
        facts: QueryFacts,
    }
    impl Visitor for Gatherer<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
            for cte in query.with.iter().flat_map(|with| &with.cte_tables) {
                if let Some(name) = locate_span(self.text, cte.alias.name.span) {
                    self.facts.cte_names.insert(name);
                }
                if let SetExpr::Select(select) = cte.query.body.as_ref()
                    && let [only] = select.from.as_slice()
                    && only.joins.is_empty()
                    && let TableFactor::Table { name, .. } = &only.relation
                    && let Some(at) = locate_span(self.text, name.span())
                {
                    self.facts.one_table.insert(at);
                }
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
            if let Some(extent) = locate_span(self.text, select.span()) {
                let from = select
                    .from
                    .first()
                    .and_then(|table| locate_span(self.text, table.span()))
                    .map(|span| span.start);
                self.facts.selects.push((extent, from));
            }
            ControlFlow::Continue(())
        }
    }
    let mut gatherer = Gatherer {
        text,
        facts: QueryFacts::default(),
    };
    let _ = query.visit(&mut gatherer);
    gatherer.facts
}

/// The words a call's own syntax may hold.
const CALL_WORDS: &[&str] = &["from", "for", "in", "using", "separator", "order"];

/// Whether `span` sits in parentheses opened right after a name (a call) whose text
/// holds one of `CALL_WORDS` outside nested parentheses.
fn is_in_worded_call(sql: &str, span: TextSpan) -> bool {
    let bytes = sql.as_bytes();
    let mut depth = 0usize;
    let mut open = None;
    for at in (0..span.start).rev().take(4000) {
        match bytes[at] {
            b')' => depth += 1,
            b'(' if depth > 0 => depth -= 1,
            b'(' => {
                open = Some(at);
                break;
            }
            _ => {}
        }
    }
    let Some(open) = open else {
        return false;
    };
    let name = read_previous_word(sql, open);
    if name.is_empty()
        || matches!(
            name.as_str(),
            "in" | "from" | "join" | "as" | "exists" | "over"
        )
    {
        return false;
    }
    let mut depth = 0usize;
    let mut inside = String::new();
    for &byte in &bytes[open + 1..] {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            _ if depth == 0 => inside.push(byte as char),
            _ => {}
        }
    }
    let inside = inside.to_lowercase();
    inside
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .any(|word| CALL_WORDS.contains(&word))
}

/// The last word before `at`, lowercased.
fn read_previous_word(sql: &str, at: usize) -> String {
    let before = sql[..at].trim_end();
    let start = before
        .rfind(|character: char| !(character.is_alphanumeric() || character == '_'))
        .map_or(0, |found| found + 1);
    before[start..].to_lowercase()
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
    let facts = gather_query_facts(query, &parsed.text);
    let snapshot = &indexed.snapshot;
    variant
        .lineage
        .symbols
        .iter()
        .filter_map(|symbol| {
            let span = locate_span(&parsed.text, symbol.at)?;
            let after_join = read_previous_word(sql, span.start) == "join";
            let (kind, typed_name, wanted, table_place) = match symbol.kind {
                SymbolKind::Relation if facts.cte_names.contains(&span) => return None,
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
                    let place = match facts.one_table.contains(&span) {
                        true => TablePlace::ModelInOneTableCte,
                        false => TablePlace::ModelDirect,
                    };
                    (
                        NameKind::Table,
                        named.name.clone(),
                        Wanted::Relation(key),
                        Some(place),
                    )
                }
                SymbolKind::Cte => {
                    let place = match after_join {
                        true => TablePlace::CteAfterJoin,
                        false => TablePlace::CteAfterFrom,
                    };
                    let name = symbol.name.clone();
                    (
                        NameKind::Table,
                        name.clone(),
                        Wanted::Cte(name),
                        Some(place),
                    )
                }
                SymbolKind::Column => {
                    let name = symbol.name.clone();
                    (NameKind::Column, name.clone(), Wanted::Column(name), None)
                }
                _ => return None,
            };
            Some(Position {
                node,
                sql,
                span,
                kind,
                typed_name,
                wanted,
                from_after: facts.find_from_after(span),
                table_place,
                in_worded_call: kind == NameKind::Column
                    && is_in_worded_call(sql, span),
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
        unread_models: &[],
        sources: &project.sources,
        macros: &[],
        variables: &[],
        usage: &project.usage,
        functions: &NoFunctions,
        injected_models: &project.injected,
    };
    let before = &position.sql[..position.span.start];
    let after_start = match way {
        Way::Forward => position.sql.len(),
        Way::InPlace => position.span.end,
    };
    let after = &position.sql[after_start..];
    let name: Vec<char> = position.typed_name.chars().collect();
    let mut measured = Measured {
        columns: Columns::Known,
        offered: false,
        ranks: [None; TYPED_STEPS],
        typed_until_five: None,
        miss: None,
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
        measured.times.push((started.elapsed(), after_start));
        let rank = find_rank(&list.items, &typed, &position.wanted, &world);
        measured.ranks[typed_count] = Some(rank);
        if typed_count > 0 {
            continue;
        }
        measured.offered = rank.is_some();
        if position.kind == NameKind::Table {
            measured.typed_until_five =
                (0..=MAX_TYPED.min(name.len())).find(|&count| {
                    let prefix: String = name[..count].iter().collect();
                    find_rank(&list.items, &prefix, &position.wanted, &world)
                        .is_some_and(|rank| rank < 5)
                });
        }
        let Cursor::Sql(cursor) = &cursor else {
            continue;
        };
        if position.kind == NameKind::Column {
            measured.columns = decide_columns(cursor, position, way, rank.is_some());
        }
        if rank.is_none() {
            if measured.columns == Columns::Known {
                measured.miss = Some((
                    cursor.parse,
                    cursor.visible.clause,
                    cursor.visible.slot,
                    describe_shape(before, &position.typed_name),
                ));
            }
            if details.is_open() {
                write_case(details, position, way, &list);
            }
        }
    }
    measured
}

fn find_rank(
    items: &[Candidate],
    typed: &str,
    wanted: &Wanted,
    world: &World,
) -> Option<usize> {
    items
        .iter()
        .filter(|item| starts_with_typed(item, typed))
        .position(|item| is_wanted(item, wanted, world))
}

/// Whether the columns the name could be among are all known: no FROM yet (forward),
/// an input with columns nobody declared, or all known.
fn decide_columns(
    cursor: &SqlCursor,
    position: &Position,
    way: Way,
    offered: bool,
) -> Columns {
    let visible = &cursor.visible;
    if way == Way::Forward && position.from_after == FromAfter::Yes && !offered {
        return Columns::NoFromYet;
    }
    let partly = |input: &s2_lineage::VisibleInput| {
        input.completeness == Completeness::Open || input.columns.is_empty()
    };
    let not_all = match &visible.qualified {
        Some(input) => partly(input),
        None => visible
            .inputs
            .iter()
            .chain(&visible.outer_inputs)
            .any(partly),
    };
    match not_all {
        true => Columns::NotAllKnown,
        false => Columns::Known,
    }
}

/// Read from the text before the name: a qualifier, brackets or a `case` still open
/// since the select began, or the name given as an alias earlier in that select.
fn describe_shape(before: &str, name: &str) -> Shape {
    if before.ends_with('.') {
        return Shape::BehindQualifier;
    }
    let lower = before.to_lowercase();
    let select = lower.rfind("select").unwrap_or(0);
    let since = &lower[select..];
    let opened = since.matches('(').count() > since.matches(')').count()
        || since.matches("case").count() > since.matches("end").count();
    if opened {
        return Shape::InsideOpenBrackets;
    }
    match since.contains(&format!(" as {}", name.to_lowercase())) {
        true => Shape::AliasOfTheSelectList,
        false => Shape::Plain,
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
        (Wanted::Column(name), Subject::SelectAlias { name: alias }) => {
            alias.eq_ignore_ascii_case(name)
        }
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

fn print_ranks(row: &Row) {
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

fn describe_typed_until_five(row: &Row) -> String {
    let show = |count: usize| match count > MAX_TYPED {
        true => format!("over {MAX_TYPED}"),
        false => count.to_string(),
    };
    format!(
        "characters until in the first 5: median {}, 90th percentile {}",
        show(find_percentile(&row.typed_until_five, 50)),
        show(find_percentile(&row.typed_until_five, 90)),
    )
}

fn print_rows(
    way: Way,
    rows: &BTreeMap<NameKind, Row>,
    tables: &BTreeMap<TablePlace, Row>,
    misses: &BTreeMap<MissKey, usize>,
) {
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
        print_ranks(row);
    }
    for (place, row) in tables {
        let label = match place {
            TablePlace::ModelInOneTableCte => {
                "model or source, the only table of a CTE"
            }
            TablePlace::CteAfterFrom => "CTE after from",
            TablePlace::CteAfterJoin => "CTE after join",
            TablePlace::ModelDirect => "model or source in a larger query",
        };
        println!(
            "  table, {label}: {} positions, offered {} ({}); {}",
            row.positions,
            row.offered_known,
            share(row.offered_known, row.known),
            describe_typed_until_five(row),
        );
        print_ranks(row);
    }
    if !misses.is_empty() {
        println!("  columns known but not offered, by what the cursor code saw:");
        let mut sorted: Vec<(&MissKey, &usize)> = misses.iter().collect();
        sorted.sort_by(|left, right| right.1.cmp(left.1));
        for ((step, clause, slot, shape), count) in sorted {
            println!("    {count:>6}  {step:?}, {clause:?}, {slot:?}, {shape:?}");
        }
    }
}

fn print_not_all_known(row: &Row) {
    println!(
        "  column, an input not all known: {} positions, offered {} ({})",
        row.positions,
        row.offered,
        share(row.offered, row.positions),
    );
    for typed in 0..TYPED_STEPS {
        println!(
            "    {typed} typed: {} positions; first 5 {}",
            row.measured[typed],
            share(row.top[typed][1], row.measured[typed]),
        );
    }
}

fn print_times(times: &[Duration], slowest: &Slowest) {
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    let tokens = s2_sql::locate_tokens(&slowest.text).map_or(0, |tokens| {
        tokens
            .iter()
            .filter(|located| {
                !matches!(
                    located.token,
                    s2_sql::sqlparser::tokenizer::Token::Whitespace(_)
                )
            })
            .count()
    });
    println!(
        "  time per request (cursor and list): p50 {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, slowest {:.2} ms ({tokens} tokens in its text)",
        ms(find_percentile(times, 50)),
        ms(find_percentile(times, 95)),
        ms(find_percentile(times, 99)),
        ms(slowest.time),
    );
}
