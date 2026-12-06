//! What each chunk of a rebuild reads: `dbt-s2 chunks` and the CodeLens.

use std::collections::{BTreeMap, HashSet};

use s2_graph::NodeLineage;
use s2_lineage::{
    Block, BlockId, BlockOutput, Grouping, InputSource, OutputSource, QueryShape,
};
use s2_project::{Materialization, ProjectNode, ProjectSnapshot, RenderVariant};

use crate::Place;
use crate::chunks::{
    ChunkAnalysis, analyze_node, describe_chunk_findings, find_first_build,
    has_chunk_tags, is_rebuilt_in_chunks,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkPlan {
    pub model: String,
    pub materialization: Materialization,
    pub setup: ChunkSetup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkSetup {
    NotChunked(NotChunkedReason),
    /// Chunk filters in the SQL.
    FilteredInputs(FilteredInputs),
    /// No chunk filter: every chunk runs the whole query and keeps its part.
    SplitResult {
        rebuild: Rebuild,
        by: ResultSplit,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotChunkedReason {
    ChunksNotSet,
    OneChunk,
    NotATable,
    Microbatch,
    NoFirstBuild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rebuild {
    pub chunks: i64,
    pub swap: Swap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swap {
    SwappedIn,
    InPlace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultSplit {
    ChunkOutputBy(String),
    UniqueKey(String),
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredInputs {
    pub rebuild: Rebuild,
    pub inputs: Vec<ChunkPlanInput>,
    pub joins: usize,
    pub groupings: usize,
    pub windows: usize,
    pub not_checked: Vec<NotCheckedNote>,
    /// Chunk findings that `dbt-s2 lint` reports for the model.
    pub findings: usize,
}

/// One relation the first build reads, and how each chunk reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkPlanInput {
    /// The project's model or source name, else `database.table`.
    pub name: String,
    /// The key column of its chunk filter; `None` when read in full.
    pub filter: Option<String>,
    /// Where the model reads it first.
    pub read_at: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NotCheckedKind {
    SubqueryOverChunkedRows,
    FilterOnExpression,
    FilterOutsideWhere,
    TableFunction,
    OpaqueQuery,
    JoinWithoutKey,
    GroupWithoutKey,
    WindowWithoutKey,
    DistinctWithoutKey,
    FilterWithoutKey,
    UnionWithoutKey,
    SetOperationMix,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotCheckedNote {
    pub kind: NotCheckedKind,
    pub at: Place,
}

pub fn describe_chunk_plan(
    node: &ProjectNode,
    lineage: &NodeLineage,
    snapshot: &ProjectSnapshot,
) -> ChunkPlan {
    ChunkPlan {
        model: node.name.clone(),
        materialization: node.config.materialization,
        setup: prepare_setup(node, lineage, snapshot),
    }
}

fn prepare_setup(
    node: &ProjectNode,
    lineage: &NodeLineage,
    snapshot: &ProjectSnapshot,
) -> ChunkSetup {
    let config = &node.config;
    let not_chunked = match config.chunks {
        None => Some(NotChunkedReason::ChunksNotSet),
        Some(chunks) if chunks <= 1 => Some(NotChunkedReason::OneChunk),
        Some(_) if !is_rebuilt_in_chunks(node) => Some(NotChunkedReason::NotATable),
        Some(_) if config.incremental_strategy.as_deref() == Some("microbatch") => {
            Some(NotChunkedReason::Microbatch)
        }
        Some(_) => None,
    };
    if let Some(reason) = not_chunked {
        return ChunkSetup::NotChunked(reason);
    }
    let rebuild = Rebuild {
        chunks: config.chunks.unwrap_or(1),
        swap: match config.full_refresh_strategy.as_deref() {
            Some(strategy) if strategy.eq_ignore_ascii_case("swap") => Swap::SwappedIn,
            _ => Swap::InPlace,
        },
    };
    let render = find_first_build(node).and_then(|variant| node.find_render(variant));
    let Some(render) = render else {
        return ChunkSetup::NotChunked(NotChunkedReason::NoFirstBuild);
    };
    if !has_chunk_tags(&render.sql) {
        let by = match (&config.chunk_output_by, config.unique_key.as_slice()) {
            (Some(column), _) => ResultSplit::ChunkOutputBy(column.clone()),
            (None, [single]) => ResultSplit::UniqueKey(single.clone()),
            (None, _) => ResultSplit::Nothing,
        };
        return ChunkSetup::SplitResult { rebuild, by };
    }
    let Some(analysis) = analyze_node(node, lineage) else {
        return ChunkSetup::NotChunked(NotChunkedReason::NoFirstBuild);
    };
    let Some(traced) = lineage
        .variants
        .iter()
        .find(|traced| traced.variant == analysis.variant)
    else {
        return ChunkSetup::NotChunked(NotChunkedReason::NoFirstBuild);
    };
    let shape = &traced.lineage.shape;
    let findings = describe_chunk_findings(node, &analysis)
        .iter()
        .filter(|finding| {
            !config
                .allowed_rules
                .iter()
                .any(|rule| rule.trim().eq_ignore_ascii_case(finding.rule.id()))
        })
        .count();
    let variant = analysis.variant;
    ChunkSetup::FilteredInputs(FilteredInputs {
        rebuild,
        inputs: gather_inputs(shape, &analysis, snapshot, variant),
        joins: analysis.joins,
        groupings: analysis.groupings,
        windows: analysis.windows,
        not_checked: analysis
            .notes
            .iter()
            .map(|note| NotCheckedNote {
                kind: note.kind,
                at: Place::Sql {
                    variant,
                    span: note.at,
                    relation: None,
                },
            })
            .collect(),
        findings,
    })
}

/// A relation read: in which select, as which input.
type Read = (BlockId, usize);

/// One row per relation and treatment, in the order the SQL first reads them.
fn gather_inputs(
    shape: &QueryShape,
    analysis: &ChunkAnalysis,
    snapshot: &ProjectSnapshot,
    variant: RenderVariant,
) -> Vec<ChunkPlanInput> {
    let mut filtered: BTreeMap<Read, String> = BTreeMap::new();
    for filter in &analysis.filters {
        if let Some((read, column)) =
            locate_filtered_read(shape, filter.block, filter.input, &filter.column, 0)
        {
            filtered.entry(read).or_insert(column);
        }
    }
    let mut reads = Vec::new();
    gather_reads(shape, shape.root, &mut HashSet::new(), &mut reads);
    reads.sort_by_key(|(_, _, at)| (at.start.line, at.start.column));
    let mut inputs: Vec<ChunkPlanInput> = Vec::new();
    for (read, key, at) in reads {
        let name = describe_relation(snapshot, &key);
        let filter = filtered.get(&read).cloned();
        let known = inputs
            .iter()
            .any(|input| input.name == name && input.filter == filter);
        if !known {
            inputs.push(ChunkPlanInput {
                name,
                filter,
                read_at: Place::Sql {
                    variant,
                    span: at,
                    relation: Some(find_dbt_name(snapshot, &key)),
                },
            });
        }
    }
    inputs
}

/// The relation a filter on `input` of `block` filters: the input itself, or the
/// relation a CTE or derived table passes through unchanged.
fn locate_filtered_read(
    shape: &QueryShape,
    block: BlockId,
    input: usize,
    column: &str,
    depth: usize,
) -> Option<(Read, String)> {
    let Some(Block::Select(select)) = shape.block(block) else {
        return None;
    };
    match &select.inputs.get(input)?.source {
        InputSource::Relation(_) => Some(((block, input), column.to_string())),
        InputSource::Block(inner) if depth < 32 => {
            let Some(Block::Select(passing)) = shape.block(*inner) else {
                return None;
            };
            let passes_through = passing.inputs.len() == 1
                && passing.joins.is_empty()
                && passing.grouping == Grouping::None
                && passing.distinct.is_none()
                && passing.limit.is_none()
                && passing.windows.is_empty();
            if !passes_through {
                return None;
            }
            let copied = passing.outputs.iter().find_map(|output| match output {
                BlockOutput::Column {
                    name,
                    from: OutputSource::Copy(source),
                    ..
                } if name.eq_ignore_ascii_case(column) => Some(source.column.clone()),
                _ => None,
            });
            let starred = passing
                .outputs
                .iter()
                .any(|output| matches!(output, BlockOutput::Star { .. }));
            let column = match (copied, starred) {
                (Some(source), _) => source,
                (None, true) => column.to_string(),
                (None, false) => return None,
            };
            locate_filtered_read(shape, *inner, 0, &column, depth + 1)
        }
        _ => None,
    }
}

fn gather_reads(
    shape: &QueryShape,
    block: BlockId,
    seen: &mut HashSet<BlockId>,
    reads: &mut Vec<(
        Read,
        s2_catalog::RelationKey,
        s2_sql::sqlparser::tokenizer::Span,
    )>,
) {
    if !seen.insert(block) {
        return;
    }
    match shape.block(block) {
        Some(Block::Select(select)) => {
            for (position, input) in select.inputs.iter().enumerate() {
                match &input.source {
                    InputSource::Relation(key) => {
                        reads.push(((block, position), key.clone(), input.at))
                    }
                    InputSource::Block(inner) => {
                        gather_reads(shape, *inner, seen, reads)
                    }
                    InputSource::Opaque => {}
                }
            }
            for subquery in &select.subqueries {
                gather_reads(shape, subquery.block, seen, reads);
            }
        }
        Some(Block::SetOperation(operation)) => {
            for branch in &operation.branches {
                gather_reads(shape, *branch, seen, reads);
            }
        }
        _ => {}
    }
}

fn find_relation_node<'s>(
    snapshot: &'s ProjectSnapshot,
    key: &s2_catalog::RelationKey,
) -> Option<&'s ProjectNode> {
    snapshot.enabled_nodes().find(|node| {
        node.relation.database.eq_ignore_ascii_case(&key.database)
            && node.relation.table.eq_ignore_ascii_case(&key.table)
    })
}

/// The project's model or source name, else `database.table`.
fn describe_relation(
    snapshot: &ProjectSnapshot,
    key: &s2_catalog::RelationKey,
) -> String {
    find_relation_node(snapshot, key).map_or_else(
        || format!("{}.{}", key.database, key.table),
        |node| node.name.clone(),
    )
}

/// The name a `ref` or `source` call writes: the model's or source table's, else the
/// table's.
pub(crate) fn find_dbt_name(
    snapshot: &ProjectSnapshot,
    key: &s2_catalog::RelationKey,
) -> String {
    find_relation_node(snapshot, key)
        .map_or_else(|| key.table.clone(), |node| node.name.clone())
}

fn plural(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        _ => format!("{count} {many}"),
    }
}

fn describe_materialization(materialization: Materialization) -> &'static str {
    match materialization {
        Materialization::Incremental => "incremental",
        Materialization::Table => "table",
        Materialization::View => "view",
        Materialization::Ephemeral => "ephemeral",
        Materialization::Seed => "seed",
        Materialization::Other => "model",
    }
}

fn describe_header(plan: &ChunkPlan, rebuild: Rebuild) -> String {
    let when = match plan.materialization {
        Materialization::Incremental => "on --full-refresh and on the first build",
        _ => "on every run",
    };
    let how = match rebuild.swap {
        Swap::SwappedIn => "swapped in when all are loaded",
        Swap::InPlace => "loaded into the live table chunk by chunk",
    };
    format!(
        "{} · {} · rebuilt in {} chunks {when}, {how}",
        plan.model,
        describe_materialization(plan.materialization),
        rebuild.chunks
    )
}

impl NotCheckedKind {
    fn describe(self, count: usize) -> String {
        let (one, many) = match self {
            NotCheckedKind::SubqueryOverChunkedRows => (
                "subquery over chunk-filtered rows",
                "subqueries over chunk-filtered rows",
            ),
            NotCheckedKind::FilterOnExpression => (
                "chunk filter on an expression",
                "chunk filters on an expression",
            ),
            NotCheckedKind::FilterOutsideWhere => (
                "chunk filter inside an ON or an OR",
                "chunk filters inside an ON or an OR",
            ),
            NotCheckedKind::TableFunction => ("table function", "table functions"),
            NotCheckedKind::OpaqueQuery => (
                "recursive CTE or VALUES list",
                "recursive CTEs or VALUES lists",
            ),
            NotCheckedKind::JoinWithoutKey => (
                "join of rows whose chunk key is no longer a column",
                "joins of rows whose chunk key is no longer a column",
            ),
            NotCheckedKind::GroupWithoutKey => (
                "GROUP BY of rows whose chunk key is no longer a column",
                "GROUP BYs of rows whose chunk key is no longer a column",
            ),
            NotCheckedKind::WindowWithoutKey => (
                "window over rows whose chunk key is no longer a column",
                "windows over rows whose chunk key is no longer a column",
            ),
            NotCheckedKind::DistinctWithoutKey => (
                "DISTINCT of rows whose chunk key is no longer a column",
                "DISTINCTs of rows whose chunk key is no longer a column",
            ),
            NotCheckedKind::FilterWithoutKey => (
                "chunk filter on rows whose chunk key is no longer a column",
                "chunk filters on rows whose chunk key is no longer a column",
            ),
            NotCheckedKind::UnionWithoutKey => (
                "UNION of parts whose chunk key is no longer a column",
                "UNIONs of parts whose chunk key is no longer a column",
            ),
            NotCheckedKind::SetOperationMix => (
                "EXCEPT or INTERSECT of filtered and unfiltered parts",
                "EXCEPTs or INTERSECTs of filtered and unfiltered parts",
            ),
        };
        plural(count, one, many)
    }
}

fn describe_checked(inputs: &FilteredInputs) -> String {
    let counted = [
        (inputs.joins, "join", "joins"),
        (inputs.groupings, "GROUP BY", "GROUP BYs"),
        (inputs.windows, "window", "windows"),
    ];
    let parts: Vec<String> = counted
        .iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, one, many)| plural(*count, one, many))
        .collect();
    match parts.is_empty() {
        true => "Checked: no joins, GROUP BYs or windows.".to_string(),
        false => format!("Checked: {}.", parts.join(", ")),
    }
}

fn describe_not_checked(
    notes: &[NotCheckedNote],
    line_of: &dyn Fn(&Place) -> Option<usize>,
) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let mut kinds: Vec<NotCheckedKind> = Vec::new();
    for note in notes {
        if !kinds.contains(&note.kind) {
            kinds.push(note.kind);
        }
    }
    let parts: Vec<String> = kinds
        .into_iter()
        .map(|kind| {
            let of_kind: Vec<&NotCheckedNote> =
                notes.iter().filter(|note| note.kind == kind).collect();
            let mut lines: Vec<usize> = of_kind
                .iter()
                .filter_map(|note| line_of(&note.at))
                .collect();
            lines.sort();
            lines.dedup();
            let lines_text = match lines.as_slice() {
                [] => String::new(),
                [line] => format!(" (line {line})"),
                several => {
                    let listed: Vec<String> =
                        several.iter().map(|line| line.to_string()).collect();
                    format!(" (lines {})", listed.join(", "))
                }
            };
            format!("{}{lines_text}", kind.describe(of_kind.len()))
        })
        .collect();
    Some(format!("Not checked: {}.", parts.join(", ")))
}

/// The command-line text; `line_of` gives the template line of a place.
pub fn describe_chunk_plan_text(
    plan: &ChunkPlan,
    line_of: &dyn Fn(&Place) -> Option<usize>,
) -> String {
    match &plan.setup {
        ChunkSetup::NotChunked(reason) => {
            let why = match reason {
                NotChunkedReason::ChunksNotSet => "`chunks` is not set".to_string(),
                NotChunkedReason::OneChunk => "`chunks` is 1".to_string(),
                NotChunkedReason::NotATable => format!(
                    "it is built as a {}, not as a table or incremental model",
                    describe_materialization(plan.materialization)
                ),
                NotChunkedReason::Microbatch => {
                    "it is a microbatch model, rebuilt batch by batch".to_string()
                }
                NotChunkedReason::NoFirstBuild => {
                    "its first build has no compiled SQL".to_string()
                }
            };
            format!("{} is not rebuilt in chunks: {why}.\n", plan.model)
        }
        ChunkSetup::SplitResult { rebuild, by } => {
            let body = match by {
                ResultSplit::UniqueKey(column) => format!(
                    "No chunk filter in the SQL: every chunk runs the whole query and keeps \
                     its part of the result, by {column} (the unique_key)."
                ),
                ResultSplit::ChunkOutputBy(column) => format!(
                    "No chunk filter in the SQL: every chunk runs the whole query and keeps \
                     its part of the result, by {column} (the chunk_output_by)."
                ),
                ResultSplit::Nothing => {
                    "No chunk filter in the SQL, and nothing to split \
                     the result on: the rebuild fails when it runs."
                        .to_string()
                }
            };
            format!("{}\n\n  {body}\n", describe_header(plan, *rebuild))
        }
        ChunkSetup::FilteredInputs(inputs) => {
            let mut text = describe_header(plan, inputs.rebuild);
            text.push_str("\n\n");
            let name_width = inputs
                .inputs
                .iter()
                .map(|input| input.name.chars().count())
                .chain(["input".len()])
                .max()
                .unwrap_or_default()
                + 3;
            let filter_width = inputs
                .inputs
                .iter()
                .map(|input| input.filter.as_deref().unwrap_or("-").chars().count())
                .chain(["chunk filter".len()])
                .max()
                .unwrap_or_default()
                + 3;
            text.push_str(&format!(
                "  {:<name_width$}{:<filter_width$}each chunk reads\n",
                "input", "chunk filter"
            ));
            for input in &inputs.inputs {
                let reads = match input.filter {
                    Some(_) => "its part",
                    None => "all of it",
                };
                text.push_str(&format!(
                    "  {:<name_width$}{:<filter_width$}{reads}\n",
                    input.name,
                    input.filter.as_deref().unwrap_or("-")
                ));
            }
            text.push('\n');
            text.push_str(&describe_checked_line(
                plan,
                inputs,
                line_of,
                FindingsListed::ByTheCommand,
            ));
            text.push('\n');
            text
        }
    }
}

/// Where the line under a chunk plan sends the user for its findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindingsListed {
    ByTheCommand,
    InTheProblemsPanel,
}

/// What was checked, what was not, and what was found.
fn describe_checked_line(
    plan: &ChunkPlan,
    inputs: &FilteredInputs,
    line_of: &dyn Fn(&Place) -> Option<usize>,
    listed: FindingsListed,
) -> String {
    let mut parts = vec![describe_checked(inputs)];
    parts.extend(describe_not_checked(&inputs.not_checked, line_of));
    parts.push(
        match (inputs.findings, inputs.not_checked.is_empty(), listed) {
            (0, true, _) => "No findings.".to_string(),
            (0, false, _) => "No findings in what was checked.".to_string(),
            (count, _, FindingsListed::ByTheCommand) => format!(
                "{}: dbt-s2 lint {}",
                plural(count, "finding", "findings"),
                plan.model
            ),
            (count, _, FindingsListed::InTheProblemsPanel) => format!(
                "{}, listed in the Problems panel.",
                plural(count, "finding", "findings")
            ),
        },
    );
    parts.join(" ")
}

/// The line under the title of the quick pick the lens opens.
pub fn describe_chunk_pick_checked(
    plan: &ChunkPlan,
    line_of: &dyn Fn(&Place) -> Option<usize>,
) -> Option<String> {
    let ChunkSetup::FilteredInputs(inputs) = &plan.setup else {
        return None;
    };
    Some(describe_checked_line(
        plan,
        inputs,
        line_of,
        FindingsListed::InTheProblemsPanel,
    ))
}

/// The CodeLens on the model's first line; `None` when it is not rebuilt in chunks.
pub fn describe_chunk_lens(plan: &ChunkPlan) -> Option<String> {
    match &plan.setup {
        ChunkSetup::NotChunked(_) => None,
        ChunkSetup::SplitResult { rebuild, by } => {
            let split = match by {
                ResultSplit::UniqueKey(column) | ResultSplit::ChunkOutputBy(column) => {
                    format!("result split on {column} · every chunk reads all inputs")
                }
                ResultSplit::Nothing => "nothing to split on".to_string(),
            };
            Some(format!("{} chunks · {split}", rebuild.chunks))
        }
        ChunkSetup::FilteredInputs(inputs) => {
            let mut keys: Vec<&str> = Vec::new();
            for key in inputs
                .inputs
                .iter()
                .filter_map(|input| input.filter.as_deref())
            {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            let filtered = inputs
                .inputs
                .iter()
                .filter(|input| input.filter.is_some())
                .count();
            let in_full = inputs.inputs.len() - filtered;
            let filtered_text = match (filtered, keys.as_slice()) {
                (0, _) => "no input filtered".to_string(),
                (_, [key]) => {
                    format!("{} filtered on {key}", plural(filtered, "input", "inputs"))
                }
                (_, several) => format!(
                    "{} filtered on {} keys",
                    plural(filtered, "input", "inputs"),
                    several.len()
                ),
            };
            let in_full_text = match in_full {
                0 => "no input read in full".to_string(),
                count => format!("{count} read in full"),
            };
            Some(format!(
                "{} chunks · {filtered_text} · {in_full_text}",
                inputs.rebuild.chunks
            ))
        }
    }
}

/// The quick pick the lens opens: a title and one line per input.
pub fn describe_chunk_pick(plan: &ChunkPlan) -> Option<(String, Vec<String>)> {
    let ChunkSetup::FilteredInputs(inputs) = &plan.setup else {
        return None;
    };
    let title = format!(
        "{}: what each of the {} chunks reads",
        plan.model, inputs.rebuild.chunks
    );
    let width = inputs
        .inputs
        .iter()
        .map(|input| input.name.chars().count())
        .max()
        .unwrap_or_default()
        + 5;
    let lines = inputs
        .inputs
        .iter()
        .map(|input| format!("{:<width$}{}", input.name, describe_chunk_read(input)))
        .collect();
    Some((title, lines))
}

/// What each chunk reads of one input: `its part, by <key>` or `all of it`.
pub fn describe_chunk_read(input: &ChunkPlanInput) -> String {
    match &input.filter {
        Some(key) => format!("its part, by {key}"),
        None => "all of it".to_string(),
    }
}
