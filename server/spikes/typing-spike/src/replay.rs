//! `replay`: name positions of real models, replayed as if typed, through the marker
//! procedure; is the original name among what would be offered there?

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::ControlFlow;
use std::path::Path;
use std::time::{Duration, Instant};

use s2_catalog::{RelationKey, SchemaLookup};
use s2_graph::IndexedProject;
use s2_lineage::{InjectedModel, Symbol, SymbolKind, SymbolTarget};
use s2_project::{ProjectNode, RenderVariant};
use s2_sql::sqlparser::ast::{Query, Select, Spanned, Visit, Visitor};
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{SqlText, TextSpan, find_model_query, locate_span, locate_tokens};

use crate::load::{
    fold_key, gather_injected_models, gather_known_relations, gather_models,
    prepare_context, trace_safely,
};
use crate::marker::{
    MarkerOutcome, MarkerStep, Remainder, ScannedScope, parse_with_cursor_marker,
};
use crate::stats::{
    DetailsFile, SeededRandom, describe_times, find_percentile,
    prepare_context as prepare_sql_context, split_fair_shares,
};
use crate::visible::{KnownColumns, VisibleInput, gather_visible_names};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PositionKind {
    Relation,
    CteUse,
    QualifiedColumn,
    BareColumn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Clause {
    SelectList,
    JoinCondition,
    Where,
    GroupBy,
    OrderBy,
    Other,
    From,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Way {
    Forward,
    InPlace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Offer {
    Offered,
    NotOffered,
    ColumnsNotKnown,
    NoFromYet,
    Never,
}

/// Whether the select around a select-list position has its FROM after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FromClause {
    Before,
    After,
}

struct Position<'p> {
    node: &'p ProjectNode,
    sql: &'p str,
    symbol: &'p Symbol,
    span: TextSpan,
    kind: PositionKind,
    clause: Clause,
    qualifier: Vec<String>,
    from_clause: FromClause,
}

#[derive(Default)]
struct Row {
    steps: BTreeMap<MarkerStep, usize>,
    offers: BTreeMap<Offer, usize>,
    candidates: Vec<usize>,
}

pub struct ReplayOptions<'a> {
    pub positions: usize,
    pub seed: u64,
    pub details: Option<&'a Path>,
}

struct Project<'p> {
    indexed: &'p IndexedProject,
    injected: Vec<InjectedModel>,
    relations: HashSet<RelationKey>,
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

    let project = Project {
        indexed,
        injected: gather_injected_models(indexed),
        relations: gather_known_relations(indexed),
    };
    println!(
        "replay: {} models, {} eligible positions, {} sampled (seed {}), {} known relations",
        models.len(),
        available.iter().sum::<usize>(),
        sampled.len(),
        options.seed,
        project.relations.len()
    );
    let mut panics = 0;
    for way in [Way::Forward, Way::InPlace] {
        let mut rows: BTreeMap<(PositionKind, Option<Clause>), Row> = BTreeMap::new();
        let mut times = Vec::new();
        for position in &sampled {
            let started = Instant::now();
            let replayed =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    replay_position(&project, position, way)
                }));
            times.push(started.elapsed());
            let (step, offer, candidates) = replayed.unwrap_or_else(|_| {
                panics += 1;
                (MarkerStep::Never, Offer::Never, Vec::new())
            });
            if matches!(offer, Offer::NotOffered | Offer::Never) && details.is_open() {
                write_case(&mut details, position, way, step, offer, &candidates);
            }
            for key in [
                (position.kind, None),
                (position.kind, Some(position.clause)),
            ] {
                let row = rows.entry(key).or_default();
                *row.steps.entry(step).or_default() += 1;
                *row.offers.entry(offer).or_default() += 1;
                if matches!(
                    step,
                    MarkerStep::AtOnce | MarkerStep::AfterCut | MarkerStep::TokenScan
                ) {
                    row.candidates.push(candidates.len());
                }
            }
        }
        print_rows(way, &rows, &times);
    }
    println!("panics caught: {panics}");
    Ok(())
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
    let tokens: Vec<(Token, TextSpan)> = locate_tokens(sql)
        .unwrap_or_default()
        .into_iter()
        .filter(|located| !matches!(located.token, Token::Whitespace(_)))
        .map(|located| (located.token, located.span))
        .collect();

    let mut positions = Vec::new();
    for symbol in &variant.lineage.symbols {
        let Some(span) = locate_span(&parsed.text, symbol.at) else {
            continue;
        };
        let kind = match symbol.kind {
            SymbolKind::Relation if facts.cte_names.contains(&span) => continue,
            SymbolKind::Relation => PositionKind::Relation,
            SymbolKind::Cte => PositionKind::CteUse,
            SymbolKind::Column => PositionKind::BareColumn,
            _ => continue,
        };
        let qualifier = match kind {
            PositionKind::BareColumn => read_qualifier(&tokens, span.start),
            _ => Vec::new(),
        };
        let kind = match qualifier.is_empty() {
            true => kind,
            false => PositionKind::QualifiedColumn,
        };
        let clause = match kind {
            PositionKind::Relation | PositionKind::CteUse => Clause::From,
            _ => facts.classify(span),
        };
        positions.push(Position {
            node,
            sql,
            symbol,
            span,
            kind,
            clause,
            qualifier,
            from_clause: facts.find_from_clause(span),
        });
    }
    positions
}

fn read_qualifier(tokens: &[(Token, TextSpan)], start: usize) -> Vec<String> {
    let mut position = tokens.partition_point(|(_, span)| span.start < start);
    let mut parts = Vec::new();
    while position >= 2
        && tokens[position - 1].0 == Token::Period
        && let Token::Word(word) = &tokens[position - 2].0
    {
        parts.insert(0, word.value.clone());
        position -= 2;
    }
    parts
}

#[derive(Default)]
struct QueryFacts {
    clauses: Vec<(TextSpan, Clause)>,
    /// Each select's extent and where its FROM starts.
    selects: Vec<(TextSpan, Option<usize>)>,
    cte_names: Vec<TextSpan>,
}

impl QueryFacts {
    fn classify(&self, span: TextSpan) -> Clause {
        self.clauses
            .iter()
            .filter(|(range, _)| range.contains(span))
            .min_by_key(|(range, _)| range.len())
            .map_or(Clause::Other, |(_, clause)| *clause)
    }

    fn find_from_clause(&self, span: TextSpan) -> FromClause {
        let innermost = self
            .selects
            .iter()
            .filter(|(extent, _)| extent.contains(span))
            .min_by_key(|(extent, _)| extent.len());
        match innermost {
            Some((_, Some(from_start))) if *from_start < span.start => {
                FromClause::Before
            }
            Some(_) => FromClause::After,
            None => FromClause::Before,
        }
    }
}

fn gather_query_facts(query: &Query, text: &SqlText) -> QueryFacts {
    struct Gatherer<'t> {
        text: &'t SqlText,
        facts: QueryFacts,
    }
    impl Gatherer<'_> {
        fn add(&mut self, span: s2_sql::sqlparser::tokenizer::Span, clause: Clause) {
            if let Some(range) = locate_span(self.text, span) {
                self.facts.clauses.push((range, clause));
            }
        }
    }
    impl Visitor for Gatherer<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
            if let Some(order_by) = &query.order_by {
                self.add(order_by.span(), Clause::OrderBy);
            }
            for cte in query.with.iter().flat_map(|with| &with.cte_tables) {
                if let Some(name) = locate_span(self.text, cte.alias.name.span) {
                    self.facts.cte_names.push(name);
                }
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
            for item in &select.projection {
                self.add(item.span(), Clause::SelectList);
            }
            for table in &select.from {
                for join in &table.joins {
                    let relation_end = join.relation.span().end;
                    let join_end = join.span().end;
                    let condition =
                        s2_sql::sqlparser::tokenizer::Span::new(relation_end, join_end);
                    self.add(condition, Clause::JoinCondition);
                }
            }
            if let Some(selection) = &select.selection {
                self.add(selection.span(), Clause::Where);
            }
            self.add(select.group_by.span(), Clause::GroupBy);
            if let Some(extent) = locate_span(self.text, select.span()) {
                let from_start = select
                    .from
                    .first()
                    .and_then(|table| locate_span(self.text, table.span()))
                    .map(|span| span.start);
                self.facts.selects.push((extent, from_start));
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

/// The step that succeeded, whether the name is offered, and the candidates.
fn replay_position(
    project: &Project,
    position: &Position,
    way: Way,
) -> (MarkerStep, Offer, Vec<String>) {
    let before = &position.sql[..position.span.start];
    let remainder = match way {
        Way::Forward => Remainder::Absent,
        Way::InPlace => Remainder::Present(&position.sql[position.span.end..]),
    };
    let outcome = parse_with_cursor_marker(before, remainder);
    let step = outcome.step();
    let inputs_and_ctes = match &outcome {
        MarkerOutcome::Parsed { statement, .. } => {
            let context =
                prepare_context(project.indexed, position.node, &project.injected);
            let traced = find_model_query(&statement.parsed).and_then(|query| {
                trace_safely(query, &statement.parsed.text, &context)
            });
            traced.map(|lineage| {
                let visible =
                    gather_visible_names(statement, &lineage, &project.indexed.catalog);
                (visible.inputs, visible.ctes)
            })
        }
        MarkerOutcome::Scanned(scope) => Some(prepare_scanned_inputs(project, scope)),
        MarkerOutcome::Never => None,
    };
    let Some((inputs, ctes)) = inputs_and_ctes else {
        return (step, Offer::Never, Vec::new());
    };
    let no_from_yet = way == Way::Forward
        && position.clause == Clause::SelectList
        && position.from_clause == FromClause::After;
    let (offer, candidates) = match position.kind {
        PositionKind::Relation | PositionKind::CteUse => {
            decide_relation_offer(project, position, &ctes)
        }
        PositionKind::QualifiedColumn => {
            let input = find_qualified_input(&inputs, &position.qualifier);
            let columns = input.map_or(&KnownColumns::Unknown, |input| &input.columns);
            let offer = match input {
                Some(_) => decide_column_offer(&position.symbol.name, [columns]),
                None => Offer::NotOffered,
            };
            (offer, columns.listed().to_vec())
        }
        PositionKind::BareColumn => {
            let offer = decide_column_offer(
                &position.symbol.name,
                inputs.iter().map(|input| &input.columns),
            );
            let names: BTreeSet<String> = inputs
                .iter()
                .flat_map(|input| input.columns.listed())
                .map(|name| name.to_lowercase())
                .collect();
            (offer, names.into_iter().collect())
        }
    };
    let offer = match (no_from_yet, position.kind) {
        (true, PositionKind::QualifiedColumn | PositionKind::BareColumn)
            if offer != Offer::Offered =>
        {
            Offer::NoFromYet
        }
        _ => offer,
    };
    (step, offer, candidates)
}

fn decide_relation_offer(
    project: &Project,
    position: &Position,
    ctes: &[String],
) -> (Offer, Vec<String>) {
    let mut candidates: Vec<String> =
        ctes.iter().map(|name| name.to_lowercase()).collect();
    let relation_count = project.relations.len();
    let offered = match position.kind {
        PositionKind::CteUse => ctes
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&position.symbol.name)),
        _ => position.symbol.targets.iter().any(|target| match target {
            SymbolTarget::Relation(key) => project.relations.contains(&fold_key(key)),
            _ => false,
        }),
    };
    // Relation names stand in by count only: the list is the same at every position.
    candidates.extend((0..relation_count).map(|_| String::new()));
    let offer = match offered {
        true => Offer::Offered,
        false => Offer::NotOffered,
    };
    (offer, candidates)
}

fn find_qualified_input<'v>(
    inputs: &'v [VisibleInput],
    qualifier: &[String],
) -> Option<&'v VisibleInput> {
    inputs.iter().find(|input| match qualifier {
        [alias] => input.name.eq_ignore_ascii_case(alias),
        [database, table] => input.relation.as_ref().is_some_and(|key| {
            key.database.eq_ignore_ascii_case(database)
                && key.table.eq_ignore_ascii_case(table)
        }),
        _ => false,
    })
}

fn decide_column_offer<'c>(
    name: &str,
    columns: impl IntoIterator<Item = &'c KnownColumns>,
) -> Offer {
    let mut all_closed = true;
    for known in columns {
        if known
            .listed()
            .iter()
            .any(|listed| listed.eq_ignore_ascii_case(name))
        {
            return Offer::Offered;
        }
        all_closed &= known.is_closed();
    }
    match all_closed {
        true => Offer::NotOffered,
        false => Offer::ColumnsNotKnown,
    }
}

fn prepare_scanned_inputs(
    project: &Project,
    scope: &ScannedScope,
) -> (Vec<VisibleInput>, Vec<String>) {
    let default_database = &project.indexed.snapshot.default_database.0;
    let inputs = scope
        .tables
        .iter()
        .map(|table| {
            let is_cte = matches!(table.name.as_slice(), [single] if scope.ctes.iter().any(|cte| cte.eq_ignore_ascii_case(single)));
            let relation = match (is_cte, table.name.as_slice()) {
                (false, [single]) => Some(RelationKey::new(default_database, single)),
                (false, [database, single]) => Some(RelationKey::new(database, single)),
                _ => None,
            };
            let columns = match relation.as_ref().and_then(|key| project.indexed.catalog.find_relation(key)) {
                Some((_, schema)) => {
                    let names = schema.columns.iter().map(|column| column.name.clone()).collect();
                    match schema.completeness {
                        s2_catalog::Completeness::Closed => KnownColumns::Closed(names),
                        s2_catalog::Completeness::Open => KnownColumns::Open(names),
                    }
                }
                None => KnownColumns::Unknown,
            };
            let name = table
                .alias
                .clone()
                .or_else(|| table.name.last().cloned())
                .unwrap_or_default();
            VisibleInput { name, relation, columns }
        })
        .collect();
    (inputs, scope.ctes.clone())
}

fn write_case(
    details: &mut DetailsFile,
    position: &Position,
    way: Way,
    step: MarkerStep,
    offer: Offer,
    candidates: &[String],
) {
    let shown: Vec<&str> = candidates
        .iter()
        .filter(|name| !name.is_empty())
        .take(30)
        .map(String::as_str)
        .collect();
    details.write_line(&format!(
        "{way:?} {offer:?} {step:?} {:?} {:?} model={} name={}{} candidates({})=[{}]\n    {}",
        position.kind,
        position.clause,
        position.node.id.0,
        match position.qualifier.is_empty() {
            true => String::new(),
            false => format!("{}.", position.qualifier.join(".")),
        },
        position.symbol.name,
        candidates.len(),
        shown.join(", "),
        prepare_sql_context(position.sql, position.span.start, position.span.end, 160),
    ));
}

fn describe_row_label(kind: PositionKind, clause: Option<Clause>) -> String {
    let kind = match kind {
        PositionKind::Relation => "relation",
        PositionKind::CteUse => "cte use",
        PositionKind::QualifiedColumn => "qualified column",
        PositionKind::BareColumn => "bare column",
    };
    match clause {
        None => kind.to_string(),
        Some(clause) => format!(
            "  {}",
            match clause {
                Clause::SelectList => "select list",
                Clause::JoinCondition => "join condition",
                Clause::Where => "where",
                Clause::GroupBy => "group by",
                Clause::OrderBy => "order by",
                Clause::Other => "other",
                Clause::From => "from",
            }
        ),
    }
}

fn print_rows(
    way: Way,
    rows: &BTreeMap<(PositionKind, Option<Clause>), Row>,
    times: &[Duration],
) {
    let title = match way {
        Way::Forward => "forward (text up to the cursor only)",
        Way::InPlace => "in place (the name removed, the rest kept)",
    };
    println!("\n{title}");
    println!(
        "  {:<20} {:>6} {:>7} {:>6} {:>6} {:>6} | {:>7} {:>7} {:>8} {:>7} | {:>8} {:>8}",
        "position",
        "n",
        "at_once",
        "cut",
        "scan",
        "never",
        "offered",
        "not",
        "cols_unk",
        "no_from",
        "cand_p50",
        "cand_p95"
    );
    for ((kind, clause), row) in rows {
        if matches!(clause, Some(Clause::From)) {
            continue;
        }
        let step = |step: MarkerStep| row.steps.get(&step).copied().unwrap_or_default();
        let offer = |offer: Offer| row.offers.get(&offer).copied().unwrap_or_default();
        println!(
            "  {:<20} {:>6} {:>7} {:>6} {:>6} {:>6} | {:>7} {:>7} {:>8} {:>7} | {:>8} {:>8}",
            describe_row_label(*kind, *clause),
            row.steps.values().sum::<usize>(),
            step(MarkerStep::AtOnce),
            step(MarkerStep::AfterCut),
            step(MarkerStep::TokenScan),
            step(MarkerStep::Never),
            offer(Offer::Offered),
            offer(Offer::NotOffered),
            offer(Offer::ColumnsNotKnown),
            offer(Offer::NoFromYet),
            find_percentile(&row.candidates, 50),
            find_percentile(&row.candidates, 95),
        );
    }
    println!(
        "  time per position (marker, trace, candidates): {}",
        describe_times(times)
    );
}
