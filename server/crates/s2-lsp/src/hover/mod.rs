//! The card under the mouse: what is pointed at, what the server knows about it, and
//! `s2_cards::render_card` for the words. No sentence of a card is composed here.

mod column;
mod find;
mod link;
mod routine;
mod steps;
mod table;
mod typing;
mod words;
mod written;
mod yaml;

use std::collections::BTreeSet;
use std::path::Path;

use lsp_types::{Diagnostic, NumberOrString, Position};
use s2_cards::{Card, Rendered, UnknownNameFacts};
use s2_sourcemap::{TemplateLocation, TextSpan};

use crate::analysis::{Analysis, RenderIndex};
use crate::reading::{ModelView, OnScreen};
use crate::routines::RoutineIndex;
use find::{SqlSubject, TextSubject, find_sql_subject, find_text_subject};
use steps::{describe_alias, describe_star};
use typing::ItemTypes;
use words::{describe_env_var, describe_sign, describe_written_type};

/// What other features build cards from: the cards of a hover are built by these.
pub(crate) use column::{
    ItemView, describe_column, describe_item, describe_star_column,
};
pub(crate) use routine::describe_declared_name;
pub(crate) use steps::describe_cte;
pub(crate) use table::describe_table;
pub(crate) use words::{
    ProjectVars, describe_function, describe_macro, describe_setting,
    describe_variable, gather_project_variables, read_macro,
};
use yaml::find_yaml_card;

/// What a hover needs besides the text.
pub struct HoverInput<'a> {
    pub on_screen: &'a OnScreen<'a>,
    pub position: Position,
    /// The file, as a path.
    pub file: &'a Path,
    /// The project folder.
    pub root: &'a Path,
    /// `--vars`, as the client gave it.
    pub vars: Option<&'a str>,
    /// Environment variables the server made up so that models could render.
    pub placeholders: &'a BTreeSet<String>,
    /// The problems of the text on screen, and those of them the editor shows.
    pub problems: Problems<'a>,
    /// The procedures and functions that the files of the workspace create.
    pub routines: &'a RoutineIndex,
}

#[derive(Clone, Copy)]
pub struct Problems<'a> {
    pub found: &'a [Diagnostic],
    pub shown: &'a [Diagnostic],
}

pub struct HoverCard {
    pub card: Card,
    /// The card says what the analysis of the file said: it can be from before the
    /// last change.
    pub from_analysis: bool,
}

/// The card under the position, or none.
pub fn find_card(input: &HoverInput) -> Option<HoverCard> {
    if crate::scratch::is_yaml_file(input.file) {
        return find_yaml_card(input, input.on_screen.project?);
    }
    let on_screen = input.on_screen;
    let offset = on_screen.offset_of(input.position)?;
    if let Some(card) = routine::find_routine_card(input, offset) {
        return Some(HoverCard {
            card,
            from_analysis: false,
        });
    }
    let model = on_screen.model.as_ref();
    let subject =
        find_text_subject(on_screen.text, offset, on_screen.project, model.is_none());
    if let Some(subject) = subject
        && let Some(found) = describe_text_subject(input, offset, subject)
    {
        return Some(found);
    }
    let analysed = model.and_then(|view| {
        let subject = find_sql_subject(view, offset)?;
        describe_sql_subject(view, subject)
    });
    match analysed {
        Some(card) => Some(HoverCard {
            card,
            from_analysis: true,
        }),
        None => find_unknown_name(input),
    }
}

fn describe_text_subject(
    input: &HoverInput,
    offset: usize,
    subject: TextSubject,
) -> Option<HoverCard> {
    let on_screen = input.on_screen;
    let project = on_screen.project;
    let model = on_screen.model.as_ref();
    let fresh = |card: Card| HoverCard {
        card,
        from_analysis: false,
    };
    match subject {
        TextSubject::Function { name, at } => {
            let here = model.and_then(|view| find_type_of_call(view, at));
            describe_function(&name, here).map(|facts| fresh(Card::Function(facts)))
        }
        TextSubject::Type { written } => {
            describe_written_type(&written).map(|facts| fresh(Card::Type(facts)))
        }
        TextSubject::Sign { written } => {
            describe_sign(&written).map(|facts| fresh(Card::Word(facts)))
        }
        TextSubject::Macro { name, .. } => {
            let rendered = model.and_then(|view| find_rendered_text(view, offset));
            let from_analysis = rendered.is_some();
            let facts = describe_macro(project, &name, rendered)?;
            Some(HoverCard {
                card: Card::Macro(facts),
                from_analysis,
            })
        }
        TextSubject::Variable { name, default } => {
            let vars = ProjectVars {
                root: input.root,
                given: input.vars,
                project_name: project.map_or("", |project| {
                    project.project.snapshot.project_name.as_str()
                }),
            };
            Some(fresh(Card::Variable(describe_variable(
                &vars, &name, default,
            ))))
        }
        TextSubject::EnvVar { name, default } => Some(fresh(Card::EnvVar(
            describe_env_var(input.placeholders, &name, default),
        ))),
        TextSubject::Setting { key } => {
            let node = model.map(|view| &view.file.node);
            let facts = describe_setting(project, &key, node)?;
            Some(fresh(Card::Setting(facts)))
        }
        TextSubject::Table(node) => {
            let facts = describe_table(project?, &node)?;
            Some(fresh(Card::Table(Box::new(facts))))
        }
    }
}

/// The type SingleStore gives the call whose name is at `at`, when the analysis reads
/// the text on screen.
fn find_type_of_call(view: &ModelView, at: TextSpan) -> Option<s2_types::SqlType> {
    if !view.change.is_none() {
        return None;
    }
    let render = view.render()?;
    let start = view.compiled_offset(render, at.start)?;
    let call = find_call_around(render.compiled.as_str(), start)?;
    ItemTypes::new(view.analysis, render, &view.file.node).find_expression_type(call)
}

/// `name(…)`, with the `over (…)` after it when there is one.
fn find_call_around(compiled: &str, name_start: usize) -> Option<TextSpan> {
    let open = name_start + compiled[name_start..].find('(')?;
    let close = find_closing(compiled, open)?;
    let mut end = close + 1;
    let rest = compiled[end..].trim_start();
    let is_over = rest
        .get(..4)
        .is_some_and(|word| word.eq_ignore_ascii_case("over"))
        && !rest[4..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
    if is_over {
        let after = &rest[4..];
        let window = after.trim_start();
        let window_start = compiled.len() - window.len();
        end = match window.starts_with('(') {
            true => find_closing(compiled, window_start)? + 1,
            false => {
                window_start
                    + window
                        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .unwrap_or(window.len())
            }
        };
    }
    Some(TextSpan::new(name_start, end))
}

fn find_closing(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    for (index, character) in text[open..].char_indices() {
        match (quote, character) {
            (Some(opened), c) if c == opened => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(character),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + index);
                }
            }
            _ => {}
        }
    }
    None
}

/// What the macro call under `offset` rendered to, in the analysed text.
fn find_rendered_text(view: &ModelView, offset: usize) -> Option<Rendered> {
    let render = view.render()?;
    let analysed = view.change.back(offset)?;
    render
        .compiled_hits(analysed)
        .into_iter()
        .find_map(|hit| match hit {
            crate::analysis::CompiledHit::MacroOutput(output) => {
                let written = render.compiled.slice(output);
                (!written.trim().is_empty())
                    .then(|| describe_rendered(view, render, output))
            }
            crate::analysis::CompiledHit::Exact(_) => None,
        })
}

fn describe_rendered(
    view: &ModelView,
    render: &RenderIndex,
    output: TextSpan,
) -> Rendered {
    if !render.is_read_before(output) {
        let text = render.show_compiled(&view.file.template, output);
        return Rendered::Text(text.trim().to_string());
    }
    let call = match render.template_location(output) {
        TemplateLocation::InsideMacroCall { call } => view.file.template.slice(call),
        _ => "",
    };
    let variable = render
        .find_environment_variable()
        .filter(|name| name.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .filter(|name| {
            [format!("'{name}'"), format!("\"{name}\"")]
                .iter()
                .any(|literal| call.contains(literal.as_str()))
        });
    Rendered::NotShown {
        variable: variable.map(str::to_string),
    }
}

fn describe_sql_subject(view: &ModelView, subject: SqlSubject) -> Option<Card> {
    let render = view.render()?;
    let analysis: &Analysis = view.analysis;
    let items = ItemView::new(analysis, view.file, render);
    match subject {
        SqlSubject::Star(star) => describe_star(&items, star).map(Card::Star),
        SqlSubject::Item { item, read } => {
            Some(Card::Column(describe_item(&items, item, read.as_ref())))
        }
        SqlSubject::StarColumn(symbol) => {
            Some(Card::Column(describe_star_column(&items, &symbol)))
        }
        SqlSubject::ModelColumn { column, read } => Some(Card::Column(
            column::describe_column_read(analysis, &column, &read),
        )),
        SqlSubject::Cte(definition) => describe_cte(&items, definition).map(Card::Cte),
        SqlSubject::Alias { at, written } => {
            describe_alias(&items, at, &written).map(Card::Alias)
        }
        SqlSubject::Table(node) => {
            describe_table(analysis, &node).map(|facts| Card::Table(Box::new(facts)))
        }
    }
}

const UNKNOWN_NAME_CODES: [&str; 2] = ["unknown-column", "unknown-table"];

/// A name no input has: the problem's own sentence, unless the editor shows it.
fn find_unknown_name(input: &HoverInput) -> Option<HoverCard> {
    let at = input.position;
    let problem = input
        .problems
        .found
        .iter()
        .find(|problem| is_unknown_name(problem) && touches(problem.range, at))?;
    let shown = input.problems.shown.iter().any(|known| {
        known.code == problem.code
            && known.message == problem.message
            && known.range == problem.range
    });
    (!shown).then(|| HoverCard {
        card: Card::UnknownName(UnknownNameFacts {
            sentence: problem.message.clone(),
        }),
        from_analysis: true,
    })
}

fn is_unknown_name(problem: &Diagnostic) -> bool {
    matches!(&problem.code, Some(NumberOrString::String(code))
        if UNKNOWN_NAME_CODES.contains(&code.as_str()))
}

fn touches(range: lsp_types::Range, at: Position) -> bool {
    (range.start.line, range.start.character) <= (at.line, at.character)
        && (at.line, at.character) <= (range.end.line, range.end.character)
}

/// The card of a function of SingleStore as the hover shows it, as Markdown.
pub fn describe_function_card(name: &str) -> Option<String> {
    let facts = describe_function(name, None)?;
    Some(s2_cards::render_card(&Card::Function(facts)))
}
