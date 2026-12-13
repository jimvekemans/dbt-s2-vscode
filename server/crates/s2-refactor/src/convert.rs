//! Convert to dbt Model: the tables a file names by hand are written as `ref()` and
//! `source()`, and the result is proven by rendering it again.

use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use s2_catalog::RelationKey;
use s2_draft::{
    ProjectNames, ScratchModel, ScratchSource, ScratchText, Severity, SqlReadiness,
    prepare_scratch_text,
};
use s2_graph::IndexedProject;
use s2_lineage::{LineageContext, SymbolKind, SymbolTarget, trace_query};
use s2_project::{CompiledRender, NodeKind, ProjectNode};
use s2_sql::sqlparser::ast::{Ident, ObjectName, ObjectNamePart, VisitMut, VisitorMut};
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{
    Query, SqlText, Statement, StatementOutcome, TextSpan, locate_span, locate_tokens,
    parse_statements, parse_statements_tolerantly,
};

use crate::World;
use crate::changes::{ChangeSet, Edit, Proof, apply_edits};
use crate::column::{Ambiguity, ModelFault, find_error};
use crate::hand_reads::{HandRead, gather_hand_reads, is_same_relation};
use crate::refusal::Refusal;
use crate::style::Likeness;
use crate::view::{ModelView, RenderView};

/// How many places were written as each call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Replaced {
    pub refs: usize,
    pub sources: usize,
}

impl Replaced {
    pub fn total(&self) -> usize {
        self.refs + self.sources
    }
}

/// A table that stays as it was written, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftTable {
    pub written: String,
    pub line: u64,
    pub reason: String,
}

/// The tables of a model of the project, written as calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The edits of the model's file; none when nothing was written.
    pub changes: ChangeSet,
    pub replaced: Replaced,
    pub left: Vec<LeftTable>,
    /// The tables the file reads that the project does not have, as `database.table`.
    pub unknown_tables: Vec<String>,
}

/// The tables of scratch SQL, written as calls: the text of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScratchConversion {
    pub text: String,
    pub replaced: Replaced,
    pub left: Vec<LeftTable>,
    pub unknown_tables: Vec<String>,
}

/// Why a file is not converted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConvertRefusal {
    #[error(
        "{} is not a model of the project: Convert to dbt Model works on a model, or on SQL outside the project.",
        .file.display()
    )]
    NotAModel { file: PathBuf },
    #[error("There is no SQL statement here to make a model of.")]
    NoStatement,
    #[error("A model is one select, and this has {count} statements.")]
    SeveralStatements { count: usize },
    #[error(
        "A model is one select, and this statement is not one: it starts with `{word}`."
    )]
    NotASelect { word: String },
    #[error(
        "This SQL has an error on line {line}. Fix it first: a model is only made from SQL that reads."
    )]
    Broken { line: u64 },
    #[error(
        "A Jinja tag of this SQL is not closed. Close it first: a model is only made from SQL that reads."
    )]
    UnclosedJinja,
}

impl From<ConvertRefusal> for Refusal {
    fn from(refusal: ConvertRefusal) -> Refusal {
        Refusal::Convert(refusal)
    }
}

/// Why a place stays as it was written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum NotProven {
    #[error("it would compile to other SQL")]
    OtherQuery,
    #[error("the model would not render with it")]
    NotRendered,
    #[error("the compiled SQL cannot be read to compare it")]
    Unreadable,
    #[error("it does not hold together with the others")]
    NotTogether,
}

/// What writes a relation, and so what a call that reads it is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Writer {
    Ref {
        package: Option<String>,
        name: String,
    },
    Source {
        source: String,
        table: String,
    },
}

impl Writer {
    /// The call, as dbt S2 writes it; `None` when a name could not be written in quotes.
    fn write_call(&self) -> Option<String> {
        match self {
            Writer::Ref {
                package: None,
                name,
            } => Some(format!("{{{{ ref({}) }}}}", quote(name)?)),
            Writer::Ref {
                package: Some(package),
                name,
            } => Some(format!(
                "{{{{ ref({}, {}) }}}}",
                quote(package)?,
                quote(name)?
            )),
            Writer::Source { source, table } => Some(format!(
                "{{{{ source({}, {}) }}}}",
                quote(source)?,
                quote(table)?
            )),
        }
    }

    fn is_ref(&self) -> bool {
        matches!(self, Writer::Ref { .. })
    }
}

/// A name in single quotes; `None` for one that a call would need an escape for.
fn quote(name: &str) -> Option<String> {
    let plain = !name.contains(['\'', '\\']) && !name.chars().any(char::is_control);
    plain.then(|| format!("'{name}'"))
}

/// A table of the file that a call reads: where it is written, and what to write.
#[derive(Debug, Clone)]
struct ConvertPlace {
    span: TextSpan,
    written: String,
    line: u64,
    writer: Writer,
    call: String,
}

/// What the places of a file come to, before they are proven.
#[derive(Default)]
struct Found {
    places: Vec<ConvertPlace>,
    left: Vec<LeftTable>,
    /// As `database.table`, once each.
    unknown: Vec<String>,
}

impl Found {
    fn add_unknown(&mut self, relation: &RelationKey) {
        let name = format!("{}.{}", relation.database, relation.table);
        let folded = name.to_lowercase();
        if !self
            .unknown
            .iter()
            .any(|known| known.to_lowercase() == folded)
        {
            self.unknown.push(name);
        }
    }
}

/// Every table of the file that the project has, written by its name, written as
/// `ref()` or `source()`; each place that does not compile to the same SQL stays.
pub fn plan_convert(world: &World, file: &Path) -> Result<Conversion, Refusal> {
    let view =
        world
            .find_view_of_file(file)
            .ok_or_else(|| ConvertRefusal::NotAModel {
                file: file.to_path_buf(),
            })?;
    refuse_unread_model(&view)?;
    let reads = gather_hand_reads(&view);
    let found = sort_reads(world.project, &reads, &view.template);
    let proof = ModelProof {
        world,
        view: &view,
        file,
    };
    let (kept, unproven) = sort_by_proof(found.places, &|places| proof.prove(places));
    Ok(Conversion {
        changes: make_changes(&view, file, &kept),
        replaced: count_replaced(&kept),
        left: gather_left(found.left, unproven),
        unknown_tables: found.unknown,
    })
}

/// A model that does not render, parse or trace is not read well enough to prove.
fn refuse_unread_model(view: &ModelView) -> Result<(), Refusal> {
    match find_error(view, Ambiguity::Allowed) {
        Some((ModelFault::NotTraced, line)) => Err(Refusal::ChangeFileError {
            file: view.path.clone(),
            line,
        }),
        _ => Ok(()),
    }
}

fn count_replaced(places: &[ConvertPlace]) -> Replaced {
    let refs = places.iter().filter(|place| place.writer.is_ref()).count();
    Replaced {
        refs,
        sources: places.len() - refs,
    }
}

fn gather_left(
    mut left: Vec<LeftTable>,
    unproven: Vec<(ConvertPlace, NotProven)>,
) -> Vec<LeftTable> {
    left.extend(unproven.into_iter().map(|(place, why)| LeftTable {
        written: place.written,
        line: place.line,
        reason: why.to_string(),
    }));
    left.sort_by_key(|table| table.line);
    left
}

/// Which of the relations the project has, by what writes it.
fn sort_reads(project: &IndexedProject, reads: &[HandRead], text: &SqlText) -> Found {
    let mut found = Found::default();
    for read in reads {
        let line = text.line_column(read.span.start).line;
        let left = |reason: &str| LeftTable {
            written: read.written.clone(),
            line,
            reason: reason.to_string(),
        };
        match find_writers(project, &read.relation).as_slice() {
            [] => found.add_unknown(&read.relation),
            [writer] => match writer.write_call() {
                Some(call) => found.places.push(ConvertPlace {
                    span: read.span,
                    written: read.written.clone(),
                    line,
                    writer: writer.clone(),
                    call,
                }),
                None => found
                    .left
                    .push(left("its name cannot be written in a call")),
            },
            _ => found
                .left
                .push(left("more than one node of the project writes it")),
        }
    }
    found
}

/// The nodes of the project that write the relation: a model, seed or snapshot is read
/// through `ref()`, a source through `source()`. An ephemeral model writes nothing.
fn find_writers(project: &IndexedProject, relation: &RelationKey) -> Vec<Writer> {
    project
        .snapshot
        .enabled_nodes()
        .filter(|node| {
            is_same_relation(&node.relation, relation) && !node.is_ephemeral()
        })
        .filter_map(|node| describe_writer(project, node))
        .collect()
}

fn describe_writer(project: &IndexedProject, node: &ProjectNode) -> Option<Writer> {
    match node.kind {
        NodeKind::Source => {
            let parts: Vec<&str> = node.id.0.splitn(4, '.').collect();
            let [_, _, source, table] = parts.as_slice() else {
                return None;
            };
            Some(Writer::Source {
                source: source.to_string(),
                table: table.to_string(),
            })
        }
        NodeKind::Model | NodeKind::Seed | NodeKind::Snapshot => {
            let package = node.id.0.split('.').nth(1).filter(|package| {
                !package.is_empty() && *package != project.snapshot.project_name
            });
            Some(Writer::Ref {
                package: package.map(str::to_string),
                name: node.name.clone(),
            })
        }
    }
}

/// Splits the places into the ones that hold as one change and the ones that do not,
/// each with its reason: a few bad places among many cost a few proofs each.
fn sort_by_proof(
    places: Vec<ConvertPlace>,
    proves: &dyn Fn(&[ConvertPlace]) -> Result<(), NotProven>,
) -> (Vec<ConvertPlace>, Vec<(ConvertPlace, NotProven)>) {
    let mut kept = Vec::new();
    let mut left = Vec::new();
    sort_in_halves(places, proves, &mut kept, &mut left);
    if !left.is_empty() && !kept.is_empty() && proves(&kept).is_err() {
        left.extend(kept.drain(..).map(|place| (place, NotProven::NotTogether)));
    }
    (kept, left)
}

fn sort_in_halves(
    mut places: Vec<ConvertPlace>,
    proves: &dyn Fn(&[ConvertPlace]) -> Result<(), NotProven>,
    kept: &mut Vec<ConvertPlace>,
    left: &mut Vec<(ConvertPlace, NotProven)>,
) {
    if places.is_empty() {
        return;
    }
    match proves(&places) {
        Ok(()) => kept.extend(places),
        Err(why) if places.len() == 1 => left.push((places.remove(0), why)),
        Err(_) => {
            let second = places.split_off(places.len() / 2);
            sort_in_halves(places, proves, kept, left);
            sort_in_halves(second, proves, kept, left);
        }
    }
}

fn prepare_edits(file: &Path, text: &SqlText, places: &[ConvertPlace]) -> Vec<Edit> {
    places
        .iter()
        .map(|place| {
            Edit::replace(file.to_path_buf(), text, place.span, &place.call, None)
        })
        .collect()
}

fn make_changes(view: &ModelView, file: &Path, places: &[ConvertPlace]) -> ChangeSet {
    let title = describe_title(file, &count_replaced(places));
    let mut changes = ChangeSet::new(title, Proof::SameQuery);
    changes.edits = prepare_edits(file, &view.template, places);
    changes
}

fn describe_title(file: &Path, replaced: &Replaced) -> String {
    let total = replaced.total();
    let tables = match total {
        1 => "1 table".to_string(),
        0 => "no table".to_string(),
        many => format!("{many} tables"),
    };
    format!(
        "Write {tables} of {} as {}",
        file.display(),
        describe_calls(replaced)
    )
}

fn describe_calls(replaced: &Replaced) -> &'static str {
    match (replaced.refs > 0, replaced.sources > 0) {
        (true, false) => "ref()",
        (false, true) => "source()",
        _ => "ref() or source()",
    }
}

/// Renders the model with some places written, and compares it with what it renders
/// now.
struct ModelProof<'a, 'w> {
    world: &'a World<'w>,
    view: &'a ModelView<'w>,
    file: &'a Path,
}

impl ModelProof<'_, '_> {
    fn prove(&self, places: &[ConvertPlace]) -> Result<(), NotProven> {
        let edits = prepare_edits(self.file, &self.view.template, places);
        let text = apply_edits(self.view.template.as_str(), &edits);
        let renders = self
            .world
            .render
            .render_model(&self.view.node.id, &text)
            .map_err(|_| NotProven::NotRendered)?;
        let default = &self.world.project.snapshot.default_database.0;
        compare_renders(&self.view.renders, &renders, default)
    }
}

/// Every render after is the query the render before was, variant by variant.
fn compare_renders(
    before: &[RenderView],
    after: &[CompiledRender],
    default_database: &str,
) -> Result<(), NotProven> {
    let same_variants = before.len() == after.len()
        && before
            .iter()
            .zip(after)
            .all(|(old, new)| old.variant == new.variant);
    if !same_variants {
        return Err(NotProven::OtherQuery);
    }
    for (old, new) in before.iter().zip(after) {
        match compare_in_relation_form(default_database, &old.render.sql, &new.sql) {
            Likeness::Same => {}
            Likeness::Differs => return Err(NotProven::OtherQuery),
            Likeness::Unreadable | Likeness::TooLarge => {
                return Err(NotProven::Unreadable);
            }
        }
    }
    Ok(())
}

/// Whether the SQL before and after is one tree once every name of a relation is
/// written in full, without quotes: a name without a database has the default one.
fn compare_in_relation_form(
    default_database: &str,
    before: &str,
    after: &str,
) -> Likeness {
    let (Some(before), Some(after)) = (
        read_in_relation_form(default_database, before),
        read_in_relation_form(default_database, after),
    ) else {
        return Likeness::Unreadable;
    };
    match before == after {
        true => Likeness::Same,
        false => Likeness::Differs,
    }
}

fn read_in_relation_form(default_database: &str, sql: &str) -> Option<Vec<Statement>> {
    let parsed = parse_statements(sql);
    if !parsed.problems.is_empty() {
        return None;
    }
    let mut trees: Vec<Statement> = parsed
        .statements
        .into_iter()
        .map(|parsed| parsed.statement)
        .collect();
    for tree in &mut trees {
        let _ = tree.visit(&mut RelationForm { default_database });
    }
    Some(trees)
}

/// The name of a relation in full: its parts with no quotes, the database first. The
/// case of a name stays: SingleStore compares table names exactly.
struct RelationForm<'d> {
    default_database: &'d str,
}

impl VisitorMut for RelationForm<'_> {
    type Break = ();

    fn pre_visit_relation(&mut self, relation: &mut ObjectName) -> ControlFlow<()> {
        let mut parts: Vec<Ident> = relation
            .0
            .iter()
            .filter_map(|part| match part {
                ObjectNamePart::Identifier(ident) => Some(Ident::new(&ident.value)),
                _ => None,
            })
            .collect();
        if parts.len() != relation.0.len() {
            return ControlFlow::Continue(());
        }
        if parts.len() == 1 {
            parts.insert(0, Ident::new(self.default_database));
        }
        relation.0 = parts.into_iter().map(ObjectNamePart::Identifier).collect();
        ControlFlow::Continue(())
    }
}

/// Scratch SQL as the text of a model: one select, its tables written as calls, its
/// closing `;` gone.
pub fn plan_convert_scratch(
    project: &IndexedProject,
    text: &str,
) -> Result<ScratchConversion, Refusal> {
    let names = describe_names(project);
    let scratch = prepare_scratch_text(text, &names);
    if scratch.readiness != SqlReadiness::Ready {
        return Err(ConvertRefusal::UnclosedJinja.into());
    }
    let select = read_one_select(text, &scratch)?;
    let original = SqlText::new(text);
    let reads = gather_scratch_reads(project, &scratch, &select.query, text);
    let found = sort_reads(project, &reads, &original);
    let proof = ScratchProof {
        project,
        names: &names,
        text,
        before: read_in_relation_form(&default_database_of(project), &scratch.sql),
        errors_before: count_errors(&scratch),
    };
    let (kept, unproven) = sort_by_proof(found.places, &|places| proof.prove(places));
    Ok(ScratchConversion {
        text: write_model_text(text, &kept, &select.semicolons),
        replaced: count_replaced(&kept),
        left: gather_left(found.left, unproven),
        unknown_tables: found.unknown,
    })
}

fn default_database_of(project: &IndexedProject) -> String {
    project.snapshot.default_database.0.clone()
}

/// What `ref` and `source` can name, as the SQL the server fills in for them: every
/// model, seed and snapshot is a `ref`, since the file is a model once written.
fn describe_names(project: &IndexedProject) -> ProjectNames {
    let mut names = ProjectNames::default();
    for node in project
        .snapshot
        .enabled_nodes()
        .filter(|node| !node.is_ephemeral())
    {
        let relation = quote_relation(&node.relation);
        match describe_writer(project, node) {
            Some(Writer::Source { source, table }) => {
                names.sources.push(ScratchSource {
                    source,
                    table,
                    relation,
                })
            }
            Some(Writer::Ref { name, .. }) => {
                names.models.push(ScratchModel { name, relation })
            }
            None => {}
        }
    }
    names
}

/// `` `database`.`table` ``, a backtick in a name doubled.
fn quote_relation(key: &RelationKey) -> String {
    let quote = |name: &str| format!("`{}`", name.replace('`', "``"));
    format!("{}.{}", quote(&key.database), quote(&key.table))
}

/// The one query of scratch SQL, and the `;` that end it.
struct OneSelect {
    query: Box<Query>,
    /// In the text as written.
    semicolons: Vec<TextSpan>,
}

fn read_one_select(text: &str, scratch: &ScratchText) -> Result<OneSelect, Refusal> {
    let outcomes = parse_statements_tolerantly(&scratch.sql);
    let outcome = match outcomes.as_slice() {
        [] => return Err(ConvertRefusal::NoStatement.into()),
        [one] => one,
        many => {
            let count = many.len();
            return Err(ConvertRefusal::SeveralStatements { count }.into());
        }
    };
    match outcome {
        StatementOutcome::Broken { problem, .. } => {
            let at = scratch.map.locate_in_original(problem.at);
            let line = SqlText::new(text).line_column(at.start).line;
            Err(ConvertRefusal::Broken { line }.into())
        }
        StatementOutcome::Parsed { statement, span } => match statement.as_ref() {
            Statement::Query(query) => Ok(OneSelect {
                query: query.clone(),
                semicolons: find_semicolons(text, scratch, span.end),
            }),
            _ => {
                let word = describe_first_word(&scratch.sql[span.start..span.end]);
                Err(ConvertRefusal::NotASelect { word }.into())
            }
        },
    }
}

fn describe_first_word(statement: &str) -> String {
    statement
        .chars()
        .take_while(|c| c.is_alphabetic())
        .take(24)
        .flat_map(char::to_lowercase)
        .collect()
}

/// The `;` after the statement, in the text as written.
fn find_semicolons(text: &str, scratch: &ScratchText, after: usize) -> Vec<TextSpan> {
    let Some(tokens) = locate_tokens(&scratch.sql) else {
        return Vec::new();
    };
    tokens
        .iter()
        .filter(|located| {
            located.token == Token::SemiColon && located.span.start >= after
        })
        .map(|located| scratch.map.locate_in_original(located.span))
        .filter(|span| text.get(span.start..span.end) == Some(";"))
        .collect()
}

/// Every table of the query that stands in the text as written, in the text as written.
fn gather_scratch_reads(
    project: &IndexedProject,
    scratch: &ScratchText,
    query: &Query,
    text: &str,
) -> Vec<HandRead> {
    let sql = SqlText::new(&scratch.sql);
    let context = LineageContext {
        schemas: &project.catalog,
        default_database: project.snapshot.default_database.clone(),
        model: None,
        injected_models: &[],
    };
    let traced = catch_unwind(AssertUnwindSafe(|| trace_query(query, &sql, &context)));
    let Ok(lineage) = traced else {
        return Vec::new();
    };
    let produced = scratch.map.produced_spans();
    let mut reads: Vec<HandRead> = Vec::new();
    for symbol in &lineage.symbols {
        let read = read_scratch_symbol(symbol, &sql, scratch, text, &produced);
        if let Some(read) =
            read.filter(|read| !reads.iter().any(|known| known.span == read.span))
        {
            reads.push(read);
        }
    }
    reads.sort_by_key(|read| read.span.start);
    reads
}

/// The table a symbol names, when its name stands in the text as written.
fn read_scratch_symbol(
    symbol: &s2_lineage::Symbol,
    sql: &SqlText,
    scratch: &ScratchText,
    text: &str,
    produced: &[TextSpan],
) -> Option<HandRead> {
    if symbol.kind != SymbolKind::Relation {
        return None;
    }
    let SymbolTarget::Relation(relation) = symbol.targets.first()? else {
        return None;
    };
    let at = locate_span(sql, symbol.at)?;
    if produced
        .iter()
        .any(|span| span.start < at.end && at.start < span.end)
    {
        return None;
    }
    let span = scratch.map.locate_in_original(at);
    let written = sql.slice(at);
    (text.get(span.start..span.end) == Some(written)).then(|| HandRead {
        relation: relation.clone(),
        span,
        written: written.to_string(),
    })
}

/// The text with the places written, the `;` gone, one line end at the end.
fn write_model_text(
    text: &str,
    places: &[ConvertPlace],
    semicolons: &[TextSpan],
) -> String {
    let sql = SqlText::new(text);
    let mut edits = prepare_edits(Path::new(""), &sql, places);
    edits.extend(
        semicolons
            .iter()
            .map(|span| Edit::replace(PathBuf::new(), &sql, *span, "", None)),
    );
    let written = apply_edits(text, &edits);
    format!("{}\n", written.trim_end())
}

/// Renders the scratch text again with some places written, as the server fills in
/// `ref` and `source`, and compares the trees.
struct ScratchProof<'a> {
    project: &'a IndexedProject,
    names: &'a ProjectNames,
    text: &'a str,
    /// The tree of the SQL as it is; `None` when it does not parse.
    before: Option<Vec<Statement>>,
    errors_before: usize,
}

impl ScratchProof<'_> {
    fn prove(&self, places: &[ConvertPlace]) -> Result<(), NotProven> {
        let sql = SqlText::new(self.text);
        let edits = prepare_edits(Path::new(""), &sql, places);
        let written = apply_edits(self.text, &edits);
        let after = prepare_scratch_text(&written, self.names);
        if after.readiness != SqlReadiness::Ready {
            return Err(NotProven::Unreadable);
        }
        // A name no model or source has is left as written, and a problem says so.
        if count_errors(&after) > self.errors_before {
            return Err(NotProven::OtherQuery);
        }
        let default = default_database_of(self.project);
        let (Some(before), Some(after)) =
            (&self.before, read_in_relation_form(&default, &after.sql))
        else {
            return Err(NotProven::Unreadable);
        };
        match *before == after {
            true => Ok(()),
            false => Err(NotProven::OtherQuery),
        }
    }
}

fn count_errors(scratch: &ScratchText) -> usize {
    scratch
        .problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .count()
}

/// What was written, and what stayed as it was and why: the answer's sentence.
pub fn describe_conversion(replaced: &Replaced, left: &[LeftTable]) -> String {
    let mut sentence = describe_written(replaced);
    if !left.is_empty() {
        sentence.push_str(&format!(" Left as written: {}.", describe_left(left)));
    }
    sentence
}

fn describe_written(replaced: &Replaced) -> String {
    match replaced.total() {
        0 => "No table is written as ref() or source().".to_string(),
        1 => format!("Wrote 1 table as {}.", describe_calls(replaced)),
        many => format!("Wrote {many} tables as {}.", describe_calls(replaced)),
    }
}

/// The first three places, each with its line and reason, and how many more.
fn describe_left(left: &[LeftTable]) -> String {
    const NAMED: usize = 3;
    let mut parts: Vec<String> = left
        .iter()
        .take(NAMED)
        .map(|table| {
            format!(
                "{} on line {} ({})",
                table.written, table.line, table.reason
            )
        })
        .collect();
    if left.len() > NAMED {
        parts.push(format!("and {} more", left.len() - NAMED));
    }
    parts.join(", ")
}
