//! The proof: every model that a change touches is rendered and traced again with the
//! edits, against schemas in which the renamed columns carry the new name, and
//! compared with what the project says of it. The comparison knows the renamed
//! columns and the places left to change by hand, and nothing of how the edits were
//! found.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use s2_catalog::{Catalog, RelationKey, SchemaLookup};
use s2_graph::ColumnId;
use s2_lineage::{BaseColumn, ColumnInput, IssueKind, ReadKind, SymbolKind, UsageRole};
use s2_project::{NodeId, ProjectNode, RenderVariant};
use s2_sourcemap::TemplateLocation;
use s2_sql::{LineColumn, SqlText, TextSpan};

use crate::World;
use crate::changes::{ChangeSet, ColumnHolder, Edit, Proof, apply_edits};
use crate::names::{find_words, same_column};
use crate::refusal::{FileLine, Refusal};
use crate::syntax::ItemShape;
use crate::view::{ModelView, RenderView, Symbol, Target, has_template};
use crate::yaml::YamlText;

/// Where and how a model differs after the edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub model: NodeId,
    pub file: PathBuf,
    pub variant: Option<RenderVariant>,
    /// Some differences are of the model as a whole.
    pub stands: Standing,
    /// In the file with the edits applied.
    pub at: LineColumn,
    pub span: TextSpan,
    pub kind: DifferenceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// At the place of `at` in the file.
    AtPlace,
    WholeModel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DifferenceKind {
    NotRendered {
        message: String,
    },
    NotTraced,
    Variants,
    Outputs {
        what: String,
    },
    Schema {
        what: String,
    },
    RowDependencies {
        what: String,
    },
    RelationsRead {
        what: String,
    },
    Issues {
        what: String,
    },
    Unresolved {
        name: String,
    },
    ReadsOther {
        name: String,
        other: String,
    },
    Ambiguous {
        name: String,
        holders: Vec<String>,
    },
    Symbols {
        what: String,
    },
    /// A place in YAML or in `config()` names a column the model does not return.
    NotAColumn {
        name: String,
    },
    /// The model would return two columns of one name.
    DuplicateName {
        name: String,
    },
}

impl DifferenceKind {
    /// What follows from a name that reads otherwise, and does not say where.
    pub fn follows(&self) -> bool {
        matches!(
            self,
            DifferenceKind::Outputs { .. }
                | DifferenceKind::Schema { .. }
                | DifferenceKind::RowDependencies { .. }
                | DifferenceKind::RelationsRead { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The models that were rendered and traced again.
    pub models: usize,
    /// In the order of the files and places.
    pub differences: Vec<Difference>,
}

impl Verdict {
    pub fn is_proven(&self) -> bool {
        self.differences.is_empty()
    }
}

/// A rename of a name inside one file: symbols may spell either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamedName {
    pub file: PathBuf,
    pub old: String,
    pub new: String,
}

/// What the comparison is told.
pub(crate) struct Check<'w> {
    pub world: World<'w>,
    pub renames: BTreeMap<ColumnId, String>,
    pub renamed_names: Vec<RenamedName>,
    pub schemas: Catalog,
    pub edits: BTreeMap<PathBuf, Vec<Edit>>,
    /// The places to change by hand, in the files as read.
    pub by_hand: BTreeMap<PathBuf, Vec<TextSpan>>,
    pub extra_models: Vec<NodeId>,
    /// What the names of the query are compared on.
    pub names: NameCheck,
    /// The files in which a `*` is written out: a model is proven there on what it
    /// returns and reads, not on its symbols.
    pub written_out: BTreeSet<PathBuf>,
    pub types: TypeCheck,
    pub selects: SelectOrder,
}

/// Whether the selects of a model stand in the same order after the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectOrder {
    Kept,
    /// A structure rule moves a subquery or wraps a select: their heads are compared
    /// as a count, each kind of head as often as before.
    MayMove,
}

/// Whether the types dbt S2 reads in the columns of a model are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypeCheck {
    Compared,
    /// For a change whose columns, order and inputs are proven, and whose types only
    /// the warehouse can say: what is read offline from a function's name is not one.
    Ignored,
}

/// A change of the text that keeps the result (a `*` written out, a table name added)
/// changes the names and the definitions they read by design: it is proven on what the
/// model returns and reads, not on its symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameCheck {
    Symbols,
    ResultOnly,
}

pub fn verify_change_set(world: &World, changes: &ChangeSet) -> Verdict {
    verify_with(prepare_check(world, changes))
}

/// As [`verify_change_set`], without comparing the types read offline.
pub(crate) fn verify_columns(world: &World, changes: &ChangeSet) -> Verdict {
    let mut check = prepare_check(world, changes);
    check.types = TypeCheck::Ignored;
    check.selects = SelectOrder::MayMove;
    verify_with(check)
}

fn verify_with(check: Check) -> Verdict {
    let mut differences = Vec::new();
    let mut models = 0;
    for node in gather_touched_models(&check) {
        differences.extend(verify_model(&check, node, None));
        models += 1;
    }
    differences.extend(crate::listed::check_listed_names(&check));
    Verdict {
        models,
        differences,
    }
}

pub(crate) fn prepare_check<'w>(world: &World<'w>, changes: &ChangeSet) -> Check<'w> {
    let renames: BTreeMap<ColumnId, String> = changes
        .renamed_columns
        .iter()
        .filter(|renamed| renamed.holder == ColumnHolder::Relation)
        .map(|renamed| (renamed.column.clone(), renamed.new_name.clone()))
        .collect();
    let written_out: BTreeSet<PathBuf> = changes
        .edits
        .iter()
        .filter(|edit| edit.writes_star_out())
        .map(|edit| edit.file.clone())
        .collect();
    let mut by_hand: BTreeMap<PathBuf, Vec<TextSpan>> = BTreeMap::new();
    for place in &changes.by_hand {
        by_hand
            .entry(place.file.clone())
            .or_default()
            .push(place.span);
    }
    Check {
        world: *world,
        schemas: rename_in_schemas(world, &renames),
        renames,
        renamed_names: changes.renamed_names.clone(),
        edits: group_edits(&changes.edits),
        by_hand,
        extra_models: Vec::new(),
        names: match changes.proof {
            Proof::SameResult => NameCheck::ResultOnly,
            _ => NameCheck::Symbols,
        },
        written_out,
        types: TypeCheck::Compared,
        selects: SelectOrder::Kept,
    }
}

pub(crate) fn group_edits(edits: &[Edit]) -> BTreeMap<PathBuf, Vec<Edit>> {
    let mut grouped: BTreeMap<PathBuf, Vec<Edit>> = BTreeMap::new();
    for edit in edits {
        grouped
            .entry(edit.file.clone())
            .or_default()
            .push(edit.clone());
    }
    grouped
}

/// The project's schemas with the renamed columns under their new names.
fn rename_in_schemas(world: &World, renames: &BTreeMap<ColumnId, String>) -> Catalog {
    let mut schemas = world.project.catalog.clone();
    let mut by_relation: BTreeMap<RelationKey, Vec<(&str, &str)>> = BTreeMap::new();
    for (column, new) in renames {
        let Some(node) = world.project.snapshot.nodes.get(&column.node) else {
            continue;
        };
        by_relation
            .entry(node.relation.clone())
            .or_default()
            .push((&column.column, new));
    }
    for (relation, pairs) in by_relation {
        let Some((stored, schema)) = world.project.catalog.find_relation(&relation)
        else {
            continue;
        };
        let mut schema = schema.clone();
        for column in &mut schema.columns {
            let renamed = pairs
                .iter()
                .find(|(old, _)| old.eq_ignore_ascii_case(&column.name));
            if let Some((_, new)) = renamed {
                column.name = new.to_string();
            }
        }
        schemas.replace_relation(stored.clone(), schema);
    }
    schemas
}

/// The models with edits, the models that write a renamed column, and every model
/// that reads their relations.
pub(crate) fn gather_touched_models<'w>(check: &Check<'w>) -> Vec<&'w ProjectNode> {
    let world = &check.world;
    let snapshot = &world.project.snapshot;
    let mut touched: BTreeSet<NodeId> = BTreeSet::new();
    for file in check.edits.keys() {
        if let Some(node) = world.find_node_of_file(file) {
            touched.insert(node.id.clone());
        }
    }
    for column in check.renames.keys() {
        touched.insert(column.node.clone());
        for reader in world.project.lineage.children_of(&column.node) {
            touched.insert(reader.clone());
        }
    }
    touched.extend(check.extra_models.iter().cloned());
    touched
        .iter()
        .filter_map(|id| snapshot.nodes.get(id))
        .filter(|node| has_template(node))
        .collect()
}

/// Reads and traces one model again: `None` for the model that is on screen when its
/// text is not changed.
pub(crate) fn verify_model(
    check: &Check,
    node: &ProjectNode,
    skip_edits: Option<&dyn Fn(&Edit) -> bool>,
) -> Vec<Difference> {
    let world = &check.world;
    let Some(old) = world.find_view(&node.id) else {
        return Vec::new();
    };
    let edits: Vec<Edit> = check
        .edits
        .get(&old.path)
        .map(|edits| {
            edits
                .iter()
                .filter(|edit| !skip_edits.is_some_and(|skip| skip(edit)))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let (new_node, new_text) = match edits.is_empty() {
        true => (old.node.clone(), old.template.as_str().to_string()),
        false => {
            let text = apply_edits(old.template.as_str(), &edits);
            match world.render.render_model(&node.id, &text) {
                Ok(renders) => {
                    let mut changed = old.node.clone();
                    changed.renders = renders;
                    (changed, text)
                }
                Err(failure) => {
                    return vec![at_start(
                        node,
                        &old.path,
                        DifferenceKind::NotRendered {
                            message: failure.message,
                        },
                    )];
                }
            }
        }
    };
    let traced = world
        .project
        .trace_buffer_against(&check.schemas, &new_node, &[]);
    let template = SqlText::new(&new_text);
    compare_model(check, &old, &new_node, &traced, &template, &edits)
}

fn at_start(
    node: &ProjectNode,
    file: &std::path::Path,
    kind: DifferenceKind,
) -> Difference {
    Difference {
        model: node.id.clone(),
        file: file.to_path_buf(),
        variant: None,
        stands: Standing::WholeModel,
        at: LineColumn { line: 1, column: 1 },
        span: TextSpan::new(0, 0),
        kind,
    }
}

fn compare_model(
    check: &Check,
    old: &ModelView,
    new_node: &ProjectNode,
    traced: &s2_graph::NodeLineage,
    template: &SqlText,
    edits: &[Edit],
) -> Vec<Difference> {
    let mut found = Vec::new();
    let old_variants: Vec<RenderVariant> =
        old.renders.iter().map(|r| r.variant).collect();
    let new_variants: Vec<RenderVariant> =
        traced.variants.iter().map(|v| v.variant).collect();
    if traced.status != s2_graph::NodeStatus::Traced || old_variants != new_variants {
        let kind = match traced.status == s2_graph::NodeStatus::Traced {
            true => DifferenceKind::Variants,
            false => DifferenceKind::NotTraced,
        };
        found.push(at_start(old.node, &old.path, kind));
        return found;
    }
    let old_allowed = check.by_hand.get(&old.path).cloned().unwrap_or_default();
    let new_allowed: Vec<TextSpan> = old_allowed
        .iter()
        .map(|span| shift_span(*span, edits))
        .collect();
    for (old_render, new_variant) in old.renders.iter().zip(&traced.variants) {
        let Some(new_render) = new_node.find_render(new_variant.variant) else {
            continue;
        };
        let new_view =
            RenderView::new(new_render, &new_variant.lineage, new_variant.variant);
        let sides = Sides {
            check,
            node: old.node,
            file: &old.path,
            old: old_render,
            new: &new_view,
            template,
            old_allowed: &old_allowed,
            new_allowed: &new_allowed,
        };
        found.extend(sides.compare());
    }
    sort_differences(&mut found);
    found
}

/// The names that read otherwise first, in the order of the file; what follows from
/// them (the columns a model returns, the rows it depends on) after.
pub(crate) fn sort_differences(found: &mut [Difference]) {
    found.sort_by_key(|difference| {
        let follows = u8::from(difference.kind.follows());
        let (_, cause) = match difference.kind {
            DifferenceKind::Ambiguous { .. } => (0, 0),
            DifferenceKind::ReadsOther { .. } => (0, 1),
            DifferenceKind::Unresolved { .. } | DifferenceKind::NotAColumn { .. } => {
                (0, 2)
            }
            DifferenceKind::Issues { .. } => (0, 3),
            DifferenceKind::DuplicateName { .. } => (0, 3),
            DifferenceKind::Symbols { .. } => (0, 4),
            DifferenceKind::NotRendered { .. }
            | DifferenceKind::NotTraced
            | DifferenceKind::Variants => (0, 5),
            _ => (1, 5),
        };
        (
            follows,
            difference.stands == Standing::WholeModel,
            difference.span.start,
            cause,
        )
    });
}

/// Where a span of the file as read lies in the file with the edits applied.
fn shift_span(span: TextSpan, edits: &[Edit]) -> TextSpan {
    let mut shift: isize = 0;
    for edit in edits {
        if edit.span.end <= span.start {
            shift += edit.text.len() as isize - edit.span.len() as isize;
        }
    }
    let start = span.start.saturating_add_signed(shift);
    let mut end = span.end.saturating_add_signed(shift);
    for edit in edits {
        let inside = edit.span.start >= span.start && edit.span.end <= span.end;
        if inside && edit.span.start != edit.span.end {
            end = end.saturating_add_signed(
                edit.text.len() as isize - edit.span.len() as isize,
            );
        }
    }
    TextSpan::new(start, end.max(start))
}

struct Sides<'a> {
    check: &'a Check<'a>,
    node: &'a ProjectNode,
    file: &'a std::path::Path,
    old: &'a RenderView<'a>,
    new: &'a RenderView<'a>,
    template: &'a SqlText,
    old_allowed: &'a [TextSpan],
    new_allowed: &'a [TextSpan],
}

fn is_excused(location: &TemplateLocation, allowed: &[TextSpan]) -> bool {
    match location {
        TemplateLocation::Exact(span) => {
            allowed.iter().any(|place| place.contains(*span))
        }
        TemplateLocation::InsideMacroCall { call } => {
            allowed.iter().any(|place| place.contains(*call))
        }
        TemplateLocation::Injected => false,
    }
}

impl Sides<'_> {
    fn old_excused(&self, span: TextSpan) -> bool {
        is_excused(&self.old.find_template_location(span), self.old_allowed)
    }

    fn new_excused(&self, span: TextSpan) -> bool {
        is_excused(&self.new.find_template_location(span), self.new_allowed)
    }

    /// Where a place of the new compiled SQL stands in the template.
    fn place_of(&self, compiled: TextSpan) -> TextSpan {
        match self.new.find_template_location(compiled) {
            TemplateLocation::Exact(span) => span,
            TemplateLocation::InsideMacroCall { call } => {
                TextSpan::new(call.start, call.start)
            }
            TemplateLocation::Injected => TextSpan::new(0, 0),
        }
    }

    fn report(&self, compiled: Option<TextSpan>, kind: DifferenceKind) -> Difference {
        let span = compiled.map_or(TextSpan::new(0, 0), |at| self.place_of(at));
        Difference {
            model: self.node.id.clone(),
            file: self.file.to_path_buf(),
            variant: Some(self.new.variant),
            stands: match compiled {
                Some(_) => Standing::AtPlace,
                None => Standing::WholeModel,
            },
            at: self.template.line_column(span.start),
            span,
            kind,
        }
    }

    fn map_base(&self, column: &BaseColumn) -> BaseColumn {
        // A check that renames nothing (the style rules) maps nothing.
        if self.check.renames.is_empty() {
            return column.clone();
        }
        let renamed = self
            .check
            .world
            .resolve_column(column)
            .and_then(|id| self.check.renames.get(&id));
        match renamed {
            Some(new) => BaseColumn {
                relation: column.relation.clone(),
                column: new.clone(),
            },
            None => column.clone(),
        }
    }

    fn map_input(&self, input: &ColumnInput) -> (BaseColumn, u8, u8) {
        let column = self.map_base(&input.column);
        let column = BaseColumn {
            relation: lower_key(&column.relation),
            column: column.column.to_lowercase(),
        };
        (column, input.role as u8, input.confidence as u8)
    }

    /// A copy is `Copied` when it keeps the name of its one input and `Renamed` when it
    /// does not: a rename of the input or of the output can move it from one to the other.
    fn map_transform(
        &self,
        before: &s2_lineage::OutputColumn,
        output_name: &str,
    ) -> s2_lineage::Transform {
        use s2_lineage::{InputRole, Transform};
        if !matches!(before.transform, Transform::Copied | Transform::Renamed) {
            return before.transform;
        }
        let values: Vec<&ColumnInput> = before
            .inputs
            .iter()
            .filter(|input| input.role == InputRole::Value)
            .collect();
        match values.as_slice() {
            [only] => {
                let input = self.map_base(&only.column);
                match same_column(&input.column, output_name) {
                    true => Transform::Copied,
                    false => Transform::Renamed,
                }
            }
            _ => before.transform,
        }
    }

    fn compare(&self) -> Vec<Difference> {
        let mut found = Vec::new();
        self.compare_outputs(&mut found);
        self.compare_modifiers(&mut found);
        self.compare_schema(&mut found);
        self.compare_usages(&mut found);
        self.compare_reads(&mut found);
        self.compare_issues(&mut found);
        if self.check.names == NameCheck::Symbols
            && !self.check.written_out.contains(self.file)
        {
            self.compare_symbols(&mut found);
        }
        found
    }

    fn compare_outputs(&self, found: &mut Vec<Difference>) {
        let (old, new) = (&self.old.lineage.outputs, &self.new.lineage.outputs);
        if old.len() != new.len() {
            let what = format!(
                "it returned {} columns and returns {}",
                old.len(),
                new.len()
            );
            found.push(self.report(None, DifferenceKind::Outputs { what }));
            return;
        }
        let renamed_outputs = |name: &str| {
            let id = ColumnId::new(&self.node.id, name);
            self.check.renames.get(&id).cloned()
        };
        for (before, after) in old.iter().zip(new) {
            if self.excused_old_at(before.defined_at)
                || self.excused_new_at(after.defined_at)
                || self.excused_old_at(before.computed_at)
                || self.excused_new_at(after.computed_at)
            {
                continue;
            }
            let expected = renamed_outputs(&before.name).unwrap_or(before.name.clone());
            let mut problems = Vec::new();
            if !same_column(&expected, &after.name) {
                problems.push(format!(
                    "the column {} is now named {}",
                    expected, after.name
                ));
            }
            let inputs =
                |side: &[ColumnInput], map: bool| -> Vec<(BaseColumn, u8, u8)> {
                    side.iter()
                        .map(|input| match map {
                            true => self.map_input(input),
                            false => {
                                let column = BaseColumn {
                                    relation: lower_key(&input.column.relation),
                                    column: input.column.column.to_lowercase(),
                                };
                                (column, input.role as u8, input.confidence as u8)
                            }
                        })
                        .collect()
                };
            let expected_transform = self.map_transform(before, &expected);
            let same_kind = is_copy_of_several_columns(before, after);
            if expected_transform != after.transform && !same_kind {
                problems.push(format!(
                    "the column {} is now {:?}",
                    after.name, after.transform
                ));
            }
            if inputs(&before.inputs, true) != inputs(&after.inputs, false) {
                problems.push(format!(
                    "the column {} is read from other columns",
                    after.name
                ));
            }
            let types_differ = before.data_type != after.data_type;
            if types_differ && self.check.types == TypeCheck::Compared {
                problems.push(format!("the column {} has another type", after.name));
            }
            if !problems.is_empty() {
                let what = problems.join("; ");
                found.push(self.report(
                    s2_sql::locate_span(&self.new.compiled, after.defined_at),
                    DifferenceKind::Outputs { what },
                ));
            }
        }
    }

    /// `distinct` and the other words after `select` change the rows without changing a
    /// column. Selects that were added or taken away are for the other comparisons.
    fn compare_modifiers(&self, found: &mut Vec<Difference>) {
        let (old, new) = (&self.old.syntax.selects, &self.new.syntax.selects);
        if old.len() != new.len() {
            return;
        }
        if self.check.selects == SelectOrder::MayMove {
            return self.compare_modifier_counts(found);
        }
        for (before, after) in old.iter().zip(new) {
            if before.modifiers == after.modifiers {
                continue;
            }
            let what = format!(
                "a select was `select{}` and is `select{}`",
                before.modifiers, after.modifiers
            );
            let keyword =
                TextSpan::new(after.span.start, after.span.start + "select".len());
            found.push(self.report(Some(keyword), DifferenceKind::Outputs { what }));
        }
    }

    /// Each head (`select`, `select distinct`, …) stands as often as before.
    fn compare_modifier_counts(&self, found: &mut Vec<Difference>) {
        let count = |selects: &[crate::syntax::SelectInfo], head: &str| {
            selects
                .iter()
                .filter(|select| select.modifiers == head)
                .count()
        };
        let (old, new) = (&self.old.syntax.selects, &self.new.syntax.selects);
        let mut heads: Vec<&str> = old
            .iter()
            .chain(new.iter())
            .map(|select| select.modifiers.as_str())
            .collect();
        // The selects are as many as before: a head with words differs too, and says more.
        heads.sort_by_key(|head| (head.is_empty(), *head));
        heads.dedup();
        let Some(head) = heads
            .into_iter()
            .find(|head| count(old, head) != count(new, head))
        else {
            return;
        };
        let what = format!(
            "the model had {} and has {}",
            describe_selects(count(old, head), head),
            describe_selects(count(new, head), head)
        );
        found.push(self.report(None, DifferenceKind::Outputs { what }));
    }

    fn compare_schema(&self, found: &mut Vec<Difference>) {
        let (old, new) = (&self.old.lineage.schema, &self.new.lineage.schema);
        let same = old.completeness == new.completeness
            && old.order == new.order
            && old.unknown_columns_from == new.unknown_columns_from;
        if !same {
            let what = "its columns are not known as before".to_string();
            found.push(self.report(None, DifferenceKind::Schema { what }));
        }
    }

    fn compare_usages(&self, found: &mut Vec<Difference>) {
        let key = |usage: &s2_lineage::ColumnUsage, map: bool| {
            let column = match map {
                true => self.map_base(&usage.column),
                false => usage.column.clone(),
            };
            let column = BaseColumn {
                relation: lower_key(&column.relation),
                column: column.column.to_lowercase(),
            };
            (column, usage_role(usage.role), usage.confidence as u8)
        };
        let mut before: Vec<_> = self
            .old
            .lineage
            .row_dependencies
            .iter()
            .filter(|usage| !self.excused_old_at(usage.at))
            .map(|usage| key(usage, true))
            .collect();
        let mut after: Vec<_> = self
            .new
            .lineage
            .row_dependencies
            .iter()
            .filter(|usage| !self.excused_new_at(usage.at))
            .map(|usage| key(usage, false))
            .collect();
        before.sort();
        after.sort();
        if before != after {
            let what = "the rows depend on other columns".to_string();
            let at =
                self.new.lineage.row_dependencies.first().and_then(|usage| {
                    s2_sql::locate_span(&self.new.compiled, usage.at)
                });
            found.push(self.report(at, DifferenceKind::RowDependencies { what }));
        }
    }

    /// A place that is or holds a name left to change by hand.
    fn excused_old_at(&self, at: s2_sql::sqlparser::tokenizer::Span) -> bool {
        // Nothing is excused where no place was left to change by hand.
        if self.old_allowed.is_empty() {
            return false;
        }
        s2_sql::locate_span(&self.old.compiled, at).is_some_and(|span| {
            self.old_excused(span)
                || self.old.symbols.iter().any(|symbol| {
                    span.contains(symbol.at) && self.old_excused(symbol.at)
                })
        })
    }

    fn excused_new_at(&self, at: s2_sql::sqlparser::tokenizer::Span) -> bool {
        if self.new_allowed.is_empty() {
            return false;
        }
        s2_sql::locate_span(&self.new.compiled, at).is_some_and(|span| {
            self.new_excused(span)
                || self.new.symbols.iter().any(|symbol| {
                    span.contains(symbol.at) && self.new_excused(symbol.at)
                })
        })
    }

    fn compare_reads(&self, found: &mut Vec<Difference>) {
        let reads = |view: &RenderView| -> Vec<(RelationKey, u8)> {
            view.lineage
                .relations_read
                .iter()
                .map(|read| {
                    let own = matches!(read.kind, ReadKind::OwnRelation) as u8;
                    (lower_key(&read.relation), own)
                })
                .collect()
        };
        let (old, new) = (reads(self.old), reads(self.new));
        if old == new {
            return;
        }
        let gone: Vec<&(RelationKey, u8)> =
            old.iter().filter(|read| !new.contains(read)).collect();
        let came: Vec<&(RelationKey, u8)> =
            new.iter().filter(|read| !old.contains(read)).collect();
        let what = match (gone.is_empty(), came.is_empty()) {
            (true, true) if self.check.selects == SelectOrder::MayMove => return,
            (true, true) => "it reads the same relations in another order".to_string(),
            (false, true) => {
                format!("it read {} and no longer does", describe_reads(&gone))
            }
            (true, false) => {
                format!("it reads {}, which it did not", describe_reads(&came))
            }
            (false, false) => format!(
                "it read {} and no longer does, and reads {}, which it did not",
                describe_reads(&gone),
                describe_reads(&came)
            ),
        };
        found.push(self.report(None, DifferenceKind::RelationsRead { what }));
    }

    fn compare_issues(&self, found: &mut Vec<Difference>) {
        let issues = |view: &RenderView, excused: &dyn Fn(TextSpan) -> bool| {
            view.lineage
                .issues
                .iter()
                .filter(|issue| {
                    !s2_sql::locate_span(&view.compiled, issue.at).is_some_and(excused)
                })
                .map(|issue| (issue.kind, issue.at, issue.message.clone()))
                .collect::<Vec<_>>()
        };
        let before = issues(self.old, &|span| self.old_excused(span));
        let after = issues(self.new, &|span| self.new_excused(span));
        let mapped = |message: &str| self.map_message(message);
        let same = before.len() == after.len()
            && before
                .iter()
                .zip(&after)
                .all(|(left, right)| left.0 == right.0 && mapped(&left.2) == right.2);
        if same {
            return;
        }
        for (kind, at, message) in &after {
            let known = before.iter().any(|(old_kind, _, old_message)| {
                old_kind == kind && mapped(old_message) == *message
            });
            if known {
                continue;
            }
            let span = s2_sql::locate_span(&self.new.compiled, *at);
            if *kind == IssueKind::AmbiguousColumn
                && let Some(holders) = self.find_holders(*at)
            {
                let name = self
                    .new
                    .lineage
                    .column_lookups
                    .iter()
                    .find(|lookup| lookup.at == *at)
                    .map(|lookup| lookup.name.clone())
                    .unwrap_or_default();
                found.push(
                    self.report(span, DifferenceKind::Ambiguous { name, holders }),
                );
                continue;
            }
            if *kind == IssueKind::DuplicateOutputName
                && let Some(name) = self.find_duplicate_name()
            {
                found.push(self.report(span, DifferenceKind::DuplicateName { name }));
                continue;
            }
            let what = format!("{kind:?}: {message}");
            found.push(self.report(span, DifferenceKind::Issues { what }));
        }
        if found.is_empty() {
            let what = "it has other problems".to_string();
            found.push(self.report(None, DifferenceKind::Issues { what }));
        }
    }

    /// The first name that the model returns twice after the edits.
    fn find_duplicate_name(&self) -> Option<String> {
        let mut seen: Vec<String> = Vec::new();
        for output in &self.new.lineage.outputs {
            let folded = output.name.to_lowercase();
            if seen.contains(&folded) {
                return Some(output.name.clone());
            }
            seen.push(folded);
        }
        None
    }

    fn find_holders(
        &self,
        at: s2_sql::sqlparser::tokenizer::Span,
    ) -> Option<Vec<String>> {
        let lookup = self
            .new
            .lineage
            .column_lookups
            .iter()
            .find(|lookup| lookup.at == at)?;
        Some(
            lookup
                .inputs
                .iter()
                .map(|input| input.name.clone())
                .collect(),
        )
    }

    /// Issue messages name columns: the renamed ones under their new names.
    fn map_message(&self, message: &str) -> String {
        let mut mapped = message.to_string();
        for (column, new) in &self.check.renames {
            for at in find_words(&mapped, &column.column).into_iter().rev() {
                mapped.replace_range(at..at + column.column.len(), new);
            }
        }
        mapped
    }

    fn compare_symbols(&self, found: &mut Vec<Difference>) {
        let old: Vec<&Symbol> = self
            .old
            .symbols
            .iter()
            .filter(|symbol| !self.old_excused(symbol.at))
            .collect();
        let new: Vec<&Symbol> = self
            .new
            .symbols
            .iter()
            .filter(|symbol| !self.new_excused(symbol.at))
            .collect();
        let old_identity = Identities::of(self.old);
        let new_identity = Identities::of(self.new);
        let mut reported = BTreeSet::new();
        for (before, after) in old.iter().zip(&new) {
            if !is_same_read(before.kind, after.kind) {
                let what = format!("{} is now read as a {:?}", after.name, after.kind);
                found.push(
                    self.report(Some(after.at), DifferenceKind::Symbols { what }),
                );
                reported.insert(after.at);
                continue;
            }
            let expected: Vec<Identity> = before
                .targets
                .iter()
                .map(|target| self.identify(target, &old_identity, true))
                .collect();
            let actual: Vec<Identity> = after
                .targets
                .iter()
                .map(|target| self.identify(target, &new_identity, false))
                .collect();
            if expected == actual
                || self.reads_what_it_copies(&expected, after, &new_identity)
            {
                // A name that reads a definition of the query is spelled as that
                // definition is: it resolves to it, or the identities differ.
                let reads_definitions = after
                    .targets
                    .iter()
                    .all(|target| matches!(target, Target::Definition(_)));
                let spelled = self.expect_spelling(before);
                if !reads_definitions && !same_column(&spelled, &after.name) {
                    let what = format!("{} is now spelled {}", spelled, after.name);
                    found.push(
                        self.report(Some(after.at), DifferenceKind::Symbols { what }),
                    );
                }
                continue;
            }
            let kind = match (after.targets.is_empty(), after.kind) {
                (true, _) => DifferenceKind::Unresolved {
                    name: after.name.clone(),
                },
                (false, SymbolKind::Column | SymbolKind::ColumnAlias) => {
                    DifferenceKind::ReadsOther {
                        name: after.name.clone(),
                        other: self.describe_target(&after.targets[0]),
                    }
                }
                _ => DifferenceKind::Symbols {
                    what: format!("{} stands for something else", after.name),
                },
            };
            found.push(self.report(Some(after.at), kind));
            reported.insert(after.at);
        }
        if old.len() != new.len() && reported.is_empty() {
            let what = format!("it had {} names and has {}", old.len(), new.len());
            found.push(self.report(None, DifferenceKind::Symbols { what }));
        }
    }

    /// The name the symbol is written with after the edits: the new name of the column it
    /// spells, or of the thing of the file that is renamed, else the one it had.
    fn expect_spelling(&self, before: &Symbol) -> String {
        if let Some(spelled) = self.find_project_spelling(before) {
            return spelled;
        }
        let file_rename = self.check.renamed_names.iter().find(|rename| {
            rename.file == self.file
                && rename.old.to_lowercase() == before.name.to_lowercase()
        });
        match file_rename {
            Some(rename) => rename.new.clone(),
            None => before.name.clone(),
        }
    }

    /// The name of a symbol that reads columns of the project only, each of its targets
    /// one: the new name when they are renamed, the one it had when they are not. `None`
    /// where it reads anything else, or where the targets are not all alike (`using`
    /// over a table that is renamed and one that is not).
    fn find_project_spelling(&self, before: &Symbol) -> Option<String> {
        let mut spelled: Vec<String> = Vec::new();
        for target in &before.targets {
            let single = Symbol {
                targets: vec![target.clone()],
                ..before.clone()
            };
            let origin = crate::origin::find_symbol_origin(
                &self.check.world,
                self.old,
                &single,
                &[],
            );
            let crate::origin::Origin::Project(column) = origin else {
                return None;
            };
            spelled.push(match self.check.renames.get(&column) {
                Some(new) => new.clone(),
                None => before.name.clone(),
            });
        }
        let first = spelled.first()?;
        spelled
            .iter()
            .all(|name| same_column(name, first))
            .then(|| first.clone())
    }

    fn identify(
        &self,
        target: &Target,
        identities: &Identities,
        before: bool,
    ) -> Identity {
        match target {
            Target::Definition(span) => Identity::Definition(identities.find(*span)),
            Target::Column(column) => {
                let column = match before {
                    true => self.map_base(column),
                    false => column.clone(),
                };
                Identity::Column(
                    lower_key(&column.relation),
                    column.column.to_lowercase(),
                )
            }
            Target::Relation(key) => Identity::Relation(lower_key(key)),
        }
    }

    /// A name that reads an item that only copies what the name read before reads
    /// that all the same: a select that returns the column under its own name is read
    /// by `order by` in place of the column it copies.
    fn reads_what_it_copies(
        &self,
        expected: &[Identity],
        after: &Symbol,
        identities: &Identities,
    ) -> bool {
        expected.len() == after.targets.len()
            && expected
                .iter()
                .zip(&after.targets)
                .all(|(identity, target)| match (identity, target) {
                    (Identity::Definition(was), Target::Definition(span)) => {
                        identities.find_copied_from(*span).contains(was)
                    }
                    _ => false,
                })
    }

    fn describe_target(&self, target: &Target) -> String {
        match target {
            Target::Column(column) => {
                format!("{}.{}", column.relation.table, column.column)
            }
            Target::Relation(key) => key.table.clone(),
            Target::Definition(span) => {
                let text = self.new.compiled.slice(*span);
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        }
    }
}

/// A name that reads a column is a column or the alias of a select item, whichever the
/// select it stands in has: the alias of the item that copies the column is the column.
fn is_same_read(before: SymbolKind, after: SymbolKind) -> bool {
    let reads_column =
        |kind| matches!(kind, SymbolKind::Column | SymbolKind::ColumnAlias);
    before == after || (reads_column(before) && reads_column(after))
}

/// A column read from several columns is a copy of each; whether its transform is
/// `Copied` or `Renamed` follows the branch it is taken from, so a rename may move it
/// from the one to the other.
fn is_copy_of_several_columns(
    before: &s2_lineage::OutputColumn,
    after: &s2_lineage::OutputColumn,
) -> bool {
    use s2_lineage::InputRole;
    use s2_lineage::Transform::{Copied, Renamed};
    let values = before
        .inputs
        .iter()
        .filter(|input| input.role == InputRole::Value)
        .count();
    values > 1
        && matches!(before.transform, Copied | Renamed)
        && matches!(after.transform, Copied | Renamed)
}

fn usage_role(role: UsageRole) -> u8 {
    role as u8
}

fn lower_key(key: &RelationKey) -> RelationKey {
    RelationKey::new(&key.database.to_lowercase(), &key.table.to_lowercase())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Identity {
    Definition(Option<usize>),
    Column(RelationKey, String),
    Relation(RelationKey),
}

/// What the definitions of a query are, by their place in its structure: the same
/// before and after an edit that changes no structure.
struct Identities {
    spans: Vec<TextSpan>,
    /// The items that only copy a definition, and the definition they copy.
    copies: HashMap<TextSpan, TextSpan>,
}

/// How many copies of copies a definition is followed through.
const MAX_COPY_HOPS: usize = 32;

impl Identities {
    fn of(view: &RenderView) -> Identities {
        let mut spans: Vec<TextSpan> =
            view.syntax.items.iter().map(|item| item.span).collect();
        spans.extend(
            view.syntax
                .definitions
                .iter()
                .map(|definition| definition.at),
        );
        spans.sort();
        spans.dedup();
        let mut copies = HashMap::new();
        for item in &view.syntax.items {
            let ItemShape::Bare { name } = &item.shape else {
                continue;
            };
            let read = view.symbols.iter().find(|symbol| symbol.at == *name);
            if let Some(symbol) = read
                && let [Target::Definition(from)] = symbol.targets.as_slice()
            {
                copies.insert(item.span, *from);
            }
        }
        Identities { spans, copies }
    }

    fn find(&self, span: TextSpan) -> Option<usize> {
        self.spans.iter().position(|known| *known == span)
    }

    /// The definition and what it copies, and what that copies in turn.
    fn find_copied_from(&self, span: TextSpan) -> Vec<Option<usize>> {
        let mut found = vec![self.find(span)];
        let mut copied = span;
        for _ in 0..MAX_COPY_HOPS {
            let Some(from) = self.copies.get(&copied) else {
                break;
            };
            copied = *from;
            found.push(self.find(copied));
        }
        found
    }
}

/// The table's entry in the file of its source: the source name stands in its id.
pub(crate) fn find_source_table(
    yaml: &YamlText,
    id: &NodeId,
    table: &str,
) -> Option<std::ops::Range<usize>> {
    let source = id.0.split('.').nth(2)?;
    yaml.find_table_entry(source, table)
}

/// What a difference says, as the sentence of a refusal.
pub(crate) fn refuse_difference(difference: &Difference) -> Refusal {
    let at = FileLine {
        file: difference.file.clone(),
        line: difference.at.line,
        column: difference.at.column,
    };
    let model = difference
        .model
        .0
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_string();
    match &difference.kind {
        DifferenceKind::NotRendered { message } => Refusal::NotRendered {
            file: difference.file.clone(),
            message: message.clone(),
        },
        DifferenceKind::Ambiguous { name, holders } => Refusal::Ambiguous {
            name: name.clone(),
            at: at.clone(),
            holders: holders.clone(),
        },
        DifferenceKind::ReadsOther { name, other } => Refusal::Captured {
            name: name.clone(),
            at: at.clone(),
            other: other.clone(),
        },
        DifferenceKind::Unresolved { name } => Refusal::NotAColumnOfAnything {
            name: name.clone(),
            at,
        },
        DifferenceKind::NotAColumn { name } => Refusal::NamesNoColumn {
            name: name.clone(),
            model,
            at,
        },
        DifferenceKind::DuplicateName { name } => Refusal::TwoColumnsNamed {
            model,
            name: name.clone(),
            at,
        },
        DifferenceKind::NotTraced
        | DifferenceKind::Variants
        | DifferenceKind::Outputs { .. }
        | DifferenceKind::Schema { .. }
        | DifferenceKind::RowDependencies { .. }
        | DifferenceKind::RelationsRead { .. }
        | DifferenceKind::Issues { .. }
        | DifferenceKind::Symbols { .. } => Refusal::NotWhatItWas { model, at },
    }
}

/// `2 selects with `select distinct``, `no `select distinct``.
fn describe_selects(count: usize, head: &str) -> String {
    match count {
        0 => format!("no `select{head}`"),
        1 => format!("one `select{head}`"),
        many => format!("{many} `select{head}`"),
    }
}

/// The relations, at most three by name: `` `db.a`, `db.b` and 2 more ``. A name is
/// shown on one line without backticks, as every text from a repository is.
fn describe_reads(reads: &[&(RelationKey, u8)]) -> String {
    const MOST_NAMED: usize = 3;
    let mut seen: Vec<String> = Vec::new();
    for (key, own) in reads {
        let name = format!("{}.{}", key.database, key.table);
        let name: String = name
            .chars()
            .filter(|character| *character != '`' && !character.is_control())
            .take(120)
            .collect();
        let shown = match own {
            1 => format!("`{name}` (itself)"),
            _ => format!("`{name}`"),
        };
        if !seen.contains(&shown) {
            seen.push(shown);
        }
    }
    let named: Vec<String> = seen.iter().take(MOST_NAMED).cloned().collect();
    let more = seen.len().saturating_sub(MOST_NAMED);
    let list = match named.as_slice() {
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
        [] => String::new(),
    };
    match more {
        0 => list,
        _ => format!("{} and {more} more", named.join(", ")),
    }
}

#[cfg(test)]
mod reads_tests {
    use super::*;

    fn key(table: &str) -> (RelationKey, u8) {
        (RelationKey::new("analytics", table), 0)
    }

    #[test]
    fn at_most_three_relations_are_named_and_the_rest_counted() {
        let reads = [key("a"), key("b"), key("c"), key("d"), key("e")];
        let all: Vec<&(RelationKey, u8)> = reads.iter().collect();
        assert_eq!(
            describe_reads(&all),
            "`analytics.a`, `analytics.b`, `analytics.c` and 2 more"
        );
        assert_eq!(describe_reads(&all[..2]), "`analytics.a` and `analytics.b`");
        let odd = [(RelationKey::new("analytics", "x`y\nz"), 1)];
        let odd: Vec<&(RelationKey, u8)> = odd.iter().collect();
        assert_eq!(describe_reads(&odd), "`analytics.xyz` (itself)");
    }
}
