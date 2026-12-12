//! The declarative patterns of a project's own rules: SQL with `$x`, `$...args` and
//! `$_` where anything may stand, parsed by the same parser as the models and matched
//! on the tree. A pattern is compiled once; a bad one is a `PatternError` that names
//! what is wrong, never a panic.
//!
//! What compiles: one SQL expression (not a clause or a statement), whose variables
//! stand for expressions; a variadic `$...xs` only as the last argument of a call. A
//! replacement is SQL over the pattern's variables, or one Jinja call
//! `{{ macro(...) }}`; no block tag. Parentheses of a pattern only group.

mod form;
mod locate;
mod render;
mod scan;
mod shape;

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    Expr, FunctionArg, FunctionArgExpr, FunctionArguments, Visit, Visitor,
};
use s2_sql::{ParsedSql, TextSpan};

use self::form::{NoForm, put_in_tree_form, read_in_tree_form};
use self::locate::locate_expression;
use self::render::{
    Plan, find_slots, instantiate_variadics, is_compound_tree, write_replacement,
};
use self::scan::{Reading, Scanned, VariableKind, scan};
use self::shape::{
    Matcher, Shape, ShapeFault, build_shape, has_operand_places, is_single_term,
    read_atom,
};
use super::file_style::WordCase;
use super::house::Likeness;
use super::options::{CaptureGuard, PatternSource, ReplacementTemplate};
use super::sql::{Sql, try_parse_expression};

/// The longest pattern or replacement, in bytes.
const MOST_SOURCE_BYTES: usize = 2_000;
/// The most variables of a pattern.
const MOST_VARIABLES: usize = 16;
/// How deep in a statement a pattern is matched.
const MOST_TREE_DEPTH: usize = 100;

/// Why a pattern or its replacement cannot be compiled.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    #[error("the pattern is empty")]
    Empty,
    #[error("the pattern is not SQL: {message}")]
    NotSql { message: String },
    #[error("the replacement uses `${name}`, which the pattern does not bind")]
    UnboundVariable { name: String },
    #[error(
        "`$...{name}` stands for the rest of a list: it must be the last argument of a call, once"
    )]
    MisplacedVariadic { name: String },
    #[error("a guard names `${name}`, which the pattern does not bind")]
    GuardOnUnknownVariable { name: String },
    #[error("the replacement matches the pattern again: it would rewrite without end")]
    SelfMatching,
    #[error("the replacement is not SQL, and not a call of a macro: {message}")]
    BadReplacement { message: String },
    #[error("the replacement holds a Jinja block tag; only `{{{{ … }}}}` is allowed")]
    JinjaBlock,
    #[error("the pattern is only a variable: it would match everything")]
    OnlyVariables,
    #[error("`${name}` stands in a name, where only an expression may stand")]
    VariableNotAnExpression { name: String },
    #[error("`{name}` cannot be a function, a type or a rule name")]
    BadName { name: String },
    #[error(
        "`{name}` has more than {most} arguments: a rename of a function with so many is written as a rule of its own under `custom_rules`"
    )]
    TooManyArguments { name: String, most: usize },
    #[error(
        "the id `{id}` that the rename gets is longer than an id may be: use shorter names"
    )]
    IdTooLong { id: String },
    #[error(
        "`{name}` is read as syntax of its own, like `cast(x as t)` or `extract(part from x)`, not as a call: a rename cannot be proven for it; write a rule under `custom_rules` with the whole expression in `match`"
    )]
    SyntaxOfItsOwn { name: String },
    #[error(
        "the pattern or the replacement is too large or too deep: at most {limit} bytes and {depth} levels"
    )]
    TooLarge { limit: usize, depth: usize },
}

/// The key of a rule's entry that a `PatternError` is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternField {
    Match,
    Replace,
    Where,
}

impl PatternError {
    /// The key to show the error at; `None` when it can come from the pattern or the
    /// replacement, and the whole entry is the place.
    pub fn field(&self) -> Option<PatternField> {
        match self {
            PatternError::Empty
            | PatternError::NotSql { .. }
            | PatternError::OnlyVariables => Some(PatternField::Match),
            PatternError::UnboundVariable { .. }
            | PatternError::SelfMatching
            | PatternError::BadReplacement { .. }
            | PatternError::JinjaBlock => Some(PatternField::Replace),
            PatternError::GuardOnUnknownVariable { .. } => Some(PatternField::Where),
            PatternError::MisplacedVariadic { .. }
            | PatternError::VariableNotAnExpression { .. }
            | PatternError::BadName { .. }
            | PatternError::TooManyArguments { .. }
            | PatternError::IdTooLong { .. }
            | PatternError::SyntaxOfItsOwn { .. }
            | PatternError::TooLarge { .. } => None,
        }
    }
}

/// What a replacement writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplacementKind {
    /// SQL, proven on the tree.
    Sql,
    /// A Jinja call `{{ macro(…) }}`: proven by rendering the model again.
    JinjaMacro,
}

/// Where a pattern stands in a text, and what each variable captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternMatch {
    pub span: TextSpan,
    /// The variable's name (`x` for `$x`), and the text it stands for; for a variadic
    /// variable from its first to its last item, empty when it has none.
    pub captures: Vec<(String, TextSpan)>,
    /// An operator binds to the match: a replacement of more than one term is written
    /// in parentheses.
    pub is_operand: bool,
    /// The variables whose capture is more than one term.
    pub compound: Vec<String>,
    /// For each variadic variable, the span of each item it captured.
    pub items: Vec<(String, Vec<TextSpan>)>,
}

/// The start of every pattern: `PatternCompiler::match_sql("…")`.
pub struct PatternCompiler;

impl PatternCompiler {
    pub fn match_sql(source: &str) -> PatternBuilder {
        PatternBuilder {
            source: PatternSource::new(source),
            replacement: None,
            guards: Vec::new(),
        }
    }
}

/// A pattern as far as it is written down, before it is compiled.
#[derive(Debug, Clone)]
pub struct PatternBuilder {
    source: PatternSource,
    replacement: Option<ReplacementTemplate>,
    guards: Vec<(String, CaptureGuard)>,
}

impl PatternBuilder {
    pub fn replace_with(mut self, replacement: &str) -> PatternBuilder {
        self.replacement = Some(ReplacementTemplate::new(replacement));
        self
    }

    pub fn guard(mut self, variable: &str, guard: CaptureGuard) -> PatternBuilder {
        self.guards.push((variable.to_string(), guard));
        self
    }

    pub fn compile(self) -> Result<CompiledPattern, PatternError> {
        let program = build_program(&self)?;
        Ok(CompiledPattern {
            source: self.source,
            replacement: self.replacement,
            guards: self.guards,
            program,
        })
    }
}

/// What a compiled pattern matches with and writes with.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Program {
    scanned: Scanned,
    shape: Shape,
    kinds: Vec<(VariableKind, Option<CaptureGuard>)>,
    plan: Option<Plan>,
}

impl Program {
    fn matcher(&self) -> Matcher<'_> {
        Matcher {
            shape: &self.shape,
            variables: &self.kinds,
        }
    }
}

/// A pattern that parsed, whose variables are bound, and that does not match what it
/// writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledPattern {
    source: PatternSource,
    replacement: Option<ReplacementTemplate>,
    guards: Vec<(String, CaptureGuard)>,
    program: Program,
}

impl CompiledPattern {
    pub fn source(&self) -> &PatternSource {
        &self.source
    }

    pub fn replacement(&self) -> Option<&ReplacementTemplate> {
        self.replacement.as_ref()
    }

    pub fn guards(&self) -> &[(String, CaptureGuard)] {
        &self.guards
    }

    /// Whether the pattern is one call of a function by its name: not an operator, not
    /// syntax of its own.
    pub fn is_a_plain_call(&self) -> bool {
        matches!(
            &self.program.shape,
            Shape::Node(node) if node.is_a_plain_call()
        )
    }

    /// `None` for a pattern that only finds.
    pub fn replacement_kind(&self) -> Option<ReplacementKind> {
        self.program.plan.as_ref().map(|plan| plan.kind)
    }

    /// Every place of the parsed SQL that the pattern matches, outermost first. A
    /// place that is nested deeper than 100 expressions is not matched.
    pub fn find_matches(&self, parsed: &ParsedSql) -> Vec<PatternMatch> {
        match Sql::read(parsed.text.as_str()) {
            Some(sql) => self.find_matches_in(&sql, parsed),
            None => Vec::new(),
        }
    }

    /// The same, with the tokens of the SQL read already: they are read once for every
    /// rule of the project otherwise.
    pub(crate) fn find_matches_in(
        &self,
        sql: &Sql,
        parsed: &ParsedSql,
    ) -> Vec<PatternMatch> {
        // The proof writes a hole as a word of its own: SQL that holds the word is not
        // matched, as its tree would be read for holes it does not have.
        if parsed.text.as_str().contains(scan::ATOM_PREFIX) {
            return Vec::new();
        }
        let mut finder = Finder {
            pattern: self,
            sql,
            parsed,
            above: Vec::new(),
            found: Vec::new(),
        };
        for statement in &parsed.statements {
            if statement.statement.visit(&mut finder).is_break() {
                break;
            }
        }
        finder.found
    }

    /// The replacement with each variable written as the text it captured, or `None`
    /// when a capture cannot be read.
    pub fn render_replacement(
        &self,
        matched: &PatternMatch,
        resolve_capture: impl Fn(TextSpan) -> Option<String>,
        words: WordCase,
    ) -> Option<String> {
        let plan = self.program.plan.as_ref()?;
        write_replacement(plan, matched, resolve_capture, words)
    }

    /// Whether the SQL before and after is one tree once everything the pattern
    /// matches is written as its replacement on both sides. Only a replacement in SQL
    /// has such a form.
    pub fn compare_in_house_form(&self, before: &str, after: &str) -> Likeness {
        if self.replacement_kind() != Some(ReplacementKind::Sql) {
            return Likeness::Differs;
        }
        let (before, after) = match (
            read_in_tree_form(&self.program, before),
            read_in_tree_form(&self.program, after),
        ) {
            (Ok(before), Ok(after)) => (before, after),
            (Err(NoForm::TooLarge), _) | (_, Err(NoForm::TooLarge)) => {
                return Likeness::TooLarge;
            }
            _ => return Likeness::Unreadable,
        };
        match before == after {
            true => Likeness::Same,
            false => Likeness::Differs,
        }
    }
}

/// Walks a statement for the places of a pattern.
struct Finder<'a> {
    pattern: &'a CompiledPattern,
    sql: &'a Sql,
    parsed: &'a ParsedSql,
    /// For each expression above: whether its sub-expressions are operands.
    above: Vec<bool>,
    found: Vec<PatternMatch>,
}

impl Visitor for Finder<'_> {
    type Break = ();

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        // Deeper than a pattern is read, the walk goes on and matches nothing.
        let matcher = self.pattern.program.matcher();
        let bindings = match self.above.len() < MOST_TREE_DEPTH {
            true => matcher.match_at(expr),
            false => None,
        };
        if let Some(bindings) = bindings {
            let is_operand = self.above.last().copied().unwrap_or(false);
            if let Some(found) = self.read_match(expr, &bindings, is_operand) {
                self.found.push(found);
            }
        }
        self.above.push(has_operand_places(expr));
        ControlFlow::Continue(())
    }

    fn post_visit_expr(&mut self, _expr: &Expr) -> ControlFlow<()> {
        self.above.pop();
        ControlFlow::Continue(())
    }
}

impl Finder<'_> {
    /// The match with the exact span of the whole and of each capture; `None` when one
    /// of them cannot be placed in the text.
    fn read_match(
        &self,
        expr: &Expr,
        bindings: &shape::Bindings,
        is_operand: bool,
    ) -> Option<PatternMatch> {
        let text = &self.parsed.text;
        let span = locate_expression(self.sql, text, expr)?;
        let mut captures = Vec::new();
        let mut compound = Vec::new();
        let mut items = Vec::new();
        for (at, variable) in self.pattern.program.scanned.variables.iter().enumerate()
        {
            let Some(captured) = bindings.of(at) else {
                continue;
            };
            let mut spans = Vec::new();
            for item in captured {
                spans.push(locate_expression(self.sql, text, item)?);
            }
            let covered = match (spans.first(), spans.last()) {
                (Some(first), Some(last)) => TextSpan::new(first.start, last.end),
                _ => TextSpan::new(span.end, span.end),
            };
            if variable.kind == VariableKind::Named
                && captured.first().is_some_and(|item| !is_single_term(item))
            {
                compound.push(variable.name.clone());
            }
            if variable.kind == VariableKind::Variadic {
                items.push((variable.name.clone(), spans.clone()));
            }
            captures.push((variable.name.clone(), covered));
        }
        Some(PatternMatch {
            span,
            captures,
            is_operand,
            compound,
            items,
        })
    }
}

fn build_program(builder: &PatternBuilder) -> Result<Program, PatternError> {
    let source = builder.source.as_str();
    if source.len() > MOST_SOURCE_BYTES {
        return Err(too_large());
    }
    if source.trim().is_empty() {
        return Err(PatternError::Empty);
    }
    if source.contains("{{") || source.contains("{%") || source.contains("{#") {
        return Err(PatternError::NotSql {
            message: "Jinja belongs in the replacement; a pattern is SQL".to_string(),
        });
    }
    if source.contains(scan::ATOM_PREFIX) {
        return Err(PatternError::NotSql {
            message: format!("`{}` is reserved", scan::ATOM_PREFIX),
        });
    }
    let scanned = scan(source, Reading::Sql);
    if scanned.variables.len() > MOST_VARIABLES {
        return Err(too_large());
    }
    if let Some(name) = scanned.conflicts.first() {
        return Err(PatternError::MisplacedVariadic { name: name.clone() });
    }
    let mut tree = try_parse_expression(&scanned.skeleton()).map_err(|message| {
        PatternError::NotSql {
            message: describe_atoms(&message, &scanned),
        }
    })?;
    put_in_tree_form(&mut tree);
    check_variadics(&tree, &scanned)?;
    let shape = build_shape(&tree, &scanned, 0).map_err(|fault| match fault {
        ShapeFault::TooDeep => too_large(),
        ShapeFault::NotAnExpression(variable) => {
            PatternError::VariableNotAnExpression {
                name: scanned.variables[variable].name.clone(),
            }
        }
    })?;
    if matches!(shape, Shape::Variable(_)) {
        return Err(PatternError::OnlyVariables);
    }
    let mut kinds: Vec<(VariableKind, Option<CaptureGuard>)> = scanned
        .variables
        .iter()
        .map(|variable| (variable.kind, None))
        .collect();
    for (name, guard) in &builder.guards {
        let variable = scanned.find_variable(name).ok_or_else(|| {
            PatternError::GuardOnUnknownVariable { name: name.clone() }
        })?;
        kinds[variable].1 = Some(*guard);
    }
    let mut program = Program {
        scanned,
        shape,
        kinds,
        plan: None,
    };
    if let Some(replacement) = &builder.replacement {
        program.plan = Some(build_plan(replacement.as_str(), &program)?);
    }
    Ok(program)
}

fn too_large() -> PatternError {
    PatternError::TooLarge {
        limit: MOST_SOURCE_BYTES,
        depth: shape::MOST_DEPTH,
    }
}

/// A parser's message with each atom word written as the placeholder it stands for.
fn describe_atoms(message: &str, scanned: &Scanned) -> String {
    let mut described = message.to_string();
    for occurrence in (0..scanned.occurrences.len()).rev() {
        let Some(variable) = scanned.variable_of(occurrence) else {
            continue;
        };
        let written = match variable.kind {
            VariableKind::Named => format!("${}", variable.name),
            VariableKind::Variadic => format!("$...{}", variable.name),
            VariableKind::Anonymous => "$_".to_string(),
        };
        described =
            described.replace(&format!("{}{occurrence}", scan::ATOM_PREFIX), &written);
    }
    described
}

/// A variadic variable stands once, as the last argument of a call.
fn check_variadics(tree: &Expr, scanned: &Scanned) -> Result<(), PatternError> {
    struct Variadics<'s> {
        scanned: &'s Scanned,
        all: Vec<usize>,
        legal: Vec<usize>,
    }
    impl Variadics<'_> {
        fn variadic_atom(&self, expr: &Expr) -> Option<usize> {
            let occurrence = read_atom(expr, self.scanned)?;
            let variable = self.scanned.occurrences[occurrence];
            (self.scanned.variables[variable].kind == VariableKind::Variadic)
                .then_some(occurrence)
        }
    }
    impl Visitor for Variadics<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
            if let Some(occurrence) = self.variadic_atom(expr) {
                self.all.push(occurrence);
            }
            if let Expr::Function(function) = expr
                && let FunctionArguments::List(list) = &function.args
                && let Some(FunctionArg::Unnamed(FunctionArgExpr::Expr(last))) =
                    list.args.last()
                && let Some(occurrence) = self.variadic_atom(last)
            {
                self.legal.push(occurrence);
            }
            ControlFlow::Continue(())
        }
    }
    let mut variadics = Variadics {
        scanned,
        all: Vec::new(),
        legal: Vec::new(),
    };
    let _ = tree.visit(&mut variadics);
    let misplaced = variadics
        .all
        .iter()
        .find(|occurrence| !variadics.legal.contains(occurrence));
    let name_of = |occurrence: usize| {
        scanned
            .variable_of(occurrence)
            .map(|variable| variable.name.clone())
            .unwrap_or_default()
    };
    if let Some(occurrence) = misplaced {
        return Err(PatternError::MisplacedVariadic {
            name: name_of(*occurrence),
        });
    }
    // The same variable twice is two lists to compare: not supported.
    for (at, occurrence) in variadics.all.iter().enumerate() {
        let variable = scanned.occurrences[*occurrence];
        let again = variadics.all[at + 1..]
            .iter()
            .any(|other| scanned.occurrences[*other] == variable);
        if again {
            return Err(PatternError::MisplacedVariadic {
                name: name_of(*occurrence),
            });
        }
    }
    Ok(())
}

/// What the replacement is made of, checked against the pattern.
fn build_plan(template: &str, program: &Program) -> Result<Plan, PatternError> {
    if template.len() > MOST_SOURCE_BYTES {
        return Err(too_large());
    }
    if template.contains("{%") || template.contains("{#") {
        return Err(PatternError::JinjaBlock);
    }
    if template.contains(scan::ATOM_PREFIX) {
        return Err(PatternError::NotSql {
            message: format!("`{}` is reserved", scan::ATOM_PREFIX),
        });
    }
    let is_jinja = template.contains("{{") || template.contains("}}");
    if is_jinja {
        check_macro_call(template)?;
    }
    let scanned = scan(
        template,
        if is_jinja {
            Reading::Jinja
        } else {
            Reading::Sql
        },
    );
    let pattern_variable = bind_variables(&scanned, program)?;
    if is_jinja {
        let slots = vec![
            render::Slot {
                operand: false,
                at_root: false
            };
            scanned.occurrences.len()
        ];
        return Ok(Plan {
            kind: ReplacementKind::JinjaMacro,
            scanned,
            skeleton: String::new(),
            slots,
            tree: None,
            is_compound: false,
            pattern_variable,
        });
    }
    let skeleton = scanned.skeleton();
    let mut tree = try_parse_expression(&skeleton).map_err(|message| {
        PatternError::BadReplacement {
            message: describe_atoms(&message, &scanned),
        }
    })?;
    put_in_tree_form(&mut tree);
    check_variadics(&tree, &scanned)?;
    check_names_hold_no_variable(&tree, &scanned)?;
    let plan = Plan {
        kind: ReplacementKind::Sql,
        slots: find_slots(&tree, &scanned),
        is_compound: is_compound_tree(&tree),
        skeleton,
        scanned,
        tree: Some(tree),
        pattern_variable,
    };
    if writes_what_the_pattern_matches(program, &plan) {
        return Err(PatternError::SelfMatching);
    }
    Ok(plan)
}

/// The variable of the pattern for each variable of the replacement.
fn bind_variables(
    scanned: &Scanned,
    program: &Program,
) -> Result<Vec<usize>, PatternError> {
    if let Some(name) = scanned.conflicts.first() {
        return Err(PatternError::MisplacedVariadic { name: name.clone() });
    }
    let mut bound = Vec::new();
    for variable in &scanned.variables {
        let known = match variable.kind {
            VariableKind::Anonymous => None,
            _ => program.scanned.find_variable(&variable.name),
        };
        let Some(known) = known else {
            return Err(PatternError::UnboundVariable {
                name: variable.name.clone(),
            });
        };
        if program.scanned.variables[known].kind != variable.kind {
            return Err(PatternError::MisplacedVariadic {
                name: variable.name.clone(),
            });
        }
        bound.push(known);
    }
    Ok(bound)
}

fn check_names_hold_no_variable(
    tree: &Expr,
    scanned: &Scanned,
) -> Result<(), PatternError> {
    let mut fault = None;
    let _ = s2_sql::sqlparser::ast::visit_expressions(tree, |expr| {
        if read_atom(expr, scanned).is_some() {
            return ControlFlow::Continue(());
        }
        let mut shell = expr.clone();
        let _ = shape::take_children(&mut shell);
        match shape::find_atom_in_a_name(&shell, scanned) {
            Some(variable) => {
                fault = Some(scanned.variables[variable].name.clone());
                ControlFlow::Break(())
            }
            None => ControlFlow::Continue(()),
        }
    });
    match fault {
        Some(name) => Err(PatternError::VariableNotAnExpression { name }),
        None => Ok(()),
    }
}

/// A single call between the braces: `{{ name(…) }}`.
fn check_macro_call(template: &str) -> Result<(), PatternError> {
    let bad = |message: &str| PatternError::BadReplacement {
        message: message.to_string(),
    };
    let trimmed = template.trim();
    let Some(inner) = trimmed
        .strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
    else {
        return Err(bad("a macro call stands alone between `{{` and `}}`"));
    };
    if inner.contains("{{") || inner.contains("}}") {
        return Err(bad("only one `{{ … }}` call is allowed"));
    }
    let call = inner.trim();
    let name_length = call
        .find(|character: char| {
            !(character.is_alphanumeric() || character == '_' || character == '.')
        })
        .unwrap_or(call.len());
    let (name, arguments) = call.split_at(name_length);
    let starts_well = name
        .chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_');
    if !starts_well || !arguments.starts_with('(') || !arguments.ends_with(')') {
        return Err(bad("the braces hold a call: `{{ macro_name(…) }}`"));
    }
    if !closes_with_the_last_parenthesis(arguments) {
        return Err(bad("the call ends before its last parenthesis"));
    }
    Ok(())
}

/// The `(` at the start closes at the `)` at the end, strings left aside.
fn closes_with_the_last_parenthesis(text: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let last = text.len().saturating_sub(1);
    for (at, character) in text.char_indices() {
        if let Some(open) = quote {
            match (escaped, character) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, found) if found == open => quote = None,
                _ => {}
            }
            continue;
        }
        match character {
            '\'' | '"' => quote = Some(character),
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && at != last {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0 && quote.is_none()
}

/// Whether the replacement, with each variable standing for one expression, none or
/// two of them, holds a place the pattern matches.
fn writes_what_the_pattern_matches(program: &Program, plan: &Plan) -> bool {
    let Some(tree) = &plan.tree else {
        return false;
    };
    let matcher = program.matcher();
    [0usize, 1, 2].into_iter().any(|copies| {
        let written = instantiate_variadics(tree, &plan.scanned, copies);
        let mut again = false;
        let _ = s2_sql::sqlparser::ast::visit_expressions(&written, |expr| {
            let is_variable = read_atom(expr, &plan.scanned).is_some();
            again = !is_variable && matcher.match_at(expr).is_some();
            match again {
                true => ControlFlow::Break(()),
                false => ControlFlow::Continue(()),
            }
        });
        again
    })
}
