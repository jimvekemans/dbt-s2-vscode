//! Rename a column of a model or a source: where it is named, which columns get the
//! new name because they copy it through `select *`, the places that read it, and
//! the YAML that lists it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use s2_catalog::SchemaLookup;
use s2_draft::{CallArgument, scan_jinja};
use s2_graph::ColumnId;
use s2_project::{Materialization, NodeId, NodeKind, ProjectNode};
use s2_sourcemap::TemplateLocation;
use s2_sql::{SqlText, TextSpan};

use crate::World;
use crate::cascade::{Cascade, Renaming, Start};
use crate::changes::{
    ChangeSet, ColumnHolder, Edit, HandPlace, LookPlace, OtherPlaces, Proof,
    WRITTEN_OUT,
};
use crate::macros::find_macro_definitions;
use crate::names::{
    COLUMN_USES, find_words, is_plain_name, is_reserved_as, same_column,
};
use crate::origin::{Origin, find_symbol_origin};
use crate::reach::Reach;
use crate::refusal::{FileLine, Refusal};
use crate::star::{StarAt, StarRename, find_star_columns};
use crate::syntax::{Item, ItemShape, Reader};
use crate::verify::{
    Check, Difference, DifferenceKind, RenamedName, prepare_check, refuse_difference,
    verify_model,
};
use crate::view::{ModelView, Place, RenderView, Symbol, find_package, has_template};
use crate::yaml::{TestTarget, YamlText, find_column_entry, is_yaml_file};

/// How many times a file is rendered at most while its Jinja arguments are tried.
const MAX_RENDERS_PER_FILE: usize = 3;

pub(crate) fn check_new_name(
    new: &str,
    uses: &[s2_functions::WordUse],
) -> Result<(), Refusal> {
    if !is_plain_name(new) {
        return Err(Refusal::NotAName {
            new: new.to_string(),
        });
    }
    if is_reserved_as(new, uses) {
        return Err(Refusal::ReservedWord {
            new: new.to_string(),
        });
    }
    Ok(())
}

/// A name that dbt S2 writes: letters, digits and `_`.
pub(crate) fn check_new_name_plain(new: &str) -> Result<(), Refusal> {
    match is_plain_name(new) {
        true => Ok(()),
        false => Err(Refusal::NotAName {
            new: new.to_string(),
        }),
    }
}

/// What the models name a node: a model by name, a source as `source.table`.
pub(crate) fn display_node(node: &ProjectNode) -> String {
    match node.kind {
        NodeKind::Source => {
            let source = node.id.0.split('.').nth(2).unwrap_or("");
            format!("{source}.{}", node.name)
        }
        _ => node.name.clone(),
    }
}

/// The column as the model or source spells it.
pub(crate) fn find_written_name(world: &World, column: &ColumnId) -> Option<String> {
    let node = world.project.snapshot.nodes.get(&column.node)?;
    let (_, schema) = world.project.catalog.find_relation(&node.relation)?;
    let found = schema.find_column(&column.column)?;
    Some(found.name.clone())
}

struct Context<'a> {
    world: &'a World<'a>,
    old: String,
    new: String,
    start: Start,
    cascade: Cascade,
}

impl Context<'_> {
    fn renaming(&self) -> Renaming<'_> {
        Renaming {
            world: self.world,
            start: &self.start,
            old: &self.old,
            new: &self.new,
        }
    }
}

pub(crate) fn plan_column_rename(
    world: &World,
    column: &ColumnId,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let Some(node) = world.project.snapshot.nodes.get(&column.node) else {
        return Err(Refusal::NoName);
    };
    let old = find_written_name(world, column).ok_or(Refusal::NoName)?;
    check_new_name(new, &COLUMN_USES)?;
    if same_column(&old, new) {
        return Err(Refusal::SameName { name: old });
    }
    if let Some((_, schema)) = world.project.catalog.find_relation(&node.relation)
        && schema.find_column(new).is_some()
    {
        return Err(Refusal::ColumnExists {
            model: display_node(node),
            column: new.to_string(),
        });
    }
    let title = format!("Rename {}.{old} to {new}", display_node(node));
    let start = Start::Relation(column.clone());
    let renaming = Renaming {
        world,
        start: &start,
        old: &old,
        new,
    };
    plan_from(&renaming, title)
}

/// The change from the place where the new name begins, proven.
fn plan_from(renaming: &Renaming, title: String) -> Result<ChangeSet, Refusal> {
    let Renaming {
        world,
        old,
        new,
        start,
    } = *renaming;
    let mut ctx = Context {
        world,
        old: old.to_string(),
        new: new.to_string(),
        start: start.clone(),
        cascade: renaming.gather_cascade(),
    };
    let touched = gather_touched(&ctx);
    refuse_unsaved_files(&ctx, &touched)?;
    refuse_models_with_errors(&ctx, &touched)?;
    refuse_unknown_reads(&ctx, &touched)?;

    let mut scans = Vec::new();
    for node in &touched {
        scans.push(scan_model(&ctx, node)?);
    }
    let mut changes = ChangeSet::new(title, Proof::ReadAgain { models: 0 });
    changes.renamed_columns = ctx.cascade.columns.clone();
    if let Start::Query { model, .. } = &ctx.start
        && let Some(view) = world.find_view(model)
    {
        changes.renamed_names.push(RenamedName {
            file: view.path.clone(),
            old: old.to_string(),
            new: new.to_string(),
        });
    }
    prove_models(&mut ctx, &mut scans, &mut changes)?;
    if ctx.cascade.relations.is_empty() {
        changes.proof = Proof::FileReadAgain;
    }
    changes.by_hand.extend(list_package_readers(&ctx));
    scan_yaml(&ctx, &mut changes);
    check_stale(&ctx, &changes)?;
    sort_edits(&ctx, &mut changes);
    gather_notes(&ctx, &mut changes);
    count_other_places(&ctx, &mut changes);
    Ok(changes)
}

/// The model where the new name begins, the models that write a renamed column and the
/// models that read their relations.
fn gather_touched<'w>(ctx: &Context<'w>) -> Vec<&'w ProjectNode> {
    let snapshot = &ctx.world.project.snapshot;
    let mut touched: BTreeSet<NodeId> = BTreeSet::from([ctx.start.node().clone()]);
    for column in &ctx.cascade.relations {
        touched.insert(column.node.clone());
        touched.extend(
            ctx.world
                .project
                .lineage
                .children_of(&column.node)
                .iter()
                .cloned(),
        );
    }
    touched
        .iter()
        .filter_map(|id| snapshot.nodes.get(id))
        .filter(|node| has_template(node) && find_package(ctx.world, node).is_none())
        .collect()
}

/// A model of a package that reads a renamed column is not changed: each place where
/// it reads the column is left to change by hand.
fn list_package_readers(ctx: &Context) -> Vec<HandPlace> {
    let world = ctx.world;
    let mut readers: BTreeSet<NodeId> = BTreeSet::new();
    for column in &ctx.cascade.relations {
        readers.insert(column.node.clone());
        readers.extend(
            world
                .project
                .lineage
                .children_of(&column.node)
                .iter()
                .cloned(),
        );
    }
    let mut places = Vec::new();
    for id in readers {
        let Some(node) = world.project.snapshot.nodes.get(&id) else {
            continue;
        };
        let Some(package) = find_package(world, node) else {
            continue;
        };
        if !has_template(node) {
            continue;
        }
        let reason = format!(
            "{} belongs to the package {package} and reads {} here: a rename does not \
             change a package. The model has an error at this place until it is changed.",
            node.name, ctx.old
        );
        let Some(view) = world.find_view(&node.id) else {
            if let Some(file) = crate::view::find_node_file(world, node) {
                places.push(HandPlace {
                    file,
                    span: TextSpan::new(0, 0),
                    at: s2_sql::LineColumn { line: 1, column: 1 },
                    reason,
                });
            }
            continue;
        };
        let mut spans: BTreeSet<TextSpan> = BTreeSet::new();
        for render in &view.renders {
            for symbol in &render.symbols {
                let spells = symbol.kind == s2_lineage::SymbolKind::Column
                    && same_column(&symbol.name, &ctx.old);
                if !spells
                    || matches!(
                        read_targets(
                            ctx,
                            &SymbolRead {
                                render,
                                symbol,
                                renamed_items: &RenamedItems::none(),
                            }
                        ),
                        TargetReads::None
                    )
                {
                    continue;
                }
                let at = match view.find_place(render, symbol.at) {
                    Place::Written(at) | Place::Jinja(at) => at,
                    Place::Nowhere => TextSpan::new(0, 0),
                };
                spans.insert(at);
            }
        }
        for span in spans {
            places.push(HandPlace {
                file: view.path.clone(),
                span,
                at: view.template.line_column(span.start),
                reason: reason.clone(),
            });
        }
    }
    places
}

/// A change that leaves the file reads the saved project: a model it reads again must
/// be saved.
fn refuse_unsaved_files(
    ctx: &Context,
    touched: &[&ProjectNode],
) -> Result<(), Refusal> {
    let files = touched.iter().filter_map(|node| node.file_path.as_ref());
    let yaml = ctx
        .cascade
        .relations
        .iter()
        .filter_map(|column| ctx.world.project.snapshot.nodes.get(&column.node))
        .filter(|node| find_package(ctx.world, node).is_none())
        .filter_map(|node| node.yaml_path.as_ref());
    for file in files.chain(yaml) {
        if ctx.world.unsaved.contains(file) {
            return Err(Refusal::Unsaved { file: file.clone() });
        }
    }
    Ok(())
}

fn refuse_models_with_errors(
    ctx: &Context,
    touched: &[&ProjectNode],
) -> Result<(), Refusal> {
    for node in touched {
        let Some(view) = ctx.world.find_view(&node.id) else {
            continue;
        };
        if let Some(line) = find_error_line(&view, Ambiguity::Error) {
            return Err(Refusal::FileError {
                file: view.path.clone(),
                line,
            });
        }
    }
    Ok(())
}

/// Whether a name that could be a column of two tables is an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ambiguity {
    Error,
    /// For the change that writes the table names.
    Allowed,
}

/// What stops a model from being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelFault {
    /// It does not render, parse or trace.
    NotTraced,
    Issue(s2_lineage::IssueKind),
}

/// The first error of a model and the line it is on.
pub(crate) fn find_error(
    view: &ModelView,
    ambiguity: Ambiguity,
) -> Option<(ModelFault, u64)> {
    let traced = view.lineage.status == s2_graph::NodeStatus::Traced;
    if !traced || view.renders.is_empty() {
        return Some((ModelFault::NotTraced, 1));
    }
    for render in &view.renders {
        let errors = render.lineage.issues.iter().find(|issue| {
            use s2_lineage::IssueKind::*;
            match issue.kind {
                UnknownColumn | UnknownRelation | UnsupportedSyntax => true,
                AmbiguousColumn => ambiguity == Ambiguity::Error,
                _ => false,
            }
        });
        if let Some(issue) = errors {
            let at = s2_sql::locate_span(&render.compiled, issue.at);
            let line = at.map_or(1, |at| match render.find_template_location(at) {
                TemplateLocation::Exact(span) => {
                    view.template.line_column(span.start).line
                }
                TemplateLocation::InsideMacroCall { call } => {
                    view.template.line_column(call.start).line
                }
                TemplateLocation::Injected => 1,
            });
            return Some((ModelFault::Issue(issue.kind), line));
        }
    }
    None
}

/// The line of the first error of a model: it does not render, parse or trace, or
/// the lineage found a name it cannot resolve.
pub(crate) fn find_error_line(view: &ModelView, ambiguity: Ambiguity) -> Option<u64> {
    find_error(view, ambiguity).map(|(_, line)| line)
}

/// A name read through a relation whose columns are not known could be the column.
fn refuse_unknown_reads(
    ctx: &Context,
    touched: &[&ProjectNode],
) -> Result<(), Refusal> {
    for node in touched {
        let Some(view) = ctx.world.find_view(&node.id) else {
            continue;
        };
        for render in &view.renders {
            let read = render
                .lineage
                .unknown_column_reads
                .iter()
                .find(|read| same_column(&read.column, &ctx.old));
            if let Some(read) = read {
                return Err(Refusal::ColumnsNotDeclared {
                    model: node.name.clone(),
                    relation: format!(
                        "{}.{}",
                        read.relation.database, read.relation.table
                    ),
                });
            }
        }
    }
    Ok(())
}

/// What the edits of one model are, before they are proven.
struct ModelScan<'w> {
    node: &'w ProjectNode,
    path: PathBuf,
    template: SqlText,
    edits: Vec<Edit>,
    /// A call that renders a read of the column, by its place in the template.
    calls: BTreeMap<TextSpan, CallScan>,
    /// Places the model has to have changed by hand.
    by_hand: Vec<HandPlace>,
    /// The places of the old name that the by-hand places stand for, in other files.
    named_elsewhere: Vec<(PathBuf, TextSpan)>,
    /// The names in `using ( )` that the model has to have written with `on`.
    usings: Vec<UsingPlace>,
    stars: Stars,
}

/// Whether a `*` of the file is written out, which moves what the names of the query read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stars {
    Kept,
    WrittenOut,
}

struct UsingPlace {
    name: String,
    at: TextSpan,
}

struct CallScan {
    /// The string arguments that spell the name, as edits.
    candidates: Vec<Edit>,
    state: Candidates,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Candidates {
    /// The arguments are edited, as far as rendering has not shown otherwise.
    Edited,
    /// Rendering did not prove them: the call is left to change by hand.
    Dropped,
}

/// An edit of one place: the span in the template and what stands there after.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Spec {
    span: TextSpan,
    text: String,
    reason: Option<String>,
}

/// What a name at one place stands for in one rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meaning {
    /// A column that gets the new name.
    Renamed,
    Other,
}

struct Reading {
    meaning: Meaning,
    specs: Option<Vec<Spec>>,
}

fn scan_model<'w>(
    ctx: &Context<'w>,
    node: &'w ProjectNode,
) -> Result<ModelScan<'w>, Refusal> {
    let view = ctx.world.find_view(&node.id);
    let (path, template) = match &view {
        Some(view) => (view.path.clone(), view.template.clone()),
        None => (PathBuf::new(), SqlText::new("")),
    };
    let mut scan = ModelScan {
        node,
        path,
        template,
        edits: Vec::new(),
        calls: BTreeMap::new(),
        by_hand: Vec::new(),
        named_elsewhere: Vec::new(),
        usings: Vec::new(),
        stars: Stars::Kept,
    };
    let Some(view) = view else {
        return Ok(scan);
    };
    let mut places: BTreeMap<TextSpan, Vec<Reading>> = BTreeMap::new();
    let mut call_reads: BTreeSet<TextSpan> = BTreeSet::new();
    for render in &view.renders {
        let renamed_items = RenamedItems::gather(ctx, &view, render);
        for symbol in &render.symbols {
            let spells = matches!(
                symbol.kind,
                s2_lineage::SymbolKind::Column | s2_lineage::SymbolKind::ColumnAlias
            ) && same_column(&symbol.name, &ctx.old);
            if !spells {
                continue;
            }
            let read = SymbolRead {
                render,
                symbol,
                renamed_items: &renamed_items,
            };
            let meaning = match read_targets(ctx, &read) {
                TargetReads::All => Meaning::Renamed,
                TargetReads::None => Meaning::Other,
                TargetReads::Some => {
                    if let Place::Written(at) = view.find_place(render, symbol.at) {
                        scan.by_hand
                            .push(describe_mixed_read(ctx, render, &scan, symbol, at));
                        if render
                            .syntax
                            .usings
                            .iter()
                            .any(|using| using.at == symbol.at)
                        {
                            scan.usings.push(UsingPlace {
                                name: symbol.name.clone(),
                                at,
                            });
                        }
                    }
                    Meaning::Other
                }
            };
            match view.find_place(render, symbol.at) {
                Place::Written(at) => {
                    let specs = match meaning {
                        Meaning::Renamed => {
                            plan_symbol_edit(ctx, &view, render, symbol.at, at)?
                        }
                        Meaning::Other => None,
                    };
                    places
                        .entry(at)
                        .or_default()
                        .push(Reading { meaning, specs });
                }
                Place::Jinja(call) if meaning == Meaning::Renamed => {
                    call_reads.insert(call);
                }
                _ => {}
            }
        }
    }
    scan_named_here(ctx, &view, &mut scan, &mut places)?;
    for (at, readings) in places {
        let all_read = readings
            .iter()
            .all(|reading| reading.meaning == Meaning::Renamed);
        let any_read = readings
            .iter()
            .any(|reading| reading.meaning == Meaning::Renamed);
        if !any_read {
            continue;
        }
        let first = readings.first().and_then(|reading| reading.specs.clone());
        let same = readings.iter().all(|reading| reading.specs == first);
        match (all_read && same, first) {
            (true, Some(specs)) => {
                for spec in specs {
                    scan.edits.push(Edit::replace(
                        scan.path.clone(),
                        &scan.template,
                        spec.span,
                        &spec.text,
                        spec.reason.as_deref(),
                    ));
                }
            }
            _ => scan.by_hand.push(HandPlace {
                file: scan.path.clone(),
                span: at,
                at: scan.template.line_column(at.start),
                reason: format!(
                    "{} is written here, and it does not mean {} in every rendering of this \
                     place. The model has an error at this place until it is changed.",
                    ctx.old, ctx.old
                ),
            }),
        }
    }
    let mut seen: Vec<(TextSpan, String)> = Vec::new();
    scan.edits.retain(|edit| {
        let known = seen
            .iter()
            .any(|(span, text)| *span == edit.span && *text == edit.text);
        if !known {
            seen.push((edit.span, edit.text.clone()));
        }
        !known
    });
    scan_calls(ctx, &mut scan, &call_reads);
    Ok(scan)
}

enum TargetReads {
    /// Every column the name can stand for is renamed.
    All,
    None,
    /// Some are: the name stands for the column in one table and another in the other.
    Some,
}

/// The items of one rendering that carry the new name.
struct RenamedItems(Vec<TextSpan>);

impl RenamedItems {
    fn gather(ctx: &Context, view: &ModelView, render: &RenderView) -> RenamedItems {
        let items = ctx.cascade.find_items(&view.node.id, render.variant);
        RenamedItems(items.to_vec())
    }

    fn none() -> RenamedItems {
        RenamedItems(Vec::new())
    }

    fn contains(&self, item: TextSpan) -> bool {
        self.0.contains(&item)
    }
}

/// A name of one rendering: what it reads is the renamed column when it is a project
/// column that is renamed, or an item of the file that writes it.
struct SymbolRead<'a> {
    render: &'a RenderView<'a>,
    symbol: &'a Symbol,
    renamed_items: &'a RenamedItems,
}

fn read_targets(ctx: &Context, read: &SymbolRead) -> TargetReads {
    let reads: Vec<bool> = read
        .symbol
        .targets
        .iter()
        .map(|target| {
            let single = Symbol {
                targets: vec![target.clone()],
                ..read.symbol.clone()
            };
            match find_symbol_origin(
                ctx.world,
                read.render,
                &single,
                &read.renamed_items.0,
            ) {
                Origin::Project(column) => ctx.cascade.relations.contains(&column),
                Origin::Item(span) => read.renamed_items.contains(span),
                Origin::Unknown => false,
            }
        })
        .collect();
    match (
        reads.iter().all(|read| *read),
        reads.iter().any(|read| *read),
    ) {
        (true, _) if !reads.is_empty() => TargetReads::All,
        (_, true) => TargetReads::Some,
        _ => TargetReads::None,
    }
}

/// A name in `using ( )` of two tables cannot follow a rename of one side.
fn describe_mixed_read(
    ctx: &Context,
    render: &RenderView,
    scan: &ModelScan,
    symbol: &Symbol,
    at: TextSpan,
) -> HandPlace {
    let in_using = render
        .syntax
        .usings
        .iter()
        .any(|using| using.at == symbol.at);
    let ending = "The model has an error at this place until it is changed.";
    let reason = match in_using {
        true => format!(
            "using ({}) needs the column under one name in both tables: write the join with \
             on.",
            render.compiled.slice(symbol.at)
        ),
        false => format!(
            "{} is the renamed column of one table and another column of the other here. \
             {ending}",
            ctx.old
        ),
    };
    HandPlace {
        file: scan.path.clone(),
        span: at,
        at: scan.template.line_column(at.start),
        reason,
    }
}

/// What to write in place of one name of the file that reads the column.
fn plan_symbol_edit(
    ctx: &Context,
    view: &ModelView,
    render: &RenderView,
    compiled: TextSpan,
    ident: TextSpan,
) -> Result<Option<Vec<Spec>>, Refusal> {
    let plain = Spec {
        span: ident,
        text: ctx.new.clone(),
        reason: None,
    };
    let Some(item) = render.syntax.find_item_at(compiled) else {
        return Ok(Some(vec![plain]));
    };
    let keeps = match &item.reader {
        Reader::Model => Some(view.node.name.clone()),
        Reader::Named(name) => Some(name.clone()),
        _ => None,
    };
    match (&item.shape, keeps) {
        (
            ItemShape::Aliased {
                alias,
                bare: Some(bare),
                ..
            },
            _,
        ) if *bare == compiled => {
            let repeats = same_column(render.compiled.slice(*alias), &ctx.new);
            if !repeats {
                return Ok(Some(vec![plain]));
            }
            let whole = TextSpan::new(compiled.start, alias.end);
            Ok(match render.find_template_location(whole) {
                TemplateLocation::Exact(span) => Some(vec![Spec {
                    span,
                    text: ctx.new.clone(),
                    reason: None,
                }]),
                _ => None,
            })
        }
        (ItemShape::Computed, Some(keeps)) => {
            let written = item.find_extent(render.compiled.as_str());
            let TemplateLocation::Exact(place) = render.find_template_location(written)
            else {
                return Err(refuse_item_without_as(view, render, written, ident));
            };
            let name = render.compiled.slice(written).trim().replace('`', "``");
            Ok(Some(vec![
                plain,
                Spec {
                    span: TextSpan::new(place.end, place.end),
                    text: format!(" as `{name}`"),
                    reason: Some(format!("{keeps} keeps its column")),
                },
            ]))
        }
        _ => Ok(Some(vec![plain])),
    }
}

/// An item without an `as` that no `as` can be appended to, where the template writes it
/// across a macro's output: its place, and what to write.
fn refuse_item_without_as(
    view: &ModelView,
    render: &RenderView,
    item: TextSpan,
    read: TextSpan,
) -> Refusal {
    let begins = TextSpan::new(item.start, item.start + 1);
    let at = match render.find_template_location(begins) {
        TemplateLocation::Exact(place) => place,
        _ => read,
    };
    let place = view.template.line_column(at.start);
    Refusal::ItemWithoutAs {
        at: FileLine {
            file: view.path.clone(),
            line: place.line,
            column: place.column,
        },
    }
}

/// The items that name the column where the new name begins: each gains it. A `*` is
/// written out as its columns, this one under the new name.
fn scan_named_here<'w>(
    ctx: &Context<'w>,
    view: &ModelView<'w>,
    scan: &mut ModelScan,
    places: &mut BTreeMap<TextSpan, Vec<Reading>>,
) -> Result<(), Refusal> {
    for render in &view.renders {
        let scanning = Scanning { ctx, view, render };
        for item in ctx.renaming().find_named_items(view, render) {
            let here = Some("the column is named here".to_string());
            let (at, specs) = match &item.shape {
                ItemShape::Bare { name } => {
                    let Some(span) = scanning.find_written(scan, *name) else {
                        continue;
                    };
                    let written = render.compiled.slice(*name);
                    let spec = Spec {
                        span,
                        text: format!("{written} as {}", ctx.new),
                        reason: here,
                    };
                    (span, vec![spec])
                }
                ItemShape::Aliased { alias, bare, .. } => {
                    let repeats = bare.is_some_and(|bare| {
                        same_column(render.compiled.slice(bare), &ctx.new)
                    });
                    let (target, text) = match (repeats, bare) {
                        (true, Some(bare)) => {
                            (TextSpan::new(bare.end, alias.end), String::new())
                        }
                        _ => (*alias, ctx.new.clone()),
                    };
                    let Some(span) = scanning.find_written(scan, target) else {
                        continue;
                    };
                    (
                        span,
                        vec![Spec {
                            span,
                            text,
                            reason: None,
                        }],
                    )
                }
                ItemShape::Computed => {
                    let written = item.find_extent(render.compiled.as_str());
                    let Some(span) = scanning.find_written(scan, written) else {
                        continue;
                    };
                    let end = TextSpan::new(span.end, span.end);
                    let text = format!(" as {}", ctx.new);
                    (
                        end,
                        vec![Spec {
                            span: end,
                            text,
                            reason: here,
                        }],
                    )
                }
                ItemShape::Wildcard => {
                    let (span, text) = scanning.plan_written_out(scan, item)?;
                    scan.stars = Stars::WrittenOut;
                    let spec = Spec {
                        span,
                        text,
                        reason: Some(WRITTEN_OUT.to_string()),
                    };
                    (span, vec![spec])
                }
            };
            places.insert(
                at,
                vec![Reading {
                    meaning: Meaning::Renamed,
                    specs: Some(specs),
                }],
            );
        }
    }
    Ok(())
}

/// One rendering of a model that is scanned for the places of the new name.
struct Scanning<'a, 'w> {
    ctx: &'a Context<'w>,
    view: &'a ModelView<'w>,
    render: &'a RenderView<'w>,
}

impl Scanning<'_, '_> {
    /// Where a name of the rendering is written in the template. A name that a macro
    /// writes is left to change by hand: the macro's text is not the file's to change.
    fn find_written(&self, scan: &mut ModelScan, name: TextSpan) -> Option<TextSpan> {
        match self.view.find_place(self.render, name) {
            Place::Written(span) => Some(span),
            Place::Jinja(call) => {
                if !scan.by_hand.iter().any(|place| place.span == call) {
                    let reason = describe_call_by_hand(self.ctx, scan, call, false);
                    scan.by_hand.push(by_hand_place(scan, call, reason.0));
                    scan.named_elsewhere.extend(reason.1);
                }
                None
            }
            Place::Nowhere => None,
        }
    }

    /// What to write in place of a `*` that returns the column where the new name
    /// begins: the columns it stands for, this one under the new name.
    fn plan_written_out(
        &self,
        scan: &ModelScan,
        item: &Item,
    ) -> Result<(TextSpan, String), Refusal> {
        let Scanning { ctx, view, render } = *self;
        let refuse = |at: usize, why: String| {
            let place = scan.template.line_column(at);
            Refusal::StarToWrite {
                name: ctx.old.clone(),
                at: FileLine {
                    file: scan.path.clone(),
                    line: place.line,
                    column: place.column,
                },
                why,
            }
        };
        let star = match view.find_place(render, item.span) {
            Place::Written(star) => star,
            Place::Jinja(call) => {
                return Err(refuse(call.start, crate::star::STAR_BY_MACRO.to_string()));
            }
            Place::Nowhere => return Err(Refusal::NoName),
        };
        let columns =
            find_star_columns(ctx.world, render, item.span).map_err(|why| {
                refuse(star.start, crate::refusal::describe_refusal(&why))
            })?;
        let renaming = StarRename {
            column: &ctx.old,
            new: &ctx.new,
        };
        let at = StarAt {
            view,
            render,
            item,
            star,
        };
        Ok(at.write_columns(&columns, Some(renaming)))
    }
}

/// The calls that render a read of the column: their string arguments that spell it
/// are candidates, and a call without one is left to change by hand.
fn scan_calls(ctx: &Context, scan: &mut ModelScan, reads: &BTreeSet<TextSpan>) {
    let text = scan.template.as_str().to_string();
    let tags = scan_jinja(&text).tags;
    for call in reads {
        if is_snapshot_block(scan.template.slice(*call)) {
            scan.by_hand.push(describe_snapshot_read(ctx, scan, *call));
            continue;
        }
        let mut candidates = Vec::new();
        for tag in tags.iter().filter(|tag| call.contains(tag.span)) {
            for called in &tag.calls {
                for argument in &called.arguments {
                    let CallArgument::Text { value, at } = argument else {
                        continue;
                    };
                    if same_column(value, &ctx.old) {
                        let reason = format!("argument of {}", called.name);
                        candidates.push(Edit::replace(
                            scan.path.clone(),
                            &scan.template,
                            *at,
                            &ctx.new,
                            Some(&reason),
                        ));
                    }
                }
            }
        }
        if candidates.is_empty() {
            let reason = describe_call_by_hand(ctx, scan, *call, false);
            scan.by_hand.push(by_hand_place(scan, *call, reason.0));
            scan.named_elsewhere.extend(reason.1);
        }
        scan.calls.insert(
            *call,
            CallScan {
                candidates,
                state: Candidates::Edited,
            },
        );
    }
}

fn is_snapshot_block(text: &str) -> bool {
    let inner = text
        .trim_start()
        .trim_start_matches("{%")
        .trim_start_matches('-');
    inner.trim_start().starts_with("snapshot ")
}

/// The select of a snapshot is rendered as one block: the whole block stands for the
/// place, shown where it first spells the name.
fn describe_snapshot_read(
    ctx: &Context,
    scan: &ModelScan,
    call: TextSpan,
) -> HandPlace {
    let text = scan.template.as_str();
    let end = text[call.end..]
        .find("endsnapshot")
        .and_then(|at| {
            text[call.end + at..]
                .find("%}")
                .map(|close| call.end + at + close + 2)
        })
        .unwrap_or(text.len());
    let block = TextSpan::new(call.start, end);
    let first = find_words(scan.template.slice(block), &ctx.old)
        .first()
        .map_or(block.start, |offset| block.start + offset);
    HandPlace {
        file: scan.path.clone(),
        span: block,
        at: scan.template.line_column(first),
        reason: format!(
            "{} is a snapshot and reads {} here: dbt S2 does not change the select of a \
             snapshot. The snapshot has an error at this place until it is changed.",
            scan.node.name, ctx.old
        ),
    }
}

fn by_hand_place(scan: &ModelScan, call: TextSpan, reason: String) -> HandPlace {
    HandPlace {
        file: scan.path.clone(),
        span: call,
        at: scan.template.line_column(call.start),
        reason,
    }
}

/// The sentence for a call that writes the name, and where the name stands in the
/// macro it calls.
fn describe_call_by_hand(
    ctx: &Context,
    scan: &ModelScan,
    call: TextSpan,
    tried: bool,
) -> (String, Vec<(PathBuf, TextSpan)>) {
    let text = scan.template.slice(call).to_string();
    let first_line = text.lines().next().unwrap_or("").trim_end().to_string();
    let written = match first_line.len() < text.trim_end().len() {
        true => format!("{first_line} …"),
        false => text.trim().to_string(),
    };
    let called = scan_jinja(&text)
        .tags
        .iter()
        .flat_map(|tag| tag.calls.first().map(|call| call.name.clone()))
        .next();
    let ending = "The model has an error at this place until it is changed.";
    let old = &ctx.old;
    if tried {
        return (
            format!(
                "{written} writes {old} here, and changing its argument does not give what \
                 it gave before. {ending}"
            ),
            Vec::new(),
        );
    }
    if !find_words(&text, old).is_empty() {
        return (
            format!(
                "{written} writes {old} here, and the name is in its arguments, where dbt \
                 S2 does not change it. {ending}"
            ),
            Vec::new(),
        );
    }
    let definition = called.as_ref().and_then(|name| {
        find_macro_definitions(ctx.world)
            .into_iter()
            .find(|found| found.name == *name)
    });
    let Some(definition) = definition else {
        let set = find_set_spellings(scan.template.as_str(), old);
        if let Some(first) = set.first() {
            let place = scan.template.line_column(first.start);
            return (
                format!(
                    "{written} writes {old} here, and the name stands in the {{% set %}} at \
                     {}:{}:{}. {ending}",
                    scan.path.display(),
                    place.line,
                    place.column
                ),
                set.iter().map(|span| (scan.path.clone(), *span)).collect(),
            );
        }
        return (
            format!(
                "{written} writes {old} here, and the name is not in this file. {ending}"
            ),
            Vec::new(),
        );
    };
    let body = ctx
        .world
        .files
        .read_file(&definition.file)
        .unwrap_or_default();
    let inside = body
        .get(definition.whole.start..definition.whole.end)
        .unwrap_or_default();
    match find_words(inside, old).first() {
        Some(offset) => {
            let at = definition.whole.start + offset;
            let place = SqlText::new(&body).line_column(at);
            let named = TextSpan::new(at, at + old.len());
            (
                format!(
                    "{written} writes {old} here, and the name is not in this file: it stands \
                     in {}:{}:{}. {ending}",
                    definition.file.display(),
                    place.line,
                    place.column
                ),
                vec![(definition.file.clone(), named)],
            )
        }
        None => (
            format!(
                "{written} writes {old} here, and the name is not in this file: the macro {} \
                 builds it. {ending}",
                definition.name
            ),
            Vec::new(),
        ),
    }
}

/// The whole-word places of the name inside the `{% set %}` tags of a template.
fn find_set_spellings(template: &str, old: &str) -> Vec<TextSpan> {
    let mut found = Vec::new();
    for tag in scan_jinja(template).tags {
        let inner = template[tag.inner.start..tag.inner.end].trim_start();
        if tag.kind != s2_draft::TagKind::Statement || !inner.starts_with("set ") {
            continue;
        }
        for at in find_words(&template[tag.span.start..tag.span.end], old) {
            let start = tag.span.start + at;
            found.push(TextSpan::new(start, start + old.len()));
        }
    }
    found
}

/// Renders every touched model again with the edits, and keeps the arguments of calls
/// only where that proves.
fn prove_models(
    ctx: &mut Context,
    scans: &mut [ModelScan],
    changes: &mut ChangeSet,
) -> Result<(), Refusal> {
    let proof_changes = ChangeSet {
        renamed_columns: changes.renamed_columns.clone(),
        renamed_names: changes.renamed_names.clone(),
        ..ChangeSet::new(String::new(), Proof::ReadAgain { models: 0 })
    };
    let mut check = prepare_check(ctx.world, &proof_changes);
    for scan in scans.iter() {
        let hand: Vec<TextSpan> = scan.by_hand.iter().map(|place| place.span).collect();
        check.by_hand.insert(scan.path.clone(), hand);
        if scan.stars == Stars::WrittenOut {
            check.written_out.insert(scan.path.clone());
        }
    }
    let mut proven = 0;
    for scan in scans.iter_mut() {
        let mut found = Vec::new();
        for _ in 0..MAX_RENDERS_PER_FILE {
            found = verify_scan(&mut check, scan);
            if found.is_empty() {
                break;
            }
            let culprits = find_culprit_calls(scan, &found);
            if culprits.is_empty() {
                break;
            }
            for call in culprits {
                drop_call(ctx, scan, call);
            }
        }
        proven += 1;
        if let Some(first) = found.first() {
            return Err(refuse_scan(scan, first));
        }
        changes.edits.extend(scan.edits.iter().cloned());
        for call in scan
            .calls
            .values()
            .filter(|call| call.state == Candidates::Edited)
        {
            changes.edits.extend(call.candidates.iter().cloned());
        }
        changes.by_hand.extend(scan.by_hand.iter().cloned());
    }
    changes.proof = Proof::ReadAgain { models: proven };
    Ok(())
}

/// A model whose join is left to change by hand with `using ( )` and whose columns change
/// with it says so, where the difference only says that they changed.
fn refuse_scan(scan: &ModelScan, difference: &Difference) -> Refusal {
    if let DifferenceKind::Outputs { .. } = difference.kind
        && let Some(using) = scan.usings.first()
    {
        let at = scan.template.line_column(using.at.start);
        return Refusal::UsingUnderStar {
            model: scan.node.name.clone(),
            name: using.name.clone(),
            at: FileLine {
                file: scan.path.clone(),
                line: at.line,
                column: at.column,
            },
        };
    }
    refuse_difference(difference)
}

fn verify_scan(check: &mut Check, scan: &ModelScan) -> Vec<Difference> {
    let mut edits = scan.edits.clone();
    for call in scan
        .calls
        .values()
        .filter(|call| call.state == Candidates::Edited)
    {
        edits.extend(call.candidates.iter().cloned());
    }
    let hand: Vec<TextSpan> = scan.by_hand.iter().map(|place| place.span).collect();
    check.edits.insert(scan.path.clone(), edits);
    check.by_hand.insert(scan.path.clone(), hand);
    verify_model(check, scan.node, None)
}

/// The calls with an argument edit that a difference stands in.
fn find_culprit_calls(scan: &ModelScan, found: &[Difference]) -> Vec<TextSpan> {
    let causes: Vec<&Difference> = found
        .iter()
        .filter(|difference| !difference.kind.follows())
        .collect();
    let found: Vec<&Difference> = match causes.is_empty() {
        true => found.iter().collect(),
        false => causes,
    };
    let mut edits = scan.edits.clone();
    for call in scan
        .calls
        .values()
        .filter(|call| call.state == Candidates::Edited)
    {
        edits.extend(call.candidates.iter().cloned());
    }
    let mut culprits = Vec::new();
    for (call, details) in &scan.calls {
        if details.state == Candidates::Dropped || details.candidates.is_empty() {
            continue;
        }
        let shifted = shift_call(*call, &edits);
        let hit = found.iter().any(|difference| {
            shifted.start <= difference.span.start
                && difference.span.start <= shifted.end
        });
        if hit {
            culprits.push(*call);
        }
    }
    if culprits.is_empty() && found.iter().any(|difference| difference.span.is_empty())
    {
        culprits.extend(
            scan.calls
                .iter()
                .filter(|(_, call)| {
                    call.state == Candidates::Edited && !call.candidates.is_empty()
                })
                .map(|(span, _)| *span),
        );
    }
    culprits
}

fn shift_call(call: TextSpan, edits: &[Edit]) -> TextSpan {
    let mut start = call.start as isize;
    let mut end = call.end as isize;
    for edit in edits {
        let delta = edit.text.len() as isize - edit.span.len() as isize;
        if edit.span.end <= call.start {
            start += delta;
            end += delta;
        } else if edit.span.start >= call.start && edit.span.end <= call.end {
            end += delta;
        }
    }
    TextSpan::new(start.max(0) as usize, end.max(start).max(0) as usize)
}

fn drop_call(ctx: &Context, scan: &mut ModelScan, call: TextSpan) {
    let Some(details) = scan.calls.get_mut(&call) else {
        return;
    };
    details.state = Candidates::Dropped;
    let reason = describe_call_by_hand(ctx, scan, call, true);
    scan.by_hand.push(by_hand_place(scan, call, reason.0));
}

/// Every place of the column in the YAML files of the renamed columns, and in the
/// `config()` calls.
fn scan_yaml(ctx: &Context, changes: &mut ChangeSet) {
    let world = ctx.world;
    let mut looked_at: Vec<(PathBuf, TextSpan)> = Vec::new();
    let mut edits: Vec<Edit> = Vec::new();
    let renamed = &ctx.cascade.relations;
    for column in renamed {
        let Some(node) = world.project.snapshot.nodes.get(&column.node) else {
            continue;
        };
        if find_package(world, node).is_some() {
            continue;
        }
        let old = find_written_name(world, column).unwrap_or(ctx.old.clone());
        if let Some(yaml_path) = &node.yaml_path
            && let Some(text) = world.files.read_file(yaml_path)
        {
            scan_yaml_entry(
                node,
                yaml_path,
                &text,
                &old,
                &ctx.new,
                &mut edits,
                &mut looked_at,
            );
        }
        if has_template(node)
            && let Some(path) = &node.file_path
            && let Some(text) = world.files.read_file(path)
        {
            scan_config_call(path, &text, &old, &ctx.new, &mut edits);
        }
    }
    for file in world.files.list_files() {
        if !crate::yaml::is_yaml_file(&file) {
            continue;
        }
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        let yaml = YamlText::new(&text);
        let sql = SqlText::new(&text);
        for test in yaml.find_relationships() {
            let Some(field) = &test.field else { continue };
            for column in renamed {
                let Some(node) = world.project.snapshot.nodes.get(&column.node) else {
                    continue;
                };
                if !points_at(&test.to, node)
                    || !same_column(&field.name, &column.column)
                {
                    continue;
                }
                edits.push(Edit::replace(
                    file.clone(),
                    &sql,
                    field.span,
                    &ctx.new,
                    Some("relationships test, field"),
                ));
            }
        }
    }
    edits.sort_by_key(|edit| (edit.file.clone(), edit.span.start));
    edits.dedup_by(|left, right| left.file == right.file && left.span == right.span);
    let looks: Vec<LookPlace> = looked_at
        .into_iter()
        .filter(|(file, span)| {
            !edits
                .iter()
                .any(|edit| edit.file == *file && edit.span.contains(*span))
        })
        .filter_map(|(file, span)| {
            let text = world.files.read_file(&file)?;
            let sql = SqlText::new(&text);
            let at = sql.line_column(span.start);
            let line = text
                .lines()
                .nth(at.line as usize - 1)
                .unwrap_or("")
                .trim()
                .to_string();
            Some(LookPlace {
                file,
                span,
                at,
                text: line,
                reason: None,
            })
        })
        .collect();
    changes.edits.extend(edits);
    changes.look_at.extend(looks);
}

/// Whether the `to:` of a test names the node.
pub(crate) fn points_at(target: &TestTarget, node: &ProjectNode) -> bool {
    match target {
        TestTarget::Model(name) => has_template(node) && node.name == *name,
        TestTarget::Source(source, table) => {
            node.kind == NodeKind::Source
                && display_node(node) == format!("{source}.{table}")
        }
    }
}

fn scan_yaml_entry(
    node: &ProjectNode,
    path: &Path,
    text: &str,
    old: &str,
    new: &str,
    edits: &mut Vec<Edit>,
    looked_at: &mut Vec<(PathBuf, TextSpan)>,
) {
    let yaml = YamlText::new(text);
    let sql = SqlText::new(text);
    let entry = match has_template(node) {
        true => yaml
            .find_entry("models", &node.name)
            .or_else(|| yaml.find_entry("snapshots", &node.name)),
        false => crate::verify::find_source_table(&yaml, &node.id, &node.name),
    };
    let Some(entry) = entry else {
        return;
    };
    let columns = yaml.find_columns(entry.clone());
    if let Some(declared) = find_column_entry(&columns, old) {
        edits.push(Edit::replace(
            path.to_path_buf(),
            &sql,
            declared.name_span,
            new,
            Some("column"),
        ));
    }
    for item in yaml.find_key_items(entry.clone()) {
        if same_column(&item.name, old) {
            let reason = match item.key.as_str() {
                "indexes" => "index columns",
                "constraints" => "constraint columns",
                other => other,
            };
            edits.push(Edit::replace(
                path.to_path_buf(),
                &sql,
                item.span,
                new,
                Some(reason),
            ));
        }
    }
    for span in yaml.find_word_places(entry, old) {
        looked_at.push((path.to_path_buf(), span));
    }
}

fn scan_config_call(
    path: &Path,
    text: &str,
    old: &str,
    new: &str,
    edits: &mut Vec<Edit>,
) {
    let sql = SqlText::new(text);
    for key in crate::yaml::KEY_SETTINGS {
        let Some(span) = s2_lint::locate_config_call_setting(text, key, Some(old))
        else {
            continue;
        };
        if same_column(sql.slice(span), old) {
            let reason = format!("{key} in config()");
            edits.push(Edit::replace(
                path.to_path_buf(),
                &sql,
                span,
                new,
                Some(&reason),
            ));
        }
    }
    for item in crate::yaml::find_config_items(text) {
        if item.key == "indexes" && same_column(&item.name, old) {
            edits.push(Edit::replace(
                path.to_path_buf(),
                &sql,
                item.span,
                new,
                Some("indexes in config()"),
            ));
        }
    }
}

fn check_stale(ctx: &Context, changes: &ChangeSet) -> Result<(), Refusal> {
    let check = prepare_check(ctx.world, changes);
    let stale = crate::listed::check_listed_names(&check);
    match stale.first() {
        Some(first) => Err(refuse_difference(first)),
        None => Ok(()),
    }
}

/// The model that names the column, its YAML file, then the other files by path.
fn sort_edits(ctx: &Context, changes: &mut ChangeSet) {
    let world = ctx.world;
    let node = world.project.snapshot.nodes.get(ctx.start.node());
    let model_file = node.and_then(|node| node.file_path.clone());
    let yaml_file = node.and_then(|node| node.yaml_path.clone());
    let rank = |file: &PathBuf| -> u8 {
        if Some(file) == model_file.as_ref() && node.is_some_and(has_template) {
            0
        } else if Some(file) == yaml_file.as_ref() {
            1
        } else {
            2
        }
    };
    changes
        .edits
        .sort_by_key(|edit| (rank(&edit.file), edit.file.clone(), edit.span.start));
    changes
        .by_hand
        .sort_by_key(|place| (place.file.clone(), place.span.start));
    changes
        .look_at
        .sort_by_key(|place| (place.file.clone(), place.span.start));
}

/// A model built incrementally keeps its table, and its old column.
fn gather_notes(ctx: &Context, changes: &mut ChangeSet) {
    let mut notes = Vec::new();
    for renamed in &changes.renamed_columns {
        if renamed.holder != ColumnHolder::Relation {
            continue;
        }
        let Some(node) = ctx.world.project.snapshot.nodes.get(&renamed.column.node)
        else {
            continue;
        };
        let old =
            find_written_name(ctx.world, &renamed.column).unwrap_or(ctx.old.clone());
        match (node.kind, node.config.materialization) {
            (NodeKind::Model | NodeKind::Snapshot, Materialization::Incremental) => {
                notes.push(format!(
                    "{} is built incrementally and its table still has {old}: build it once \
                     with --full-refresh.",
                    node.name
                ));
            }
            (NodeKind::Source, _) => {
                notes.push(format!(
                    "{} is a table of the warehouse and still has {old}: rename the column \
                     there too.",
                    display_node(node)
                ));
            }
            _ => {}
        }
    }
    changes.notes = notes;
}

/// Every whole-word place of the name in the project that no edit and no listed place
/// covers: another column where a traced model or a YAML key says so, else a place
/// to look at.
fn count_other_places(ctx: &Context, changes: &mut ChangeSet) {
    let mut named: Vec<(PathBuf, TextSpan)> = Vec::new();
    for place in &changes.look_at {
        named.push((place.file.clone(), place.span));
    }
    for edit in &changes.edits {
        named.push((edit.file.clone(), edit.span));
    }
    for place in &changes.by_hand {
        named.push((place.file.clone(), place.span));
    }
    for (file, span) in changes_named_elsewhere(ctx, changes) {
        named.push((file, span));
    }
    let reach = Reach::gather(ctx.world, ctx.start.node(), &ctx.cascade.relations);
    let mut count = 0;
    let mut looks = Vec::new();
    for file in ctx.world.files.list_files() {
        let yaml = is_yaml_file(&file);
        if !yaml && file.extension().is_none_or(|ext| ext != "sql") {
            continue;
        }
        let Some(text) = ctx.world.files.read_file(&file) else {
            continue;
        };
        let open: Vec<TextSpan> = find_words(&text, &ctx.old)
            .into_iter()
            .map(|at| TextSpan::new(at, at + ctx.old.len()))
            .filter(|span| {
                !named
                    .iter()
                    .any(|(other, taken)| *other == file && taken.contains(*span))
            })
            .collect();
        if open.is_empty() {
            continue;
        }
        let (known, reason) = match yaml {
            true => (find_yaml_other_columns(ctx, &file, &text), None),
            false => find_sql_other_columns(ctx, &file, &text),
        };
        let sql = SqlText::new(&text);
        for span in open {
            let is_known = known.iter().any(|known| known.contains(span));
            match is_known || !reach.contains_place(&file, &text, span) {
                true => count += 1,
                false => looks.push(crate::model::look_place(
                    &file,
                    &sql,
                    span,
                    reason.clone(),
                )),
            }
        }
    }
    changes.look_at.extend(looks);
    changes
        .look_at
        .sort_by_key(|place| (place.file.clone(), place.span.start));
    changes.other_places = Some(OtherPlaces {
        name: ctx.old.clone(),
        count,
    });
}

fn keeps_old_name(ctx: &Context, node: &ProjectNode) -> bool {
    !ctx.cascade
        .relations
        .contains(&ColumnId::new(&node.id, &ctx.old))
}

/// The places of a YAML file where a key says the name is a column of a model or
/// source that keeps it: a column entry, a key setting, the `field` of a
/// relationships test.
fn find_yaml_other_columns(ctx: &Context, file: &Path, text: &str) -> Vec<TextSpan> {
    let world = ctx.world;
    let yaml = YamlText::new(text);
    let mut known = Vec::new();
    for node in world.project.snapshot.enabled_nodes() {
        let own_file = node.yaml_path.as_deref() == Some(file)
            && find_package(world, node).is_none();
        if !own_file || !keeps_old_name(ctx, node) {
            continue;
        }
        let entry = match node.kind {
            NodeKind::Model | NodeKind::Snapshot => yaml
                .find_entry("models", &node.name)
                .or_else(|| yaml.find_entry("snapshots", &node.name)),
            NodeKind::Seed => yaml.find_entry("seeds", &node.name),
            NodeKind::Source => {
                crate::verify::find_source_table(&yaml, &node.id, &node.name)
            }
        };
        let Some(entry) = entry else {
            continue;
        };
        for column in yaml.find_columns(entry.clone()) {
            if same_column(&column.name, &ctx.old) {
                known.push(column.name_span);
            }
        }
        for item in yaml.find_key_items(entry) {
            if same_column(&item.name, &ctx.old) {
                known.push(item.span);
            }
        }
    }
    for test in yaml.find_relationships() {
        let Some(field) = &test.field else { continue };
        let other = same_column(&field.name, &ctx.old)
            && world
                .project
                .snapshot
                .enabled_nodes()
                .any(|node| points_at(&test.to, node) && keeps_old_name(ctx, node));
        if other {
            known.push(field.span);
        }
    }
    known
}

/// The places of a `.sql` file where a traced model reads or names another column,
/// and why the others are not known.
fn find_sql_other_columns(
    ctx: &Context,
    file: &Path,
    text: &str,
) -> (Vec<TextSpan>, Option<String>) {
    let view = ctx.world.find_view_of_file(file);
    let reason = match &view {
        Some(view) => {
            let traced = view.lineage.status == s2_graph::NodeStatus::Traced
                && !view.renders.is_empty();
            if traced {
                return (find_model_other_columns(ctx, view), None);
            }
            "This model has an error, so what the name means here is not known."
        }
        None if defines_macro(text) => {
            "This file defines a macro. What the name means here depends on where the \
             macro is called."
        }
        None if file.starts_with("tests") => {
            "This file is a singular test. dbt S2 does not trace tests, so what the name \
             means here is not known."
        }
        None if file.starts_with("analyses") => {
            "This file is an analysis. dbt S2 does not trace analyses, so what the name \
             means here is not known."
        }
        None => {
            "This file is not a model that dbt S2 traces, so what the name means here is \
             not known."
        }
    };
    (Vec::new(), Some(reason.to_string()))
}

fn defines_macro(text: &str) -> bool {
    scan_jinja(text).tags.iter().any(|tag| {
        tag.block_role == s2_draft::BlockRole::Opens
            && matches!(tag.block_word.as_deref(), Some("macro" | "test"))
    })
}

/// The places where a traced model reads another column of that name, names a column
/// of its own that keeps it, or a Jinja call renders only such reads.
fn find_model_other_columns(ctx: &Context, view: &ModelView) -> Vec<TextSpan> {
    let mut known = Vec::new();
    let mut other_calls: BTreeSet<TextSpan> = BTreeSet::new();
    let mut renamed_calls: BTreeSet<TextSpan> = BTreeSet::new();
    for render in &view.renders {
        let renamed_items = RenamedItems::gather(ctx, view, render);
        for symbol in &render.symbols {
            let spells = symbol.kind == s2_lineage::SymbolKind::Column
                && same_column(&symbol.name, &ctx.old)
                && !symbol.targets.is_empty();
            if !spells {
                continue;
            }
            let read = SymbolRead {
                render,
                symbol,
                renamed_items: &renamed_items,
            };
            let other = matches!(read_targets(ctx, &read), TargetReads::None);
            match (view.find_place(render, symbol.at), other) {
                (Place::Written(at), true) => known.push(at),
                (Place::Jinja(call), true) => {
                    other_calls.insert(call);
                }
                (Place::Jinja(call), false) => {
                    renamed_calls.insert(call);
                }
                _ => {}
            }
        }
    }
    known.extend(other_calls.difference(&renamed_calls));
    for render in &view.renders {
        let renamed_items = RenamedItems::gather(ctx, view, render);
        for item in &render.syntax.items {
            let ItemShape::Aliased { alias, .. } = &item.shape else {
                continue;
            };
            if same_column(render.compiled.slice(*alias), &ctx.old)
                && !renamed_items.contains(item.span)
                && let Place::Written(at) = view.find_place(render, *alias)
            {
                known.push(at);
            }
        }
    }
    if !keeps_old_name(ctx, view.node) {
        return known;
    }
    for item in crate::yaml::find_config_items(view.template.as_str()) {
        if same_column(&item.name, &ctx.old) {
            known.push(item.span);
        }
    }
    known
}

/// Where the by-hand places say the name stands in other files: the macros' own lines.
fn changes_named_elsewhere(
    ctx: &Context,
    changes: &ChangeSet,
) -> Vec<(PathBuf, TextSpan)> {
    let mut found = Vec::new();
    for place in &changes.by_hand {
        let Some(view) = ctx.world.find_view_of_file(&place.file) else {
            continue;
        };
        let text = view.template.slice(place.span).to_string();
        let called = scan_jinja(&text)
            .tags
            .iter()
            .flat_map(|tag| tag.calls.first().map(|call| call.name.clone()))
            .next();
        let defined = called.as_ref().is_some_and(|called| {
            find_macro_definitions(ctx.world)
                .iter()
                .any(|definition| definition.name == *called)
        });
        if !defined && find_words(&text, &ctx.old).is_empty() {
            for span in find_set_spellings(view.template.as_str(), &ctx.old) {
                found.push((place.file.clone(), span));
            }
        }
        let Some(called) = called else { continue };
        for definition in find_macro_definitions(ctx.world) {
            if definition.name != called {
                continue;
            }
            let body = ctx
                .world
                .files
                .read_file(&definition.file)
                .unwrap_or_default();
            let inside = body
                .get(definition.whole.start..definition.whole.end)
                .unwrap_or_default();
            for offset in find_words(inside, &ctx.old) {
                let at = definition.whole.start + offset;
                found.push((
                    definition.file.clone(),
                    TextSpan::new(at, at + ctx.old.len()),
                ));
            }
        }
    }
    found
}

/// The name an item gives its column.
fn find_item_name(render: &RenderView, item: &Item) -> Option<String> {
    match &item.shape {
        ItemShape::Bare { name } => Some(render.compiled.slice(*name).to_string()),
        ItemShape::Aliased { alias, .. } => {
            Some(render.compiled.slice(*alias).to_string())
        }
        ItemShape::Computed => {
            Some(render.compiled.slice(item.span).trim().to_string())
        }
        ItemShape::Wildcard => None,
    }
}

/// The smallest select that holds the span.
fn find_select_of(render: &RenderView, span: TextSpan) -> Option<TextSpan> {
    render
        .syntax
        .selects
        .iter()
        .filter(|select| select.span.contains(span))
        .min_by_key(|select| select.span.len())
        .map(|select| select.span)
}

/// Rename a column that an item of a CTE or a subquery names, or that a `*` of one passes
/// on: the new name begins there and goes on downstream.
pub(crate) fn plan_file_column_rename(
    world: &World,
    file: &Path,
    old: &str,
    defined: TextSpan,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let view = world.find_view_of_file(file).ok_or(Refusal::NoName)?;
    if let Some(line) = find_error_line(&view, Ambiguity::Error) {
        return Err(Refusal::FileError {
            file: view.path.clone(),
            line,
        });
    }
    check_new_name(new, &COLUMN_USES)?;
    if same_column(old, new) {
        return Err(Refusal::SameName {
            name: old.to_string(),
        });
    }
    let start = Start::Query {
        model: view.node.id.clone(),
        defined,
    };
    let renaming = Renaming {
        world,
        start: &start,
        old,
        new,
    };
    if let Some(render) = view.renders.first()
        && let Some(item) = renaming.find_named_items(&view, render).first()
        && let Some(select) = find_select_of(render, item.span)
    {
        let taken = render.syntax.items.iter().any(|other| {
            find_select_of(render, other.span) == Some(select)
                && find_item_name(render, other)
                    .is_some_and(|name| same_column(&name, new))
        });
        if taken {
            let model = match &item.reader {
                Reader::Named(name) => name.clone(),
                _ => view.node.name.clone(),
            };
            return Err(Refusal::ColumnExists {
                model,
                column: new.to_string(),
            });
        }
    }
    let title = format!(
        "Rename the column {old} to {new} in {}",
        view.path.display()
    );
    plan_from(&renaming, title)
}
