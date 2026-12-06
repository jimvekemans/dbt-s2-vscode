//! The chunk rules: whether a chunked rebuild returns what one build would.
//!
//! Every chunk runs the same SQL, each tagged chunk filter keeping "its part" of the
//! input it reads. The union of the chunks equals one build only when rows that meet
//! in a join, a group or a window always sit in the same chunk, and no row comes back
//! from several chunks. Each part of the query evaluates to whether its rows are all
//! computed by every chunk (`Whole`), each by exactly one chunk (`Chunked`, with the
//! columns whose value decides that chunk), or cannot be told (`Unknown`).

use std::collections::{BTreeSet, HashSet, VecDeque};

use s2_graph::NodeLineage;
use s2_lineage::{
    Block, BlockId, BlockOutput, ColumnRef, Condition, GroupKey, Grouping, InputSource,
    JoinKind, NullHandling, OutputSource, QueryLineage, QueryShape, SelectBlock,
    SetKind, SetOperationBlock,
};
use s2_project::{Materialization, ProjectNode, ProjectSnapshot, RenderVariant};
use s2_sql::sqlparser::tokenizer::{Location, Span, Token, Whitespace};
use s2_sql::{LocatedToken, SqlText, TextSpan, locate_span};

use crate::messages;
use crate::plan::NotCheckedKind;
use crate::{Finding, Place, RelatedPlace, Rule};

/// A tagged predicate that is the WHERE condition of one input.
#[derive(Debug, Clone)]
pub(crate) struct ChunkFilter {
    pub block: BlockId,
    pub input: usize,
    pub column: String,
    pub at: Span,
}

#[derive(Debug, Clone)]
pub(crate) struct ChunkFinding {
    pub rule: Rule,
    pub message: String,
    /// `None`: the model as a whole.
    pub at: Option<Span>,
    pub related: Vec<(Span, String)>,
}

#[derive(Debug, Clone)]
pub(crate) struct Note {
    pub kind: NotCheckedKind,
    pub at: Span,
}

/// A column of one input of a select whose value decides the chunk of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    input: usize,
    column: String,
    /// The chunk filters it comes from.
    filters: Vec<usize>,
}

/// A column of a part's result whose value decides the chunk of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutKey {
    pub name: String,
    /// `None` after a star, where positions are not known.
    pub position: Option<usize>,
    filters: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rows {
    Whole,
    Chunked(Vec<Key>),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlockState {
    Whole,
    Chunked(Vec<OutKey>),
    Unknown,
}

#[derive(Debug, Clone)]
pub(crate) struct ChunkAnalysis {
    pub variant: RenderVariant,
    pub findings: Vec<ChunkFinding>,
    pub filters: Vec<ChunkFilter>,
    pub notes: Vec<Note>,
    pub joins: usize,
    pub groupings: usize,
    pub windows: usize,
    /// Read by the tests: what the result is keyed on.
    #[cfg_attr(not(test), expect(dead_code))]
    pub root: BlockState,
}

impl ChunkAnalysis {
    /// The output names the result is keyed on; `None` when it is not chunked.
    #[cfg(test)]
    pub fn result_keys(&self) -> Option<Vec<String>> {
        let BlockState::Chunked(keys) = &self.root else {
            return None;
        };
        let mut names: Vec<String> = Vec::new();
        for key in keys {
            if !names.contains(&key.name) {
                names.push(key.name.clone());
            }
        }
        Some(names)
    }
}

/// The render a chunked rebuild runs: the first build.
pub(crate) fn find_first_build(node: &ProjectNode) -> Option<RenderVariant> {
    match node.config.materialization {
        Materialization::Incremental => {
            [RenderVariant::FullRefresh, RenderVariant::Normal]
                .into_iter()
                .find(|variant| node.find_render(*variant).is_some())
        }
        Materialization::Table => Some(RenderVariant::Normal),
        _ => None,
    }
}

pub(crate) fn is_rebuilt_in_chunks(node: &ProjectNode) -> bool {
    matches!(
        node.config.materialization,
        Materialization::Table | Materialization::Incremental
    ) && node.config.chunks.is_some_and(|chunks| chunks > 1)
}

/// The first-build SQL has a chunk tag.
/// What every chunk filter comment starts with.
const CHUNK_TAG: &str = "dbt_chunk:";

pub(crate) fn has_chunk_tags(sql: &str) -> bool {
    sql.contains(CHUNK_TAG)
        && TokenDepths::of(sql).is_some_and(|depths| !locate_tags(&depths).is_empty())
}

/// `None` unless the model is rebuilt in chunks and its first build has chunk tags.
pub(crate) fn analyze_node(
    node: &ProjectNode,
    lineage: &NodeLineage,
) -> Option<ChunkAnalysis> {
    if !is_rebuilt_in_chunks(node) {
        return None;
    }
    let variant = find_first_build(node)?;
    let render = node.find_render(variant)?;
    let traced = lineage
        .variants
        .iter()
        .find(|traced| traced.variant == variant)?;
    let chunks = node.config.chunks.unwrap_or(1);
    analyze_query(&render.sql, &traced.lineage, variant, chunks, &node.name)
}

pub(crate) fn analyze_query(
    sql: &str,
    lineage: &QueryLineage,
    variant: RenderVariant,
    chunks: i64,
    model: &str,
) -> Option<ChunkAnalysis> {
    let depths = TokenDepths::of(sql)?;
    let tags = locate_tags(&depths);
    if tags.is_empty() {
        return None;
    }
    let text = SqlText::new(sql);
    let shape = &lineage.shape;
    let mut walker = Walker {
        shape,
        chunks,
        states: vec![None; shape.blocks.len()],
        filters: Vec::new(),
        unknown_selects: HashSet::new(),
        findings: Vec::new(),
        notes: Vec::new(),
        joins: 0,
        groupings: 0,
        windows: 0,
        saw_unknown: false,
        unresolved: lineage
            .column_lookups
            .iter()
            .map(|lookup| lookup.at)
            .collect(),
    };
    let mut not_followed = false;
    for tag in &tags {
        match follow_tag(tag, shape, &text, &depths) {
            Followed::Filter(filter) => walker.filters.push(filter),
            Followed::Not { kind, block, at } => {
                not_followed = true;
                walker.notes.push(Note { kind, at });
                if let Some(block) = block {
                    walker.unknown_selects.insert(block);
                }
            }
        }
    }
    let root = walker.evaluate(shape.root);
    if root == BlockState::Whole && !not_followed && !walker.saw_unknown {
        walker.findings.push(ChunkFinding {
            rule: Rule::ChunkRepeat,
            message: messages::chunk_repeat_model(model, chunks),
            at: None,
            related: Vec::new(),
        });
    }
    walker.findings.sort_by_key(|finding| {
        finding
            .at
            .map(|at| (at.start.line, at.start.column))
            .unwrap_or_default()
    });
    Some(ChunkAnalysis {
        variant,
        findings: walker.findings,
        filters: walker.filters,
        notes: walker.notes,
        joins: walker.joins,
        groupings: walker.groupings,
        windows: walker.windows,
        root,
    })
}

pub(crate) fn check_chunks(
    node: &ProjectNode,
    lineage: &NodeLineage,
    _snapshot: &ProjectSnapshot,
) -> Vec<Finding> {
    match analyze_node(node, lineage) {
        Some(analysis) => describe_chunk_findings(node, &analysis),
        None => Vec::new(),
    }
}

/// The findings of an analysis, as the lint reports them.
pub(crate) fn describe_chunk_findings(
    node: &ProjectNode,
    analysis: &ChunkAnalysis,
) -> Vec<Finding> {
    let variant = analysis.variant;
    analysis
        .findings
        .iter()
        .cloned()
        .map(|finding| Finding {
            rule: finding.rule,
            severity: finding.rule.severity(),
            node: node.id.clone(),
            message: finding.message,
            at: match finding.at {
                Some(span) => Place::Sql {
                    variant,
                    span,
                    relation: None,
                },
                None => Place::Model,
            },
            related: finding
                .related
                .into_iter()
                .map(|(span, message)| RelatedPlace {
                    node: node.id.clone(),
                    place: Place::Sql {
                        variant,
                        span,
                        relation: None,
                    },
                    message,
                })
                .collect(),
        })
        .collect()
}

/// A `/* dbt_chunk: <column> */` comment.
#[derive(Debug, Clone)]
struct Tag {
    at: TextSpan,
    /// The last token before it that is not whitespace, a comment or a `)`.
    before: Option<TextSpan>,
    depth: i64,
}

struct TokenDepths {
    tokens: Vec<LocatedToken>,
    /// Open parentheses before each token.
    depths: Vec<i64>,
}

impl TokenDepths {
    fn of(sql: &str) -> Option<TokenDepths> {
        let tokens = s2_sql::locate_tokens(sql)?;
        let mut depth = 0;
        let mut depths = Vec::with_capacity(tokens.len());
        for located in &tokens {
            depths.push(depth);
            match located.token {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                _ => {}
            }
        }
        Some(TokenDepths { tokens, depths })
    }

    fn position_at(&self, offset: usize) -> Option<usize> {
        let index = self
            .tokens
            .partition_point(|located| located.span.start < offset);
        let found = self.tokens.get(index)?;
        (found.span.start == offset).then_some(index)
    }

    /// The depth outside the parentheses that open right before `offset`.
    fn depth_outside(&self, offset: usize) -> Option<i64> {
        let index = self.position_at(offset)?;
        let mut opening = 0;
        for located in self.tokens[..index].iter().rev() {
            match located.token {
                Token::LParen => opening += 1,
                Token::Whitespace(_) => {}
                _ => break,
            }
        }
        Some(self.depths[index] - opening)
    }
}

fn locate_tags(depths: &TokenDepths) -> Vec<Tag> {
    let mut tags = Vec::new();
    for (index, located) in depths.tokens.iter().enumerate() {
        let Token::Whitespace(Whitespace::MultiLineComment(comment)) = &located.token
        else {
            continue;
        };
        if !comment.trim_start().starts_with("dbt_chunk:") {
            continue;
        }
        let before = depths.tokens[..index]
            .iter()
            .rev()
            .find(|earlier| {
                !matches!(earlier.token, Token::Whitespace(_) | Token::RParen)
            })
            .map(|earlier| earlier.span);
        tags.push(Tag {
            at: located.span,
            before,
            depth: depths.depths[index],
        });
    }
    tags
}

enum Followed {
    Filter(ChunkFilter),
    Not {
        kind: NotCheckedKind,
        block: Option<BlockId>,
        at: Span,
    },
}

/// The WHERE condition that ends right before the tag, at the WHERE's own level.
fn follow_tag(
    tag: &Tag,
    shape: &QueryShape,
    text: &SqlText,
    depths: &TokenDepths,
) -> Followed {
    let tag_at = span_of(text, tag.at);
    let Some(before) = tag.before else {
        return Followed::Not {
            kind: NotCheckedKind::FilterOutsideWhere,
            block: None,
            at: tag_at,
        };
    };
    let contains = |span: Span| {
        locate_span(text, span).is_some_and(|located| {
            located.start <= before.start && before.start < located.end
        })
    };
    let mut best: Option<(usize, BlockId, usize)> = None;
    let mut in_join: Option<BlockId> = None;
    for (index, block) in shape.blocks.iter().enumerate() {
        let Block::Select(select) = block else {
            continue;
        };
        for (position, condition) in select.conditions.iter().enumerate() {
            if !contains(condition.at()) {
                continue;
            }
            let length =
                locate_span(text, condition.at()).map_or(usize::MAX, |span| span.len());
            if best.is_none_or(|(shortest, _, _)| length < shortest) {
                best = Some((length, BlockId(index), position));
            }
        }
        let joined = select
            .joins
            .iter()
            .flat_map(|join| &join.conditions)
            .any(|condition| contains(condition.at()));
        if joined {
            in_join = Some(BlockId(index));
        }
    }
    let Some((_, block, position)) = best else {
        return Followed::Not {
            kind: NotCheckedKind::FilterOutsideWhere,
            block: in_join,
            at: tag_at,
        };
    };
    let Some(Block::Select(select)) = shape.block(block) else {
        unreachable!("the condition came from a select");
    };
    let condition = &select.conditions[position];
    let level = locate_span(text, condition.at())
        .and_then(|located| depths.depth_outside(located.start));
    if level != Some(tag.depth) {
        return Followed::Not {
            kind: NotCheckedKind::FilterOutsideWhere,
            block: Some(block),
            at: condition.at(),
        };
    }
    let Condition::Other { columns, .. } = condition else {
        return Followed::Not {
            kind: NotCheckedKind::FilterOnExpression,
            block: Some(block),
            at: condition.at(),
        };
    };
    let one_column = columns.first().filter(|first| {
        columns
            .iter()
            .all(|column| column.input == first.input && column.column == first.column)
    });
    match one_column {
        Some(column) => Followed::Filter(ChunkFilter {
            block,
            input: column.input,
            column: column.column.clone(),
            at: condition.at(),
        }),
        None => Followed::Not {
            kind: NotCheckedKind::FilterOnExpression,
            block: Some(block),
            at: condition.at(),
        },
    }
}

/// The select item a span lies in: a window's whole `over (…)` with it.
fn find_select_item(select: &SelectBlock, within: Span) -> Span {
    let position = |at: Location| (at.line, at.column);
    select
        .outputs
        .iter()
        .find_map(|output| match output {
            BlockOutput::Column { at, .. }
                if position(at.start) <= position(within.start)
                    && position(within.end) <= position(at.end) =>
            {
                Some(*at)
            }
            _ => None,
        })
        .unwrap_or(within)
}

/// A byte range of the text as a parser span.
pub(crate) fn span_of(text: &SqlText, located: TextSpan) -> Span {
    let start = text.line_column(located.start);
    let end = text.line_column(located.end);
    Span::new(
        Location::new(start.line, start.column),
        Location::new(end.line, end.column),
    )
}

type Column = (usize, String);

/// Equalities between columns of a select's inputs, to walk from one to another.
#[derive(Debug, Clone, Default)]
struct Equalities {
    both_ways: Vec<(Column, Column)>,
    /// From a column of an input a join fills with NULLs to the other side.
    one_way: Vec<(Column, Column)>,
}

fn column_of(reference: &ColumnRef) -> Column {
    (reference.input, reference.column.clone())
}

fn equalities_in(conditions: &[Condition]) -> Vec<(Column, Column)> {
    conditions
        .iter()
        .filter_map(|condition| match condition {
            Condition::Equality { left, right, .. } => {
                Some((column_of(left), column_of(right)))
            }
            Condition::Other { .. } => None,
        })
        .collect()
}

impl Equalities {
    fn add_both_ways(&mut self, pairs: Vec<(Column, Column)>) {
        self.both_ways.extend(pairs);
    }

    fn next_columns(&self, from: &Column, one_way: OneWay) -> Vec<Column> {
        let mut next = Vec::new();
        for (left, right) in &self.both_ways {
            if left == from {
                next.push(right.clone());
            }
            if right == from {
                next.push(left.clone());
            }
        }
        if one_way == OneWay::Followed {
            for (null_filled, other) in &self.one_way {
                if null_filled == from {
                    next.push(other.clone());
                }
            }
        }
        next
    }

    /// Every column `from` reaches.
    fn reach(&self, from: &[Column], one_way: OneWay) -> Vec<Column> {
        let mut seen: Vec<Column> = from.to_vec();
        let mut queue: VecDeque<Column> = from.iter().cloned().collect();
        while let Some(column) = queue.pop_front() {
            for next in self.next_columns(&column, one_way) {
                if !seen.contains(&next) {
                    seen.push(next.clone());
                    queue.push_back(next);
                }
            }
        }
        seen
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OneWay {
    Followed,
    Ignored,
}

fn key_columns(keys: &[Key]) -> Vec<Column> {
    keys.iter()
        .map(|key| (key.input, key.column.clone()))
        .collect()
}

/// A walk from a right key reaches a left key.
fn keys_match(left: &[Key], right: &[Key], equalities: &Equalities) -> bool {
    let left = key_columns(left);
    equalities
        .reach(&key_columns(right), OneWay::Followed)
        .iter()
        .any(|column| left.contains(column))
}

fn merge_keys(mut keys: Vec<Key>, more: &[Key]) -> Vec<Key> {
    for key in more {
        match keys
            .iter_mut()
            .find(|known| known.input == key.input && known.column == key.column)
        {
            Some(known) => {
                for filter in &key.filters {
                    if !known.filters.contains(filter) {
                        known.filters.push(*filter);
                    }
                }
            }
            None => keys.push(key.clone()),
        }
    }
    keys
}

/// Every column equal to a key through inner joins and WHERE is a key too.
fn extend_keys(keys: Vec<Key>, equalities: &Equalities) -> Vec<Key> {
    let mut extended = keys.clone();
    for key in &keys {
        let reached =
            equalities.reach(&[(key.input, key.column.clone())], OneWay::Ignored);
        for (input, column) in reached {
            let known = extended
                .iter()
                .any(|known| known.input == input && known.column == column);
            if !known {
                extended.push(Key {
                    input,
                    column,
                    filters: key.filters.clone(),
                });
            }
        }
    }
    extended
}

/// `k` when all keys share the column name, else `a.k` or `b.x`.
fn name_keys(keys: &[Key], select: &SelectBlock) -> String {
    let columns: BTreeSet<&str> = keys.iter().map(|key| key.column.as_str()).collect();
    if columns.len() == 1 {
        return format!("`{}`", keys[0].column);
    }
    let mut named: Vec<String> = Vec::new();
    for key in keys {
        let name = format!("`{}.{}`", input_name(select, key.input), key.column);
        if !named.contains(&name) {
            named.push(name);
        }
    }
    named.join(" or ")
}

fn name_out_keys(keys: &[OutKey]) -> String {
    let mut names: Vec<String> = Vec::new();
    for key in keys {
        let name = format!("`{}`", key.name);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(" or ")
}

fn input_name(select: &SelectBlock, input: usize) -> &str {
    select
        .inputs
        .get(input)
        .map_or("", |found| found.name.as_str())
}

fn join_word(kind: JoinKind) -> &'static str {
    match kind {
        JoinKind::Left => "LEFT JOIN",
        JoinKind::Right => "RIGHT JOIN",
        JoinKind::Full => "FULL JOIN",
        JoinKind::Inner | JoinKind::Cross => "JOIN",
    }
}

fn condition_columns(condition: &Condition) -> Vec<&ColumnRef> {
    match condition {
        Condition::Equality { left, right, .. } => vec![left, right],
        Condition::Other { columns, .. } => columns.iter().collect(),
    }
}

/// A WHERE condition drops the rows where `input` has no match.
fn rejects_missing(conditions: &[Condition], input: impl Fn(usize) -> bool) -> bool {
    conditions.iter().any(|condition| match condition {
        Condition::Equality { left, right, .. } => {
            input(left.input) || input(right.input)
        }
        Condition::Other {
            columns,
            nulls: NullHandling::Rejects,
            ..
        } => columns.iter().any(|column| input(column.input)),
        Condition::Other { .. } => false,
    })
}

struct Walker<'s> {
    shape: &'s QueryShape,
    chunks: i64,
    states: Vec<Option<BlockState>>,
    filters: Vec<ChunkFilter>,
    /// Selects that hold a tag the checks cannot follow.
    unknown_selects: HashSet<BlockId>,
    findings: Vec<ChunkFinding>,
    notes: Vec<Note>,
    joins: usize,
    groupings: usize,
    windows: usize,
    saw_unknown: bool,
    /// Column references that name nothing, or more than one thing: what reads them
    /// gets no verdict.
    unresolved: Vec<Span>,
}

impl Walker<'_> {
    /// The unresolved names inside `within`: a condition, a GROUP BY, a window.
    fn reads_unresolved(&self, within: Span) -> bool {
        let position = |at: Location| (at.line, at.column);
        self.unresolved.iter().any(|span| {
            position(within.start) <= position(span.start)
                && position(span.end) <= position(within.end)
        })
    }

    fn evaluate(&mut self, id: BlockId) -> BlockState {
        if let Some(Some(state)) = self.states.get(id.0) {
            return state.clone();
        }
        // Guards a cycle: a block is never its own input.
        if let Some(slot) = self.states.get_mut(id.0) {
            *slot = Some(BlockState::Unknown);
        }
        let shape = self.shape;
        let state = match shape.block(id) {
            Some(Block::Select(select)) => self.evaluate_select(id, select),
            Some(Block::SetOperation(operation)) => {
                self.evaluate_set_operation(operation)
            }
            Some(Block::Opaque { at }) => {
                self.add_note(NotCheckedKind::OpaqueQuery, *at);
                BlockState::Unknown
            }
            None => BlockState::Unknown,
        };
        if state == BlockState::Unknown {
            self.saw_unknown = true;
        }
        if let Some(slot) = self.states.get_mut(id.0) {
            *slot = Some(state.clone());
        }
        state
    }

    fn add_note(&mut self, kind: NotCheckedKind, at: Span) {
        self.notes.push(Note { kind, at });
    }

    fn add_finding(
        &mut self,
        rule: Rule,
        message: String,
        at: Span,
        related: Vec<(Span, String)>,
    ) {
        self.findings.push(ChunkFinding {
            rule,
            message,
            at: Some(at),
            related,
        });
    }

    /// One entry per chunk filter behind `keys`, named by the input in `select`.
    fn relate(&self, keys: &[Key], select: &SelectBlock) -> Vec<(Span, String)> {
        let mut seen = Vec::new();
        let mut related = Vec::new();
        for key in keys {
            for filter in &key.filters {
                if seen.contains(filter) {
                    continue;
                }
                seen.push(*filter);
                let at = self.filters[*filter].at;
                related
                    .push((at, messages::filtered_here(input_name(select, key.input))));
            }
        }
        related
    }

    fn evaluate_input(&mut self, select: &SelectBlock, input: usize) -> Rows {
        let block_input = &select.inputs[input];
        match &block_input.source {
            InputSource::Relation(_) => Rows::Whole,
            InputSource::Block(id) => match self.evaluate(*id) {
                BlockState::Whole => Rows::Whole,
                BlockState::Unknown => Rows::Unknown,
                BlockState::Chunked(keys) => Rows::Chunked(
                    keys.into_iter()
                        .map(|key| Key {
                            input,
                            column: key.name.to_lowercase(),
                            filters: key.filters,
                        })
                        .collect(),
                ),
            },
            InputSource::Opaque => {
                self.add_note(NotCheckedKind::TableFunction, block_input.at);
                Rows::Unknown
            }
        }
    }

    /// A chunk filter on rows `rows`; `filter` indexes `self.filters`.
    fn apply_filter(
        &mut self,
        rows: Rows,
        filter: usize,
        select: &SelectBlock,
    ) -> Rows {
        let ChunkFilter {
            input, column, at, ..
        } = self.filters[filter].clone();
        let key = Key {
            input,
            column: column.clone(),
            filters: vec![filter],
        };
        match rows {
            Rows::Unknown => Rows::Unknown,
            Rows::Whole => Rows::Chunked(vec![key]),
            Rows::Chunked(keys) => {
                let known = keys
                    .iter()
                    .any(|known| known.input == input && known.column == column);
                if known {
                    return Rows::Chunked(merge_keys(keys, &[key]));
                }
                if keys.is_empty() {
                    self.add_note(NotCheckedKind::FilterWithoutKey, at);
                    return Rows::Chunked(keys);
                }
                let message = messages::chunk_join_second_filter(
                    &name_keys(&keys, select),
                    input_name(select, keys[0].input),
                    &column,
                );
                let related = self.relate(&keys, select);
                self.add_finding(Rule::ChunkJoin, message, at, related);
                Rows::Chunked(merge_keys(keys, &[key]))
            }
        }
    }

    fn evaluate_select(&mut self, id: BlockId, select: &SelectBlock) -> BlockState {
        let mut inputs: Vec<Rows> = (0..select.inputs.len())
            .map(|input| self.evaluate_input(select, input))
            .collect();
        for subquery in &select.subqueries {
            self.evaluate(subquery.block);
        }
        if inputs.contains(&Rows::Unknown) {
            self.saw_unknown = true;
        }
        if self.unknown_selects.contains(&id) {
            return BlockState::Unknown;
        }
        let null_filled = gather_null_filled(select);
        let filters: Vec<usize> = (0..self.filters.len())
            .filter(|&index| self.filters[index].block == id)
            .collect();
        let (early, late): (Vec<usize>, Vec<usize>) = filters
            .into_iter()
            .partition(|&index| !null_filled.contains(&self.filters[index].input));
        for filter in early {
            let input = self.filters[filter].input;
            let Some(rows) = inputs.get(input).cloned() else {
                continue;
            };
            inputs[input] = self.apply_filter(rows, filter, select);
        }
        let mut rows = self.join_inputs(select, inputs);
        let mut inner = Equalities::default();
        inner.add_both_ways(equalities_in(&select.conditions));
        for join in &select.joins {
            if matches!(join.kind, JoinKind::Inner | JoinKind::Cross) {
                inner.add_both_ways(equalities_in(&join.conditions));
            }
        }
        if let Rows::Chunked(keys) = rows {
            rows = Rows::Chunked(extend_keys(keys, &inner));
        }
        for filter in late {
            rows = self.apply_filter(rows, filter, select);
            if let Rows::Chunked(keys) = rows {
                rows = Rows::Chunked(extend_keys(keys, &inner));
            }
        }
        for subquery in &select.subqueries {
            let state = self.evaluate(subquery.block);
            if matches!(state, BlockState::Chunked(_)) {
                self.add_note(NotCheckedKind::SubqueryOverChunkedRows, subquery.at);
            }
            if state != BlockState::Whole && rows == Rows::Whole {
                rows = Rows::Unknown;
                self.saw_unknown = true;
            }
        }
        let rows = self.check_after_joins(select, rows);
        match rows {
            Rows::Whole => BlockState::Whole,
            Rows::Unknown => BlockState::Unknown,
            Rows::Chunked(keys) => BlockState::Chunked(prepare_out_keys(select, &keys)),
        }
    }

    fn join_inputs(&mut self, select: &SelectBlock, inputs: Vec<Rows>) -> Rows {
        let Some(first) = inputs.first().cloned() else {
            return Rows::Whole;
        };
        let mut rows = first;
        let mut earlier = Equalities::default();
        earlier.add_both_ways(equalities_in(&select.conditions));
        for join in &select.joins {
            let Some(right) = inputs.get(join.input).cloned() else {
                continue;
            };
            if join
                .conditions
                .iter()
                .any(|condition| self.reads_unresolved(condition.at()))
            {
                self.saw_unknown = true;
                rows = Rows::Unknown;
                continue;
            }
            let own = equalities_in(&join.conditions);
            let mut equalities = earlier.clone();
            equalities.add_both_ways(own.clone());
            rows = self.join_rows(select, join, rows, right, &equalities);
            match join.kind {
                JoinKind::Inner | JoinKind::Cross => earlier.add_both_ways(own),
                JoinKind::Left => {
                    for (left, right) in own {
                        match (left.0 == join.input, right.0 == join.input) {
                            (true, false) => earlier.one_way.push((left, right)),
                            (false, true) => earlier.one_way.push((right, left)),
                            _ => {}
                        }
                    }
                }
                JoinKind::Right => {
                    for (left, right) in own {
                        match (left.0 < join.input, right.0 < join.input) {
                            (true, false) => earlier.one_way.push((left, right)),
                            (false, true) => earlier.one_way.push((right, left)),
                            _ => {}
                        }
                    }
                }
                JoinKind::Full => {}
            }
        }
        rows
    }

    fn join_rows(
        &mut self,
        select: &SelectBlock,
        join: &s2_lineage::Join,
        left: Rows,
        right: Rows,
        equalities: &Equalities,
    ) -> Rows {
        use Rows::*;
        if left == Unknown || right == Unknown {
            return Unknown;
        }
        if left == Whole && right == Whole {
            return Whole;
        }
        self.joins += 1;
        let kind = match join.kind {
            JoinKind::Left
                if left == Whole
                    && rejects_missing(&select.conditions, |input| {
                        input == join.input
                    }) =>
            {
                JoinKind::Inner
            }
            JoinKind::Right
                if right == Whole
                    && rejects_missing(&select.conditions, |input| {
                        input < join.input
                    }) =>
            {
                JoinKind::Inner
            }
            kind => kind,
        };
        match (kind, left, right) {
            (JoinKind::Inner | JoinKind::Cross, Chunked(keys), Whole)
            | (JoinKind::Inner | JoinKind::Cross, Whole, Chunked(keys)) => {
                Chunked(keys)
            }
            (JoinKind::Inner | JoinKind::Cross, Chunked(left), Chunked(right)) => {
                self.check_match(select, join, &left, &right, equalities);
                Chunked(merge_keys(left, &right))
            }
            (JoinKind::Left, Chunked(left), Whole) => Chunked(left),
            (JoinKind::Right, Whole, Chunked(right)) => Chunked(right),
            (JoinKind::Left, Chunked(left), Chunked(right)) => {
                self.check_match(select, join, &left, &right, equalities);
                Chunked(left)
            }
            (JoinKind::Right, Chunked(left), Chunked(right)) => {
                self.check_match(select, join, &left, &right, equalities);
                Chunked(right)
            }
            (JoinKind::Full, Chunked(left), Chunked(right)) => {
                self.check_match(select, join, &left, &right, equalities);
                Chunked(Vec::new())
            }
            (JoinKind::Left | JoinKind::Full, Whole, Chunked(right)) => {
                let kept = name_left_input(select, join, &[]);
                self.report_repeat(select, join, kept, &right);
                Chunked(Vec::new())
            }
            (JoinKind::Right | JoinKind::Full, Chunked(left), Whole) => {
                let kept = input_name(select, join.input).to_string();
                self.report_repeat(select, join, kept, &left);
                Chunked(Vec::new())
            }
            _ => Unknown,
        }
    }

    fn report_repeat(
        &mut self,
        select: &SelectBlock,
        join: &s2_lineage::Join,
        kept: String,
        chunked: &[Key],
    ) {
        let message = messages::chunk_repeat_join(&kept, join_word(join.kind));
        let related = self.relate(chunked, select);
        self.add_finding(Rule::ChunkRepeat, message, join.at, related);
    }

    fn check_match(
        &mut self,
        select: &SelectBlock,
        join: &s2_lineage::Join,
        left: &[Key],
        right: &[Key],
        equalities: &Equalities,
    ) {
        if left.is_empty() || right.is_empty() {
            self.add_note(NotCheckedKind::JoinWithoutKey, join.at);
            return;
        }
        if keys_match(left, right, equalities) {
            return;
        }
        let left_name = name_left_input(select, join, left);
        let left_input = select
            .inputs
            .iter()
            .position(|input| input.name == left_name)
            .unwrap_or(left[0].input);
        let left_keys: Vec<Key> = left
            .iter()
            .filter(|key| key.input == left_input)
            .cloned()
            .collect();
        let left_keys = match left_keys.is_empty() {
            true => left.to_vec(),
            false => left_keys,
        };
        let right_name = input_name(select, join.input).to_string();
        let message = messages::chunk_join(
            &right_name,
            &name_keys(right, select),
            &left_name,
            &name_keys(&left_keys, select),
        );
        let mut related = self.relate(right, select);
        for entry in self.relate(&left_keys, select) {
            if !related.contains(&entry) {
                related.push(entry);
            }
        }
        self.add_finding(Rule::ChunkJoin, message, join.at, related);
    }

    fn check_after_joins(&mut self, select: &SelectBlock, rows: Rows) -> Rows {
        let mut rows = rows;
        if let Rows::Chunked(keys) = rows {
            rows = self.check_grouping(select, keys);
        }
        if let Rows::Chunked(keys) = &rows {
            let keys = keys.clone();
            self.check_windows(select, &keys);
            self.check_distinct(select, &keys);
            if let Some(limit) = select.limit {
                let related = self.relate(&keys, select);
                self.add_finding(
                    Rule::ChunkLimit,
                    messages::chunk_limit(self.chunks),
                    limit,
                    related,
                );
            }
        }
        rows
    }

    fn check_grouping(&mut self, select: &SelectBlock, keys: Vec<Key>) -> Rows {
        if let Grouping::Keys { at, .. } = &select.grouping
            && self.reads_unresolved(*at)
        {
            self.saw_unknown = true;
            return Rows::Unknown;
        }
        match &select.grouping {
            Grouping::None => Rows::Chunked(keys),
            Grouping::WholeResult { at } => {
                self.groupings += 1;
                let related = self.relate(&keys, select);
                self.add_finding(
                    Rule::ChunkGroup,
                    messages::chunk_group_whole(),
                    *at,
                    related,
                );
                Rows::Chunked(Vec::new())
            }
            Grouping::Keys {
                keys: group_keys,
                at,
            } => {
                if keys.is_empty() {
                    self.add_note(NotCheckedKind::GroupWithoutKey, *at);
                    return Rows::Chunked(keys);
                }
                self.groupings += 1;
                let kept: Vec<Key> = keys
                    .iter()
                    .filter(|key| {
                        group_keys.iter().any(|group_key| match group_key {
                            GroupKey::Column(column) => {
                                column.input == key.input && column.column == key.column
                            }
                            GroupKey::Expression(_) => false,
                        })
                    })
                    .cloned()
                    .collect();
                if !kept.is_empty() {
                    return Rows::Chunked(kept);
                }
                let message = messages::chunk_group(&name_keys(&keys, select));
                let related = self.relate(&keys, select);
                self.add_finding(Rule::ChunkGroup, message, *at, related);
                Rows::Chunked(Vec::new())
            }
        }
    }

    fn check_windows(&mut self, select: &SelectBlock, keys: &[Key]) {
        for window in &select.windows {
            if self.reads_unresolved(find_select_item(select, window.at)) {
                continue;
            }
            let partitioned_by_key =
                window.partition_by.iter().any(|group_key| match group_key {
                    GroupKey::Column(column) => keys.iter().any(|key| {
                        key.input == column.input && key.column == column.column
                    }),
                    GroupKey::Expression(_) => false,
                });
            if partitioned_by_key {
                self.windows += 1;
                continue;
            }
            let message = match (window.partition_by.is_empty(), keys.is_empty()) {
                (true, true) => messages::chunk_window_unpartitioned(),
                (_, false) => messages::chunk_window(&name_keys(keys, select)),
                (false, true) => {
                    self.add_note(NotCheckedKind::WindowWithoutKey, window.at);
                    continue;
                }
            };
            self.windows += 1;
            let related = self.relate(keys, select);
            self.add_finding(Rule::ChunkWindow, message, window.at, related);
        }
    }

    fn check_distinct(&mut self, select: &SelectBlock, keys: &[Key]) {
        let Some(at) = select.distinct else {
            return;
        };
        let returns_a_key = select.outputs.iter().any(|output| match output {
            BlockOutput::Column {
                from: OutputSource::Copy(column),
                ..
            } => keys
                .iter()
                .any(|key| key.input == column.input && key.column == column.column),
            BlockOutput::Star { input, .. } => {
                keys.iter().any(|key| key.input == *input)
            }
            BlockOutput::Column { .. } => false,
        });
        if returns_a_key {
            return;
        }
        if keys.is_empty() {
            self.add_note(NotCheckedKind::DistinctWithoutKey, at);
            return;
        }
        let message = messages::chunk_group_distinct(&name_keys(keys, select));
        let related = self.relate(keys, select);
        self.add_finding(Rule::ChunkGroup, message, at, related);
    }

    fn evaluate_set_operation(&mut self, operation: &SetOperationBlock) -> BlockState {
        let states: Vec<BlockState> = operation
            .branches
            .iter()
            .map(|branch| self.evaluate(*branch))
            .collect();
        if states.contains(&BlockState::Unknown) {
            return BlockState::Unknown;
        }
        if states.iter().all(|state| *state == BlockState::Whole) {
            return BlockState::Whole;
        }
        let shape = self.shape;
        let operator = match operation.kind {
            SetKind::UnionAll | SetKind::Union => "UNION",
            SetKind::Except => "EXCEPT",
            SetKind::Intersect => "INTERSECT",
        };
        let mixed = states.contains(&BlockState::Whole);
        let state = if mixed {
            let repeated: Vec<BlockId> = match operation.kind {
                SetKind::UnionAll | SetKind::Union => operation
                    .branches
                    .iter()
                    .zip(&states)
                    .filter(|(_, state)| **state == BlockState::Whole)
                    .map(|(branch, _)| *branch)
                    .collect(),
                SetKind::Except if states[0] == BlockState::Whole => {
                    vec![operation.branches[0]]
                }
                SetKind::Except | SetKind::Intersect => {
                    self.add_note(NotCheckedKind::SetOperationMix, operation.at);
                    return BlockState::Unknown;
                }
            };
            for branch in repeated {
                let at = shape
                    .block(branch)
                    .map_or(operation.at, |block| block.first_token(shape));
                self.add_finding(
                    Rule::ChunkRepeat,
                    messages::chunk_repeat_part(operator),
                    at,
                    Vec::new(),
                );
            }
            BlockState::Chunked(Vec::new())
        } else {
            let branches: Vec<Vec<OutKey>> = states
                .into_iter()
                .map(|state| match state {
                    BlockState::Chunked(keys) => keys,
                    _ => Vec::new(),
                })
                .collect();
            let common = gather_common_keys(&branches);
            let all_keyed = branches.iter().all(|keys| !keys.is_empty());
            match (operation.kind, common.is_empty(), all_keyed) {
                (SetKind::Union, true, true) => {
                    let message =
                        messages::chunk_group_union(&name_out_keys(&branches[0]));
                    self.add_finding(
                        Rule::ChunkGroup,
                        message,
                        operation.at,
                        Vec::new(),
                    );
                    BlockState::Chunked(Vec::new())
                }
                (SetKind::Union, true, false) => {
                    self.add_note(NotCheckedKind::UnionWithoutKey, operation.at);
                    BlockState::Chunked(Vec::new())
                }
                _ => BlockState::Chunked(common),
            }
        };
        if let (Some(limit), BlockState::Chunked(_)) = (operation.limit, &state) {
            self.add_finding(
                Rule::ChunkLimit,
                messages::chunk_limit(self.chunks),
                limit,
                Vec::new(),
            );
        }
        state
    }
}

/// The inputs a join of this select fills with NULLs.
fn gather_null_filled(select: &SelectBlock) -> Vec<usize> {
    let mut filled = Vec::new();
    for join in &select.joins {
        match join.kind {
            JoinKind::Left => filled.push(join.input),
            JoinKind::Right => filled.extend(0..join.input),
            JoinKind::Full => filled.extend(0..=join.input),
            JoinKind::Inner | JoinKind::Cross => {}
        }
    }
    filled
}

/// The input left of the join that its condition reads and that has keys; else the
/// first input with keys; else the first input.
fn name_left_input(
    select: &SelectBlock,
    join: &s2_lineage::Join,
    keys: &[Key],
) -> String {
    let read: Vec<usize> = join
        .conditions
        .iter()
        .flat_map(condition_columns)
        .map(|column| column.input)
        .filter(|input| *input < join.input)
        .collect();
    let with_keys = read
        .iter()
        .find(|input| keys.iter().any(|key| key.input == **input));
    let input = match (with_keys, keys.first(), read.first()) {
        (Some(input), _, _) => *input,
        (None, Some(key), _) => key.input,
        (None, None, Some(input)) => *input,
        (None, None, None) => 0,
    };
    input_name(select, input).to_string()
}

/// The outputs that copy a key, and the keys of an input behind a star.
fn prepare_out_keys(select: &SelectBlock, keys: &[Key]) -> Vec<OutKey> {
    let mut out = Vec::new();
    let mut position = Some(0);
    for output in &select.outputs {
        match output {
            BlockOutput::Column { name, from, .. } => {
                if let OutputSource::Copy(column) = from
                    && let Some(key) = keys.iter().find(|key| {
                        key.input == column.input && key.column == column.column
                    })
                {
                    out.push(OutKey {
                        name: name.to_lowercase(),
                        position,
                        filters: key.filters.clone(),
                    });
                }
                position = position.map(|at| at + 1);
            }
            BlockOutput::Star { input, .. } => {
                for key in keys.iter().filter(|key| key.input == *input) {
                    out.push(OutKey {
                        name: key.column.clone(),
                        position: None,
                        filters: key.filters.clone(),
                    });
                }
                position = None;
            }
        }
    }
    out
}

/// The keys of the first part that every other part has at the same place.
fn gather_common_keys(branches: &[Vec<OutKey>]) -> Vec<OutKey> {
    let Some((first, others)) = branches.split_first() else {
        return Vec::new();
    };
    first
        .iter()
        .filter(|key| {
            others.iter().all(|keys| {
                keys.iter()
                    .any(|other| match (key.position, other.position) {
                        (Some(at), Some(other_at)) => at == other_at,
                        _ => other.name == key.name,
                    })
            })
        })
        .cloned()
        .collect()
}
