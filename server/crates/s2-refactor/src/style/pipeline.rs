//! *Refactor File*: the rules one at a time, each on the text the ones before left,
//! each step proven before the next. A step whose proof fails is dropped with its
//! reason, and the pipeline goes on from the text before it.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use s2_catalog::ConversionLevel;
use s2_graph::NodeLineage;
use s2_lineage::IssueKind;
use s2_project::{CompiledRender, NodeKind, ProjectNode};
use s2_sql::TextSpan;
use s2_sql::sqlparser::tokenizer::Token;

use super::candidates::{Rewrite, apply_rewrites_noting};
use super::custom::CompiledCustomRule;
use super::diff::diff_lines;
use super::file_style::{FileStyle, WordCase};
use super::finder::{Reading, Text, find_custom_places, find_places, is_readable};
use super::house::{Likeness, compare_apart_from_comments, compare_in_house_form};
use super::house_expressions::has_a_house_form;
use super::messages::{
    Applied, NOT_A_MODEL_MESSAGE, applied_message, describe_count,
    not_compiling_message, nothing_changed_message, nothing_proven_message,
    nothing_to_do_message, plain_line,
};
use super::options::CastPreference;
use super::pattern::ReplacementKind;
use super::place::{Finding, Place};
use super::project_file::{ImportStyle, StyleSettings};
use super::report::{
    AppliedRule, Connectivity, DecidePlace, LeftPlace, NOTHING_CHANGED,
    READ_THROUGH_NOT_PROVEN, ReportOf, RulePlaces, STEP_NOT_CHANGED, STEPS_NOT_CHANGED,
    describe_report, total,
};
use super::sql::Sql;
use super::undo::{
    ImportFor, Introduced, LeftAs, Undone, compare_once_undone, describe_undone,
};
use super::warehouse_types::{Asker, ChangedType, ResultTypes, TypesChecked};
use super::{StyleRule, StyleRuleRef};
use crate::changes::{ChangeSet, Edit, Proof};
use crate::column::{Ambiguity, ModelFault, find_error, find_error_line};
use crate::inline::plan_name_rename;
use crate::project_rules::{RuleState, RulesInForce};
use crate::refusal::describe_refusal;
use crate::syntax::DefinitionKind;
use crate::verify::{Difference, DifferenceKind, verify_columns};
use crate::view::ModelView;
use crate::{OpenModel, ProjectFiles, World};

/// Why a CTE is not renamed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RenameCteError {
    #[error("the model could not be read again")]
    ModelUnreadable,
    #[error("a Jinja tag writes the name of the CTE `{old}`: it is renamed by hand")]
    ByHand { old: String },
    /// The rename was refused, with the words of the refusal.
    #[error("{0}")]
    Refused(String),
}

/// A subquery in a subquery takes one round for each level.
const MOST_ROUNDS: usize = 8;

/// What *Refactor File* and the findings are told besides the project.
#[derive(Debug, Clone, Copy)]
pub struct StyleOptions<'a> {
    /// The states of the rules and the values of the house style in force.
    pub rules: &'a RulesInForce,
    pub connectivity: Connectivity,
    /// How the warehouse converts values, when it is known: a cast to a date or a time
    /// is the operator's only where it converts as `:>` does.
    pub conversion_level: Option<ConversionLevel>,
}

impl StyleOptions<'_> {
    pub(crate) fn settings(&self) -> &StyleSettings {
        self.rules.settings()
    }

    /// Whether the rule is wanted for a model: built, not off where it counts, and not
    /// allowed away by the model.
    pub(crate) fn is_wanted(&self, rule: StyleRule, allowed: &[String]) -> bool {
        rule.is_built()
            && self.rules.style_state(rule) != RuleState::Off
            && !allowed
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case(rule.id()))
    }

    /// A rule to decide whose fix the project has decided to make.
    pub(crate) fn is_decided(&self, rule: StyleRule) -> bool {
        self.rules.style_state(rule) == RuleState::Fix
            && rule.is_decidable(self.settings())
    }

    /// Whether a rule of the project is wanted for a model: not off, and not allowed
    /// away by the model.
    pub(crate) fn is_custom_wanted(
        &self,
        rule: &CompiledCustomRule,
        allowed: &[String],
    ) -> bool {
        self.custom_state(rule) != RuleState::Off
            && !allowed
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case(rule.id().as_str()))
    }

    fn custom_state(&self, rule: &CompiledCustomRule) -> RuleState {
        self.rules
            .style_ref_state(&StyleRuleRef::Custom(rule.id().clone()))
    }

    /// Whether *Refactor File* makes the rewrite of a rule of the project, or only finds.
    pub(crate) fn makes_custom(&self, rule: &CompiledCustomRule) -> bool {
        rule.makes_changes(self.custom_state(rule))
    }

    /// The steps of *Refactor File*, in order: the structure rules, the rules the project
    /// has decided, the wording rules, `comment-remove`.
    pub(crate) fn order_steps(&self) -> Vec<StyleRule> {
        let mut steps = self.steps_before_custom_rules();
        steps.extend(self.steps_after_custom_rules());
        steps
    }

    /// The structure rules, then the rules the project has decided.
    pub(crate) fn steps_before_custom_rules(&self) -> Vec<StyleRule> {
        let is_structure = |rule: &StyleRule| rule.kind() == super::RuleKind::Structure;
        let structure = StyleRule::PIPELINE.into_iter().filter(is_structure);
        let decided = StyleRule::ALL
            .into_iter()
            .filter(|rule| self.is_decided(*rule));
        structure.chain(decided).collect()
    }

    /// The wording rules and `comment-remove`, after the rules of the project.
    pub(crate) fn steps_after_custom_rules(&self) -> Vec<StyleRule> {
        StyleRule::PIPELINE
            .into_iter()
            .filter(|rule| rule.kind() != super::RuleKind::Structure)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOutcome {
    /// There is a change to make.
    Changes,
    NothingToDo,
    NothingProven,
    NotCompiling,
    NotAModel,
}

/// The answer to *Refactor File*.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRefactoring {
    pub outcome: FileOutcome,
    /// What is said once the change is applied, or at once when there is none.
    pub message: String,
    /// The report; empty when there is none to show.
    pub report: String,
    /// The edits, for the preview.
    pub changes: Option<ChangeSet>,
    pub places: usize,
    pub rules: usize,
    pub to_decide: usize,
    /// Places changed, per rule, in the order the rules ran.
    pub changed_by_rule: Vec<RulePlaces>,
    pub left_places: Vec<LeftPlace>,
    pub decide_places: Vec<DecidePlace>,
    /// Why the file does not compile.
    pub reason: Option<String>,
}

impl FileRefactoring {
    fn answer(outcome: FileOutcome, message: String) -> FileRefactoring {
        FileRefactoring {
            outcome,
            message,
            report: String::new(),
            changes: None,
            places: 0,
            rules: 0,
            to_decide: 0,
            changed_by_rule: Vec::new(),
            left_places: Vec::new(),
            decide_places: Vec::new(),
            reason: None,
        }
    }
}

/// What the answer says besides the edits.
struct Facts {
    report: String,
    columns: usize,
    left: Vec<LeftPlace>,
    to_decide: Vec<DecidePlace>,
}

/// Why a step was not made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DropReason {
    NotRendered(String),
    OtherTree,
    Unreadable,
    /// The proof would write a tree of a size no one can check.
    TooLarge,
    /// None of the edits could be written into the text.
    NotWritten,
    OtherResult(String),
    /// The tree proof of a structure rule failed.
    NotTheSameQuery(StyleRule),
    /// The CTE that the import macro writes is no import of its input.
    NoImport {
        macro_name: String,
        entry: ImportFor,
    },
    OtherType(ChangedType),
}

impl DropReason {
    pub(super) fn describe(&self) -> String {
        match self {
            DropReason::NotRendered(message) => {
                let first = message.lines().next().unwrap_or_default();
                format!("the model did not render after the change: {first}")
            }
            DropReason::OtherTree => {
                "after the change the SQL did not parse to the same tree".to_string()
            }
            DropReason::Unreadable => {
                "after the change the SQL did not parse".to_string()
            }
            DropReason::TooLarge => {
                "the change writes the replacement into itself so many times that the proof would not end"
                    .to_string()
            }
            DropReason::NotWritten => {
                "none of the edits can be written into the text".to_string()
            }
            DropReason::OtherResult(what) => {
                format!("the model would not return the same columns: {what}")
            }
            DropReason::NotTheSameQuery(rule) => format!(
                "after the change the SQL is not the same query once {}",
                describe_undone(*rule)
            ),
            DropReason::NoImport { macro_name, entry } => {
                let left = match &entry.left {
                    LeftAs::Read => "the read".to_string(),
                    LeftAs::Cte { name } => format!("the CTE `{}`", plain_line(name)),
                };
                format!(
                    "the CTE that {macro_name} writes for `{}` is not `select * from` it, {READ_THROUGH_NOT_PROVEN}: dbt S2 leaves {left}",
                    plain_line(&entry.input)
                )
            }
            DropReason::OtherType(changed) => changed.describe(),
        }
    }

    /// How a step of `places` places is left with this reason; the reason of an import
    /// that is no import says all of it for one place.
    fn describe_left(&self, places: usize) -> String {
        match (self, places) {
            (DropReason::NoImport { .. }, 1) => self.describe(),
            (_, 1) => format!("{STEP_NOT_CHANGED}: {}", self.describe()),
            (_, many) => {
                format!("the {many} {STEPS_NOT_CHANGED}: {}", self.describe())
            }
        }
    }
}

/// The text of the model and what it renders to.
#[derive(Clone)]
pub(super) struct State {
    pub(super) text: String,
    pub(super) renders: Vec<CompiledRender>,
}

/// A place that failed its own proof while others of its rule were made.
struct Unproven {
    rule: StyleRuleRef,
    /// Which of the places of the rule that are left and could be made, counted in the
    /// order of the file.
    nth: usize,
    line: u64,
    reason: String,
}

/// A step of the pipeline: a built-in rule, or one the project defines.
#[derive(Clone, Copy)]
pub(super) enum Step<'r> {
    BuiltIn(StyleRule),
    Custom(&'r CompiledCustomRule),
}

impl Step<'_> {
    pub(super) fn rule_ref(&self) -> StyleRuleRef {
        match self {
            Step::BuiltIn(rule) => (*rule).into(),
            Step::Custom(rule) => StyleRuleRef::Custom(rule.id().clone()),
        }
    }

    fn is_structure(&self) -> bool {
        matches!(self, Step::BuiltIn(rule) if rule.kind() == super::RuleKind::Structure)
    }
}

/// What a round of a rule of the project did.
enum CustomRound {
    Made,
    /// Nothing is left to make, or what was left was dropped.
    Done,
    /// The round would write a text that was written before.
    Cycle(Vec<Place>),
    /// The round would make the model longer than the rules of the project may.
    Grows(Vec<Place>),
}

/// How a step is left that would bring the model back to a text it had.
const CYCLE: &str = "it would write a text that the rules have written before, so another rule undoes it";

/// A model may grow to this many times its length, and by this many bytes more, through
/// the rules of the project: a replacement that writes a capture many times, applied to
/// a call in a call, would otherwise write a text of a size no one can read.
const MOST_GROWTH_TIMES: usize = 4;
const MOST_GROWTH_SLACK: usize = 16 * 1024;

/// How a step is left that would make the model far longer than it was.
const GROWS: &str = "it would make the model more than four times as long as it was";

fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The places whose edits do not overlap, the outermost first: of two places that nest
/// (a call in a call), the inner one waits for the next round.
pub(super) fn separate_places(mut places: Vec<Place>) -> Vec<Place> {
    let span_of = |place: &Place| {
        place
            .fixes
            .first()
            .and_then(|fix| fix.edits.first())
            .map(|edit| edit.span)
    };
    places.sort_by_key(|place| {
        span_of(place)
            .map_or((usize::MAX, 0), |span| (span.start, usize::MAX - span.end))
    });
    let mut kept: Vec<Place> = Vec::new();
    let mut until = 0;
    for place in places {
        let Some(span) = span_of(&place) else {
            continue;
        };
        if kept.is_empty() || span.start >= until {
            until = span.end;
            kept.push(place);
        }
    }
    kept
}

pub(super) struct Run<'a, 'w> {
    pub(super) world: &'a World<'w>,
    pub(super) view: &'a ModelView<'w>,
    file: PathBuf,
    options: &'a StyleOptions<'a>,
    words: WordCase,
    allowed: Vec<String>,
    /// The file ends its lines with `\r\n`: what the rules write ends them so too.
    writes_crlf: bool,
    pub(super) state: State,
    applied: Vec<AppliedRule>,
    dropped: Vec<LeftPlace>,
    /// Places of a step that others of the step were made without: they failed their
    /// own proof.
    unproven: Vec<Unproven>,
    /// The last step made places that others of it wait for: they stand inside the ones
    /// made (a cast in a cast), and the step goes on with them in a round of its own.
    places_wait: bool,
    /// The text `verify_change_set` last proved to return what the file returns.
    proven_text: Option<String>,
    /// The last text traced, for the rules that read names, columns and types.
    traced: RefCell<Option<Rc<Traced>>>,
    /// The rules whose steps the type check on the warehouse took out.
    excluded: BTreeSet<StyleRuleRef>,
    /// What the report says of the types.
    types: TypesChecked,
    /// For the tests that a wrong rewrite is dropped: what a rule found is changed
    /// before it is made.
    #[cfg(test)]
    tamper: Option<Tamper>,
}

/// A text of the pipeline, with its renders traced.
pub(super) struct Traced {
    text: String,
    node: ProjectNode,
    lineage: NodeLineage,
}

/// The rules whose places depend on the offline type of an expression.
fn reads_types(rule: StyleRule) -> bool {
    matches!(
        rule,
        StyleRule::CastOperator
            | StyleRule::CastFunction
            | StyleRule::CaseOverIf
            | StyleRule::CaseOverDecode
    )
}

/// Whether a render's SQL calls a function whose places the rule reads types for.
fn calls_any(
    renders: &[CompiledRender],
    rule: StyleRule,
    settings: &StyleSettings,
) -> bool {
    // A project that writes casts as calls reads the type of every `:>` too.
    let operators = rule == StyleRule::CastOperator
        && settings.cast_style == CastPreference::Function;
    let names: &[&str] = match rule {
        StyleRule::CastOperator | StyleRule::CastFunction => &["cast", "convert"],
        StyleRule::CaseOverIf => &["if"],
        StyleRule::CaseOverDecode => &["decode"],
        _ => &[],
    };
    renders.iter().any(|render| {
        Sql::read(&render.sql).is_some_and(|sql| {
            (0..sql.len()).any(|at| {
                names.iter().any(|name| sql.is_word(at, name))
                    && sql.call_at(at).is_some()
                    || operators && sql.is_token(at, &Token::ColonGt)
            })
        })
    })
}

#[cfg(test)]
pub(crate) type Tamper = fn(StyleRule, &mut [Place]);

/// Why a file cannot be refactored at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotUsable {
    NotAModel,
    NotCompiling,
}

/// The model of the file as it is on screen, when it is a model that compiles.
pub(crate) fn open_model<'w>(
    world: &World<'w>,
    file: &Path,
) -> Result<(ModelView<'w>, Vec<CompiledRender>), NotUsable> {
    let node = world
        .find_node_of_file(file)
        .filter(|node| node.kind == NodeKind::Model)
        .ok_or(NotUsable::NotAModel)?;
    let view = world.find_view(&node.id).ok_or(NotUsable::NotAModel)?;
    let renders: Vec<CompiledRender> = view
        .renders
        .iter()
        .map(|render| render.render.clone())
        .collect();
    if find_error_line(&view, Ambiguity::Allowed).is_some() || !is_readable(&renders) {
        return Err(NotUsable::NotCompiling);
    }
    Ok((view, renders))
}

/// *Refactor File* on `file`: the edits, the report and what is said.
pub fn refactor_file(
    world: &World,
    file: &Path,
    options: &StyleOptions,
) -> FileRefactoring {
    refactor_with(world, file, options, None)
}

fn refactor_with(
    world: &World,
    file: &Path,
    options: &StyleOptions,
    warehouse: Option<&dyn ResultTypes>,
) -> FileRefactoring {
    let name = file_name_of(file);
    let (view, renders) = match open_model(world, file) {
        Ok(opened) => opened,
        Err(NotUsable::NotAModel) => {
            return FileRefactoring::answer(
                FileOutcome::NotAModel,
                NOT_A_MODEL_MESSAGE.into(),
            );
        }
        Err(NotUsable::NotCompiling) => {
            return FileRefactoring {
                reason: Some(describe_not_compiling(world, file)),
                ..FileRefactoring::answer(
                    FileOutcome::NotCompiling,
                    not_compiling_message(&name),
                )
            };
        }
    };
    let mut excluded: BTreeSet<StyleRuleRef> = BTreeSet::new();
    let mut dropped_by_check = Vec::new();
    let mut asker = Asker::new(warehouse, &view.node.id, &renders);
    loop {
        let mut run = run_without(world, &view, options, &renders, &excluded);
        let checked = match options.connectivity {
            Connectivity::Offline => TypesChecked::Offline,
            Connectivity::Live if !run.has_changed() => TypesChecked::Same,
            Connectivity::Live => match asker.compare(&run.state.renders) {
                Ok(None) => TypesChecked::Same,
                Ok(Some(changed)) => {
                    let steps = find_steps_that_change(&run, &changed, |trial| {
                        let trial = run_without(world, &view, options, &renders, trial);
                        asker.compare(&trial.state.renders)
                    });
                    if steps.is_empty() {
                        return run
                            .answer_unproven(&name, &DropReason::OtherType(changed));
                    }
                    for rule in steps {
                        dropped_by_check
                            .extend(run.describe_dropped(&rule, &changed.describe()));
                        excluded.insert(rule);
                    }
                    continue;
                }
                Err(why) => {
                    let waiting = run.find_steps_waiting_for_the_check();
                    if waiting.is_empty() {
                        TypesChecked::NotChecked(why)
                    } else {
                        let reason =
                            format!("its result types could not be checked: {why}");
                        for rule in waiting {
                            dropped_by_check
                                .extend(run.describe_dropped(&rule, &reason));
                            excluded.insert(rule);
                        }
                        continue;
                    }
                }
            },
        };
        run.types = checked;
        run.dropped.extend(dropped_by_check);
        return run.finish(&name);
    }
}

/// *Refactor File* on `file`; when dbt S2 is live, SingleStore is asked for the types
/// of the model's columns before and after, and a step that changes one is not made.
pub fn refactor_file_on_warehouse(
    world: &World,
    file: &Path,
    options: &StyleOptions,
    warehouse: &dyn ResultTypes,
) -> FileRefactoring {
    refactor_with(world, file, options, Some(warehouse))
}

/// The pipeline without the steps of the rules `excluded`.
fn run_without<'a, 'w>(
    world: &'a World<'w>,
    view: &'a ModelView<'w>,
    options: &'a StyleOptions<'a>,
    renders: &[CompiledRender],
    excluded: &BTreeSet<StyleRuleRef>,
) -> Run<'a, 'w> {
    let mut run = Run::start(world, view, options, renders.to_vec());
    run.excluded = excluded.clone();
    run.apply_every_rule();
    run
}

/// The most steps tried one by one to find the one that changed a type; with more,
/// all of them go.
const MOST_STEPS_TRIED: usize = 3;

/// The steps to drop for a column whose type changed: the one whose absence gives the
/// column its type back, else every step that can change a type.
fn find_steps_that_change(
    run: &Run,
    changed: &ChangedType,
    mut compare_without: impl FnMut(
        &BTreeSet<StyleRuleRef>,
    ) -> Result<Option<ChangedType>, String>,
) -> Vec<StyleRuleRef> {
    let suspects: Vec<StyleRuleRef> = run
        .applied
        .iter()
        .map(|step| step.rule.clone())
        .filter(can_change_a_type)
        .collect();
    if suspects.len() <= 1 || suspects.len() > MOST_STEPS_TRIED {
        return suspects;
    }
    for suspect in &suspects {
        let mut trial = run.excluded.clone();
        trial.insert(suspect.clone());
        let still = compare_without(&trial);
        let gone = matches!(&still, Ok(found) if found.as_ref().is_none_or(|other| other.column != changed.column));
        if gone {
            return vec![suspect.clone()];
        }
    }
    suspects
}

/// Only these rewrite an expression, and the rules of the project; every other step is
/// proven on the tree or does not touch one.
fn can_change_a_type(rule: &StyleRuleRef) -> bool {
    match rule.built_in() {
        Some(rule) => {
            matches!(rule, StyleRule::CaseOverIf | StyleRule::CaseOverDecode)
                || rule.kind() == super::RuleKind::Decide
        }
        // A rewrite the project defines can write another function.
        None => true,
    }
}

/// What stops the model of `file` from being read, in a sentence.
fn describe_not_compiling(world: &World, file: &Path) -> String {
    let fault = world
        .find_node_of_file(file)
        .and_then(|node| world.find_view(&node.id))
        .and_then(|view| find_error(&view, Ambiguity::Allowed));
    match fault {
        Some((ModelFault::NotTraced, _)) => "it does not render, parse or trace".into(),
        Some((ModelFault::Issue(IssueKind::UnknownColumn), line)) => {
            format!("it reads a column that is not found, at line {line}")
        }
        Some((ModelFault::Issue(IssueKind::UnknownRelation), line)) => {
            format!("it reads a table that is not found, at line {line}")
        }
        Some((ModelFault::Issue(_), line)) => {
            format!("it uses SQL that dbt S2 does not read, at line {line}")
        }
        None => "its SQL does not parse".into(),
    }
}

/// *Refactor File* with the places of each rule changed by `tamper` first.
#[cfg(test)]
pub(crate) fn refactor_file_tampered(
    world: &World,
    file: &Path,
    options: &StyleOptions,
    tamper: Tamper,
) -> FileRefactoring {
    let name = file_name_of(file);
    let (view, renders) = open_model(world, file).expect("a model that compiles");
    let mut run = Run::start(world, &view, options, renders);
    run.tamper = Some(tamper);
    run.apply_every_rule();
    run.finish(&name)
}

fn file_name_of(file: &Path) -> String {
    file.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

impl<'a, 'w> Run<'a, 'w> {
    pub(super) fn start(
        world: &'a World<'w>,
        view: &'a ModelView<'w>,
        options: &'a StyleOptions<'a>,
        renders: Vec<CompiledRender>,
    ) -> Run<'a, 'w> {
        let text = view.template.as_str().to_string();
        Run {
            #[cfg(test)]
            tamper: None,
            world,
            view,
            file: view.path.clone(),
            options,
            words: FileStyle::resolve(&text, options.settings()).words,
            allowed: view.node.config.allowed_rules.clone(),
            writes_crlf: uses_windows_line_ends(&text),
            state: State { text, renders },
            applied: Vec::new(),
            dropped: Vec::new(),
            unproven: Vec::new(),
            places_wait: false,
            proven_text: None,
            traced: RefCell::new(None),
            excluded: BTreeSet::new(),
            types: match options.connectivity {
                Connectivity::Offline => TypesChecked::Offline,
                Connectivity::Live => TypesChecked::NotChecked(String::new()),
            },
        }
    }

    /// The model as the text the steps so far left has it, for a rule that reads names
    /// and columns: its renders traced again, and the file as the pipeline's text.
    pub(super) fn with_view_of<T>(
        &self,
        state: &State,
        read: impl FnOnce(&World, &ModelView) -> T,
    ) -> Option<T> {
        let traced = self.trace_state(state);
        let files = StateFiles {
            base: self.world.files,
            file: &self.file,
            text: &state.text,
        };
        let world = World {
            project: self.world.project,
            files: &files,
            render: self.world.render,
            open: Some(OpenModel {
                node: &traced.node,
                lineage: &traced.lineage,
            }),
            unsaved: &[],
        };
        let view = world.find_view(&traced.node.id)?;
        Some(read(&world, &view))
    }

    /// The renders of the state traced; once per text, as several rules read each text.
    fn trace_state(&self, state: &State) -> Rc<Traced> {
        let kept = self.traced.borrow().clone();
        if let Some(traced) = kept.filter(|traced| traced.text == state.text) {
            return traced;
        }
        let mut node = self.view.node.clone();
        node.renders = state.renders.clone();
        let lineage = self.world.project.trace_buffer(&node, &[]);
        let traced = Rc::new(Traced {
            text: state.text.clone(),
            node,
            lineage,
        });
        *self.traced.borrow_mut() = Some(traced.clone());
        traced
    }

    pub(super) fn find(&self, rule: StyleRule, state: &State) -> Vec<Place> {
        let reading = Reading {
            settings: self.options.settings(),
            words: self.words,
            conversion_level: self.options.conversion_level,
        };
        if rule == StyleRule::QualifyColumns {
            return self
                .with_view_of(state, |world, view| {
                    let text = Text {
                        template: &state.text,
                        renders: &state.renders,
                        view: Some(view),
                        rename: None,
                        catalog: Some(&world.project.catalog),
                        project: None,
                    };
                    find_places(rule, &text, &reading)
                })
                .unwrap_or_default();
        }
        if reads_types(rule) && calls_any(&state.renders, rule, self.options.settings())
        {
            let typed = self.with_view_of(state, |world, view| {
                let text = Text {
                    template: &state.text,
                    renders: &state.renders,
                    view: Some(view),
                    rename: None,
                    catalog: Some(&world.project.catalog),
                    project: Some(&world.project.lineage),
                };
                find_places(rule, &text, &reading)
            });
            if let Some(places) = typed {
                return places;
            }
        }
        let rename = |defined: TextSpan, old: &str, new: &str| {
            self.rename_cte(state, defined, old, new)
        };
        let text = Text {
            template: &state.text,
            renders: &state.renders,
            view: None,
            rename: Some(&rename),
            catalog: None,
            project: None,
        };
        find_places(rule, &text, &reading)
    }

    /// The edits that rename a CTE of the pipeline's text, proven as a rename is.
    fn rename_cte(
        &self,
        state: &State,
        defined: TextSpan,
        old: &str,
        new: &str,
    ) -> Result<Vec<Rewrite>, RenameCteError> {
        let planned = self
            .with_view_of(state, |world, view| {
                plan_name_rename(
                    world,
                    &view.path,
                    DefinitionKind::Cte,
                    old,
                    defined,
                    new,
                )
            })
            .ok_or(RenameCteError::ModelUnreadable)?;
        match planned {
            Ok(changes) if changes.by_hand.is_empty() => Ok(changes
                .edits
                .iter()
                .map(|edit| Rewrite::replace(edit.span, edit.text.clone()))
                .collect()),
            Ok(_) => Err(RenameCteError::ByHand {
                old: old.to_string(),
            }),
            Err(refusal) => Err(RenameCteError::Refused(describe_refusal(&refusal))),
        }
    }

    fn apply_every_rule(&mut self) {
        let options = self.options;
        for rule in options.steps_before_custom_rules() {
            self.apply_built_in_step(rule);
        }
        self.apply_custom_rules();
        for rule in options.steps_after_custom_rules() {
            self.apply_built_in_step(rule);
        }
    }

    fn apply_built_in_step(&mut self, rule: StyleRule) {
        if self.options.is_wanted(rule, &self.allowed)
            && !self.excluded.contains(&rule.into())
        {
            self.apply_step(rule);
        }
    }

    /// The places of one rule that can be changed, as one step; or the reason. A rule
    /// whose places hold each other (a subquery in a subquery) goes on until none is
    /// left.
    pub(super) fn apply_step(&mut self, rule: StyleRule) {
        for _ in 0..MOST_ROUNDS {
            self.places_wait = false;
            if !self.apply_round(Step::BuiltIn(rule)) {
                break;
            }
            if rule != StyleRule::SubqueryToCte && !self.places_wait {
                break;
            }
        }
    }

    /// The rules the project defines that make their change, in the order it wrote
    /// them: each goes on up to `MOST_ROUNDS` rounds (a call in a call takes one round
    /// for each level), and never to a text that the rules have written before.
    fn apply_custom_rules(&mut self) {
        let options = self.options;
        let mut written: HashSet<u64> = HashSet::from([hash_of(&self.state.text)]);
        let longest = self.state.text.len() * MOST_GROWTH_TIMES + MOST_GROWTH_SLACK;
        for rule in options.rules.custom_rules() {
            let wanted = options.is_custom_wanted(rule, &self.allowed)
                && options.makes_custom(rule)
                && !self
                    .excluded
                    .contains(&StyleRuleRef::Custom(rule.id().clone()));
            if !wanted {
                continue;
            }
            for _ in 0..MOST_ROUNDS {
                let (places, why) =
                    match self.apply_custom_round(rule, &mut written, longest) {
                        CustomRound::Made => continue,
                        CustomRound::Done => break,
                        CustomRound::Cycle(places) => (places, CYCLE),
                        CustomRound::Grows(places) => (places, GROWS),
                    };
                self.dropped.push(LeftPlace {
                    rule: Some(StyleRuleRef::Custom(rule.id().clone())),
                    line: places.first().map_or(1, |place| place.line),
                    reason: format!("{STEP_NOT_CHANGED}: {why}"),
                });
                break;
            }
        }
    }

    fn apply_custom_round(
        &mut self,
        rule: &CompiledCustomRule,
        written: &mut HashSet<u64>,
        longest: usize,
    ) -> CustomRound {
        let step = Step::Custom(rule);
        self.unproven.retain(|left| left.rule != step.rule_ref());
        let places = self.find_makeable_of(step, &self.state);
        if places.is_empty() {
            return CustomRound::Done;
        }
        let would_write = apply_places(&self.state.text, &places);
        if would_write.len() > longest {
            return CustomRound::Grows(places);
        }
        if !written.insert(hash_of(&would_write)) {
            return CustomRound::Cycle(places);
        }
        match self.try_places(step, &places) {
            Ok(applied) => {
                written.insert(hash_of(&self.state.text));
                self.record(applied);
                CustomRound::Made
            }
            Err(reason) => {
                self.drop_step(step, &places, &reason);
                CustomRound::Done
            }
        }
    }

    fn record(&mut self, applied: AppliedRule) {
        match self
            .applied
            .iter_mut()
            .find(|step| step.rule == applied.rule)
        {
            Some(step) => step.places.extend(applied.places),
            None => self.applied.push(applied),
        }
    }

    /// One round of a step; whether it made something.
    fn apply_round(&mut self, step: Step) -> bool {
        // Each round finds again the places that are left.
        self.unproven.retain(|left| left.rule != step.rule_ref());
        let places = self.find_makeable_of(step, &self.state);
        #[cfg(test)]
        let places = match step {
            Step::BuiltIn(rule) => self.tampered(rule, places),
            Step::Custom(_) => places,
        };
        if places.is_empty() {
            return false;
        }
        match self.try_places(step, &places) {
            Ok(applied) => {
                self.record(applied);
                true
            }
            Err(reason) => {
                self.drop_step(step, &places, &reason);
                false
            }
        }
    }

    /// The places of the step in `state` that can be made.
    fn find_makeable_of(&self, step: Step, state: &State) -> Vec<Place> {
        match step {
            Step::BuiltIn(rule) => self.find_makeable(rule, state),
            Step::Custom(rule) => {
                let places = self
                    .find_custom(rule, state)
                    .into_iter()
                    .filter(|place| place.is_rewritten() && self.can_prove_types(place))
                    .collect();
                separate_places(places)
            }
        }
    }

    /// The places of the rule in `state` that a step can make.
    fn find_makeable(&self, rule: StyleRule, state: &State) -> Vec<Place> {
        self.find(rule, state)
            .into_iter()
            .filter(|place| place.is_rewritten() && self.can_prove_types(place))
            .collect()
    }

    /// The places of a rule of the project in the compiled SQL of `state`.
    pub(super) fn find_custom(
        &self,
        rule: &CompiledCustomRule,
        state: &State,
    ) -> Vec<Place> {
        let reading = Reading {
            settings: self.options.settings(),
            words: self.words,
            conversion_level: self.options.conversion_level,
        };
        let text = Text {
            template: &state.text,
            renders: &state.renders,
            view: None,
            rename: None,
            catalog: None,
            project: None,
        };
        find_custom_places(rule, &text, &reading)
    }

    /// Whether the type of the place's result can be proven: offline by the place's own
    /// finder, live by SingleStore's check of the whole model.
    fn can_prove_types(&self, place: &Place) -> bool {
        place.needs_engine.is_none() || self.options.connectivity == Connectivity::Live
    }

    #[cfg(test)]
    fn tampered(&self, rule: StyleRule, mut places: Vec<Place>) -> Vec<Place> {
        if let Some(tamper) = self.tamper {
            tamper(rule, &mut places);
        }
        places
    }

    fn has_changed(&self) -> bool {
        self.state.text != self.view.template.as_str()
    }

    /// The rules of the steps made because dbt S2 is live, whose types only the check
    /// on the warehouse proves.
    fn find_steps_waiting_for_the_check(&self) -> Vec<StyleRuleRef> {
        self.applied
            .iter()
            .filter(|step| step.places.iter().any(|place| place.needs_engine.is_some()))
            .map(|step| step.rule.clone())
            .collect()
    }

    /// The step of `rule` as left, with the reason the check gives.
    fn describe_dropped(&self, rule: &StyleRuleRef, reason: &str) -> Option<LeftPlace> {
        let step = self.applied.iter().find(|step| step.rule == *rule)?;
        let what = match step.places.len() {
            1 => STEP_NOT_CHANGED.to_string(),
            many => format!("the {many} {STEPS_NOT_CHANGED}"),
        };
        Some(LeftPlace {
            rule: Some(rule.clone()),
            line: step.places.first().map_or(1, |place| place.line),
            reason: format!("{what}: {reason}"),
        })
    }

    fn drop_step(&mut self, step: Step, places: &[Place], reason: &DropReason) {
        let line = places.first().map_or(1, |place| place.line);
        self.dropped.push(LeftPlace {
            rule: Some(step.rule_ref()),
            line,
            reason: reason.describe_left(places.len()),
        });
    }

    /// Makes the places, or the ones among them that prove, as one change of the text; the
    /// others are named with the reason of their own proof.
    fn try_places(
        &mut self,
        step: Step,
        places: &[Place],
    ) -> Result<AppliedRule, DropReason> {
        let attempt = self.try_together(step, places);
        let Err(reason) = attempt else {
            return attempt;
        };
        if places.len() < 2 {
            return Err(reason);
        }
        let mut proven: Vec<Place> = Vec::new();
        let mut unproven: Vec<Unproven> = Vec::new();
        // The places as a whole did not hold: the halves are what is asked next.
        let (first, second) = places.split_at(places.len() / 2);
        self.prove_in_halves(step, first, &mut proven, &mut unproven);
        self.prove_in_halves(step, second, &mut proven, &mut unproven);
        if proven.is_empty() {
            return Err(reason);
        }
        let applied = self.try_together(step, &proven)?;
        self.unproven.extend(unproven);
        Ok(applied)
    }

    /// Sorts the places that hold together from the ones that do not, by proving halves:
    /// a half that holds is proven once, so a few bad places among many cost a few
    /// proofs for each, not one for every place.
    fn prove_in_halves(
        &self,
        step: Step,
        places: &[Place],
        proven: &mut Vec<Place>,
        unproven: &mut Vec<Unproven>,
    ) {
        let Err(why) = self.prove_alone(step, places) else {
            proven.extend_from_slice(places);
            return;
        };
        match places {
            [place] => unproven.push(Unproven {
                rule: step.rule_ref(),
                nth: unproven.len(),
                line: place.line,
                reason: why.describe_left(1),
            }),
            _ => {
                let (first, second) = places.split_at(places.len() / 2);
                self.prove_in_halves(step, first, proven, unproven);
                self.prove_in_halves(step, second, proven, unproven);
            }
        }
    }

    /// The text with the line ends the file has: the rules write `\n`.
    pub(super) fn fit_line_ends(&self, text: String) -> String {
        match self.writes_crlf {
            true => to_windows_line_ends(&text),
            false => text,
        }
    }

    fn prove_alone(&self, step: Step, places: &[Place]) -> Result<(), DropReason> {
        let text = apply_places(&self.state.text, places);
        self.prove_step_of(step, &gather_introduced(places), &text)
            .map(|_| ())
    }

    fn try_together(
        &mut self,
        step: Step,
        places: &[Place],
    ) -> Result<AppliedRule, DropReason> {
        let (text, made, left) = apply_places_noting(&self.state.text, places);
        let text = self.fit_line_ends(text);
        if made.is_empty() {
            return Err(DropReason::NotWritten);
        }
        let renders = self.prove_step_of(step, &gather_introduced(&made), &text)?;
        if step.is_structure() {
            self.proven_text = Some(text.clone());
        }
        self.state = State { text, renders };
        self.places_wait = !left.is_empty();
        Ok(AppliedRule {
            rule: step.rule_ref(),
            places: made,
        })
    }

    /// The renders of the text, when the step holds: for a rule of the project, the
    /// tree in the house form its pattern makes (a replacement in SQL), then the
    /// columns.
    pub(super) fn prove_step_of(
        &self,
        step: Step,
        introduced: &[Introduced],
        text: &str,
    ) -> Result<Vec<CompiledRender>, DropReason> {
        match step {
            Step::BuiltIn(rule) => self.prove_step(rule, introduced, text),
            Step::Custom(rule) => self.prove_custom_step(rule, text),
        }
    }

    fn prove_custom_step(
        &self,
        rule: &CompiledCustomRule,
        text: &str,
    ) -> Result<Vec<CompiledRender>, DropReason> {
        let renders = self
            .world
            .render
            .render_model(&self.view.node.id, text)
            .map_err(|failure| DropReason::NotRendered(failure.message))?;
        if rule.pattern().replacement_kind() == Some(ReplacementKind::Sql) {
            self.prove_each_render(&renders, |before, after| {
                rule.pattern().compare_in_house_form(before, after)
            })?;
        }
        self.prove_result(text)?;
        Ok(renders)
    }

    /// The renders of the text, when the step that made it holds.
    pub(super) fn prove_step(
        &self,
        rule: StyleRule,
        introduced: &[Introduced],
        text: &str,
    ) -> Result<Vec<CompiledRender>, DropReason> {
        let renders = self
            .world
            .render
            .render_model(&self.view.node.id, text)
            .map_err(|failure| DropReason::NotRendered(failure.message))?;
        self.prove_on_the_tree(rule, introduced, &renders)?;
        if rule.kind() != super::RuleKind::Wording {
            self.prove_result(text)?;
        }
        Ok(renders)
    }

    /// The tree proof of a step, before its columns are proven: a wording rule's and a
    /// rewritten expression's in the rule's house form (the columns alone cannot see
    /// swapped branches or another condition), a structure rule's with what it introduced
    /// undone. A rule to decide without one fix written one way (`union-distinct`) has
    /// none.
    fn prove_on_the_tree(
        &self,
        rule: StyleRule,
        introduced: &[Introduced],
        renders: &[CompiledRender],
    ) -> Result<(), DropReason> {
        match rule {
            StyleRule::ImportsFirst
            | StyleRule::SubqueryToCte
            | StyleRule::FinalCte
            | StyleRule::QualifyColumns => {
                self.prove_same_query(rule, introduced, renders)
            }
            _ if rule.kind() == super::RuleKind::Wording || has_a_house_form(rule) => {
                self.prove_tree(rule, renders)
            }
            _ => Ok(()),
        }
    }

    /// Each render after the step, with what the step introduced undone, is the query
    /// the render before it was.
    fn prove_same_query(
        &self,
        rule: StyleRule,
        introduced: &[Introduced],
        renders: &[CompiledRender],
    ) -> Result<(), DropReason> {
        let before = &self.state.renders;
        let same_variants = before.len() == renders.len()
            && before
                .iter()
                .zip(renders)
                .all(|(old, new)| old.variant == new.variant);
        if !same_variants {
            return Err(DropReason::NotTheSameQuery(rule));
        }
        for (old, new) in before.iter().zip(renders) {
            match compare_once_undone(rule, introduced, old, new) {
                Undone::Same => {}
                Undone::Differs => return Err(DropReason::NotTheSameQuery(rule)),
                Undone::NoImport(entry) => {
                    return Err(self.judge_no_import(rule, entry));
                }
                Undone::Unreadable => return Err(DropReason::Unreadable),
            }
        }
        Ok(())
    }

    /// The reason of an import that the macro of the project writes as no import: the
    /// general one when the project writes its imports as CTEs.
    fn judge_no_import(&self, rule: StyleRule, entry: ImportFor) -> DropReason {
        let imports = &self.options.settings().imports;
        match (&imports.style, &imports.macro_name) {
            (ImportStyle::Macro, Some(macro_name)) => DropReason::NoImport {
                macro_name: macro_name.clone(),
                entry,
            },
            _ => DropReason::NotTheSameQuery(rule),
        }
    }

    /// Each render of the text reads as the one before it, in the form of the rule.
    fn prove_tree(
        &self,
        rule: StyleRule,
        renders: &[CompiledRender],
    ) -> Result<(), DropReason> {
        self.prove_each_render(renders, |before, after| match rule {
            StyleRule::CommentRemove => compare_apart_from_comments(before, after),
            _ => compare_in_house_form(rule, before, after),
        })
    }

    /// Each render of the text reads as the one before it, as `compare` says.
    fn prove_each_render(
        &self,
        renders: &[CompiledRender],
        compare: impl Fn(&str, &str) -> Likeness,
    ) -> Result<(), DropReason> {
        let before = &self.state.renders;
        let same_variants = before.len() == renders.len()
            && before
                .iter()
                .zip(renders)
                .all(|(old, new)| old.variant == new.variant);
        if !same_variants {
            return Err(DropReason::OtherTree);
        }
        for (old, new) in before.iter().zip(renders) {
            match compare(&old.sql, &new.sql) {
                Likeness::Same => {}
                Likeness::Differs => return Err(DropReason::OtherTree),
                Likeness::Unreadable => return Err(DropReason::Unreadable),
                Likeness::TooLarge => return Err(DropReason::TooLarge),
            }
        }
        Ok(())
    }

    /// The file with this text returns what it returned, from where it read it.
    fn prove_result(&self, text: &str) -> Result<(), DropReason> {
        let changes = self.make_change_set(text);
        let verdict = verify_columns(self.world, &changes);
        match verdict.differences.first() {
            None => Ok(()),
            Some(difference) => {
                Err(DropReason::OtherResult(describe_difference(difference)))
            }
        }
    }

    pub(super) fn make_change_set(&self, text: &str) -> ChangeSet {
        let original = self.view.template.as_str();
        let mut changes =
            ChangeSet::new("Refactor File".to_string(), Proof::SameResult);
        changes.edits = diff_lines(original, text)
            .into_iter()
            .map(|hunk| {
                Edit::replace(
                    self.file.clone(),
                    &self.view.template,
                    hunk.old,
                    &hunk.text,
                    None,
                )
            })
            .collect();
        changes
    }

    fn finish(self, name: &str) -> FileRefactoring {
        let changed = self.state.text != self.view.template.as_str();
        if changed && let Err(reason) = self.prove_final() {
            return self.answer_unproven(name, &reason);
        }
        let to_decide = self.find_to_decide();
        let left = self.gather_left();
        let columns = self.count_columns();
        let report = describe_report(&ReportOf {
            file: &self.view.path,
            applied: &self.applied,
            columns: Some(columns),
            types: &self.types,
            left: &left,
            to_decide: &to_decide,
        });
        let facts = Facts {
            report,
            columns,
            left,
            to_decide,
        };
        match changed {
            true => self.answer_changes(name, facts),
            false => self.answer_without_changes(name, facts),
        }
    }

    /// The whole text proven once more, unless the last step proved it already.
    fn prove_final(&self) -> Result<(), DropReason> {
        match self.proven_text.as_deref() == Some(self.state.text.as_str()) {
            true => Ok(()),
            false => self.prove_result(&self.state.text),
        }
    }

    fn answer_changes(&self, name: &str, facts: Facts) -> FileRefactoring {
        let (places, rules) = total(&self.applied);
        let mut changes = self.make_change_set(&self.state.text);
        changes.title = format!(
            "Refactor File to the house style: {} by {}",
            describe_count(places, "change", "changes"),
            describe_count(rules, "rule", "rules")
        );
        let message = applied_message(&Applied {
            file: name,
            changes: places,
            rules,
            columns: facts.columns,
            to_decide: facts.to_decide.len(),
        });
        FileRefactoring {
            outcome: FileOutcome::Changes,
            message,
            report: facts.report,
            changes: Some(changes),
            places,
            rules,
            to_decide: facts.to_decide.len(),
            changed_by_rule: self.count_places_per_rule(),
            left_places: facts.left,
            decide_places: facts.to_decide,
            reason: None,
        }
    }

    /// Nothing is changed: either nothing is to do, or the steps that were to be made
    /// were dropped.
    fn answer_without_changes(&self, name: &str, facts: Facts) -> FileRefactoring {
        let dropped_something = !self.dropped.is_empty();
        let (left, to_decide) = (facts.left.len(), facts.to_decide.len());
        let (outcome, message) = match dropped_something {
            true => (FileOutcome::NothingProven, nothing_proven_message(name)),
            false if left + to_decide > 0 => (
                FileOutcome::NothingToDo,
                nothing_changed_message(name, left, to_decide),
            ),
            false => (FileOutcome::NothingToDo, nothing_to_do_message(name)),
        };
        let has_something_to_say =
            !facts.left.is_empty() || !facts.to_decide.is_empty() || dropped_something;
        FileRefactoring {
            report: if has_something_to_say {
                facts.report
            } else {
                String::new()
            },
            to_decide: facts.to_decide.len(),
            left_places: facts.left,
            decide_places: facts.to_decide,
            ..FileRefactoring::answer(outcome, message)
        }
    }

    fn answer_unproven(&self, name: &str, reason: &DropReason) -> FileRefactoring {
        let mut left = self.dropped.clone();
        left.push(LeftPlace {
            rule: None,
            line: 1,
            reason: format!("{NOTHING_CHANGED}: {}", reason.describe()),
        });
        let report = describe_report(&ReportOf {
            file: &self.view.path,
            applied: &[],
            columns: None,
            types: &self.types,
            left: &left,
            to_decide: &[],
        });
        FileRefactoring {
            report,
            left_places: left,
            ..FileRefactoring::answer(
                FileOutcome::NothingProven,
                nothing_proven_message(name),
            )
        }
    }

    fn count_places_per_rule(&self) -> Vec<RulePlaces> {
        self.applied
            .iter()
            .map(|step| RulePlaces {
                rule: step.rule.clone(),
                places: step.places.len(),
            })
            .collect()
    }

    /// The columns the model returns, as the file on screen has them.
    fn count_columns(&self) -> usize {
        self.view
            .renders
            .first()
            .map_or(0, |render| render.lineage.outputs.len())
    }

    /// The places the rules would change if they could: those that stay, and the steps
    /// that were dropped.
    fn gather_left(&self) -> Vec<LeftPlace> {
        let mut left: Vec<LeftPlace> = self
            .dropped
            .iter()
            .map(|dropped| self.place_in_final_text(dropped))
            .collect();
        left.extend(
            self.unproven
                .iter()
                .map(|unproven| self.place_of_unproven(unproven)),
        );
        for rule in self.options.order_steps() {
            if !self.options.is_wanted(rule, &self.allowed) {
                continue;
            }
            for place in self.find(rule, &self.state) {
                let reason = match self.can_prove_types(&place) {
                    true => place.blocked,
                    false => place.blocked.or(place.needs_engine),
                };
                if let Some(reason) = reason {
                    left.push(LeftPlace {
                        rule: Some(rule.into()),
                        line: place.line,
                        reason,
                    });
                }
            }
        }
        let options = self.options;
        for rule in options.rules.custom_rules() {
            let steps = options.is_custom_wanted(rule, &self.allowed)
                && options.makes_custom(rule);
            if !steps {
                continue;
            }
            for place in self.find_custom(rule, &self.state) {
                let reason = match self.can_prove_types(&place) {
                    true => place.blocked,
                    false => place.blocked.or(place.needs_engine),
                };
                if let Some(reason) = reason {
                    left.push(LeftPlace {
                        rule: Some(StyleRuleRef::Custom(rule.id().clone())),
                        line: place.line,
                        reason,
                    });
                }
            }
        }
        left.sort_by_key(|place| place.line);
        left
    }

    /// A place that failed its own proof, by the line it has in the text the steps left.
    fn place_of_unproven(&self, unproven: &Unproven) -> LeftPlace {
        let makeable = match &unproven.rule {
            StyleRuleRef::BuiltIn(rule) => self.find_makeable(*rule, &self.state),
            StyleRuleRef::Custom(id) => self
                .options
                .rules
                .custom_rules()
                .iter()
                .find(|rule| rule.id() == id)
                .map(|rule| self.find_makeable_of(Step::Custom(rule), &self.state))
                .unwrap_or_default(),
        };
        let line = makeable
            .get(unproven.nth)
            .map_or(unproven.line, |place| place.line);
        LeftPlace {
            rule: Some(unproven.rule.clone()),
            line,
            reason: unproven.reason.clone(),
        }
    }

    /// A dropped step by the line its first place has in the text the steps left.
    fn place_in_final_text(&self, dropped: &LeftPlace) -> LeftPlace {
        let first_place = |rule: &StyleRuleRef| match rule {
            StyleRuleRef::BuiltIn(rule) => self
                .find(*rule, &self.state)
                .into_iter()
                .find(Place::is_rewritten),
            StyleRuleRef::Custom(id) => self
                .options
                .rules
                .custom_rules()
                .iter()
                .find(|rule| rule.id() == id)
                .and_then(|rule| {
                    self.find_custom(rule, &self.state)
                        .into_iter()
                        .find(Place::is_rewritten)
                }),
        };
        let line = dropped
            .rule
            .as_ref()
            .and_then(first_place)
            .map_or(dropped.line, |place| place.line);
        LeftPlace {
            line,
            ..dropped.clone()
        }
    }

    fn find_to_decide(&self) -> Vec<DecidePlace> {
        let mut found = Vec::new();
        for rule in StyleRule::ALL {
            let wanted = rule.kind() == super::RuleKind::Decide;
            if !wanted || !self.options.is_wanted(rule, &self.allowed) {
                continue;
            }
            // A decided rule's place with a fix is a change, or left with its reason;
            // one that is blocked is left with it too.
            let decided = self.options.is_decided(rule);
            for place in self.find(rule, &self.state) {
                let made_by_decision =
                    decided && (!place.fixes.is_empty() || place.blocked.is_some());
                if place.shown_at.is_some() && !made_by_decision {
                    found.push(DecidePlace {
                        rule: rule.into(),
                        line: place.line,
                        what: place.what,
                    });
                }
            }
        }
        let options = self.options;
        for rule in options.rules.custom_rules() {
            let wanted = options.is_custom_wanted(rule, &self.allowed)
                && !options.makes_custom(rule);
            if !wanted {
                continue;
            }
            for place in self.find_custom(rule, &self.state) {
                if place.shown_at.is_some() && place.finding == Finding::Hint {
                    found.push(DecidePlace {
                        rule: StyleRuleRef::Custom(rule.id().clone()),
                        line: place.line,
                        what: place.what,
                    });
                }
            }
        }
        found.sort_by_key(|place| place.line);
        found
    }
}

/// What the first fix of each place says it introduces.
pub(crate) fn gather_introduced(places: &[Place]) -> Vec<Introduced> {
    let mut introduced: Vec<Introduced> = Vec::new();
    for item in places
        .iter()
        .filter_map(|place| place.fixes.first())
        .flat_map(|fix| fix.introduced.iter())
    {
        if !introduced.iter().any(|known| known.is_same_as(item)) {
            introduced.push(item.clone());
        }
    }
    introduced
}

/// Whether every line of the text ends with `\r\n`: a file that mixes them is left as it
/// is mixed.
fn uses_windows_line_ends(text: &str) -> bool {
    let with_return = text.matches("\r\n").count();
    with_return > 0 && with_return == text.matches('\n').count()
}

/// The text with each `\n` that no `\r` is before written `\r\n`.
fn to_windows_line_ends(text: &str) -> String {
    let mut written = String::with_capacity(text.len() + text.len() / 16);
    let mut previous = ' ';
    for character in text.chars() {
        if character == '\n' && previous != '\r' {
            written.push('\r');
        }
        written.push(character);
        previous = character;
    }
    written
}

/// The text with every edit of the places made.
pub(crate) fn apply_places(text: &str, places: &[Place]) -> String {
    apply_places_noting(text, places).0
}

/// The text with every edit of the places made, the places that are made, and the places
/// that are not: an edit of each starts inside an edit of another (a cast in a cast), and
/// it waits for the next round.
pub(crate) fn apply_places_noting(
    text: &str,
    places: &[Place],
) -> (String, Vec<Place>, Vec<Place>) {
    let edits: Vec<Rewrite> = places
        .iter()
        .filter_map(|place| place.fixes.first())
        .flat_map(|fix| fix.edits.iter().cloned())
        .collect();
    let (written, skipped) = apply_rewrites_noting(text, &edits);
    let waits = |place: &Place| {
        place
            .fixes
            .first()
            .is_some_and(|fix| fix.edits.iter().any(|edit| skipped.contains(edit)))
    };
    let (left, made) = places.iter().cloned().partition(waits);
    (written, made, left)
}

/// What differs, in a sentence.
fn describe_difference(difference: &Difference) -> String {
    match &difference.kind {
        DifferenceKind::NotRendered { message } => {
            format!(
                "it did not render ({})",
                message.lines().next().unwrap_or_default()
            )
        }
        DifferenceKind::NotTraced => "it could not be traced".to_string(),
        DifferenceKind::Variants => "it renders in other versions".to_string(),
        DifferenceKind::Outputs { what }
        | DifferenceKind::Schema { what }
        | DifferenceKind::RowDependencies { what }
        | DifferenceKind::RelationsRead { what }
        | DifferenceKind::Issues { what }
        | DifferenceKind::Symbols { what } => what.clone(),
        DifferenceKind::Unresolved { name } => format!("`{name}` is not found"),
        DifferenceKind::ReadsOther { name, other } => {
            format!("`{name}` reads `{other}`")
        }
        DifferenceKind::Ambiguous { name, holders } => format!(
            "`{name}` could come from {}",
            holders
                .iter()
                .map(|holder| format!("`{holder}`"))
                .collect::<Vec<_>>()
                .join(" or ")
        ),
        DifferenceKind::NotAColumn { name } => format!("`{name}` is not a column"),
        DifferenceKind::DuplicateName { name } => {
            format!("two columns are named `{name}`")
        }
    }
}

/// The project's files, with the model's file as the text of the pipeline has it.
struct StateFiles<'f> {
    base: &'f dyn ProjectFiles,
    file: &'f Path,
    text: &'f str,
}

impl ProjectFiles for StateFiles<'_> {
    fn read_file(&self, path: &Path) -> Option<String> {
        match path == self.file {
            true => Some(self.text.to_string()),
            false => self.base.read_file(path),
        }
    }

    fn list_files(&self) -> Vec<PathBuf> {
        self.base.list_files()
    }

    fn list_script_files(&self) -> Vec<PathBuf> {
        self.base.list_script_files()
    }

    fn has_file(&self, path: &Path) -> bool {
        path == self.file || self.base.has_file(path)
    }

    fn links_outside(&self, path: &Path) -> bool {
        self.base.links_outside(path)
    }

    fn package_folder(&self) -> PathBuf {
        self.base.package_folder()
    }
}
