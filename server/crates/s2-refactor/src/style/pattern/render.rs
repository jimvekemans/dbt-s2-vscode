//! The replacement of a pattern: what it is made of, and how it is written for one
//! match. A capture is written as the text the caller has for it (the template's own
//! words, Jinja included), in parentheses where an operator could bind to it.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    Expr, FunctionArg, FunctionArgExpr, FunctionArguments, ObjectNamePart, Visit,
    VisitMut, Visitor, VisitorMut,
};
use s2_sql::sqlparser::tokenizer::{Token, Whitespace};
use s2_sql::{TextSpan, locate_tokens};

use super::scan::{Part, Scanned, VariableKind};
use super::shape::{Bindings, is_single_term, read_atom};
use super::{PatternMatch, ReplacementKind};
use crate::style::file_style::WordCase;

/// Where one placeholder of the replacement stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot {
    /// An operator of the replacement binds to it.
    pub operand: bool,
    /// It is the whole replacement.
    pub at_root: bool,
}

/// What a pattern writes in place of what it matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Plan {
    pub kind: ReplacementKind,
    pub scanned: Scanned,
    /// For SQL: the text with an atom word where each placeholder stands.
    pub skeleton: String,
    /// One for each placeholder.
    pub slots: Vec<Slot>,
    /// For SQL: its tree, with the atoms; parentheses taken away.
    pub tree: Option<Expr>,
    pub is_compound: bool,
    /// The variable of the pattern for each variable of the replacement.
    pub pattern_variable: Vec<usize>,
}

/// Which words a replacement writes in the file's case besides the names of calls.
const SYNTAX_WORDS: [&str; 32] = [
    "and",
    "any",
    "all",
    "as",
    "asc",
    "between",
    "by",
    "case",
    "cast",
    "desc",
    "distinct",
    "else",
    "end",
    "exists",
    "false",
    "filter",
    "group",
    "if",
    "in",
    "interval",
    "is",
    "like",
    "not",
    "null",
    "or",
    "order",
    "over",
    "partition",
    "some",
    "then",
    "true",
    "when",
];

pub(super) fn write_replacement(
    plan: &Plan,
    matched: &PatternMatch,
    resolve_capture: impl Fn(TextSpan) -> Option<String>,
    words: WordCase,
) -> Option<String> {
    let mut writer = Writer {
        plan,
        matched,
        resolve_capture,
        out: String::new(),
    };
    match plan.kind {
        ReplacementKind::JinjaMacro => writer.write_parts()?,
        ReplacementKind::Sql => writer.write_tokens(words)?,
    }
    let wrap =
        plan.kind == ReplacementKind::Sql && plan.is_compound && matched.is_operand;
    Some(match wrap {
        true => format!("({})", writer.out),
        false => writer.out,
    })
}

struct Writer<'a, F: Fn(TextSpan) -> Option<String>> {
    plan: &'a Plan,
    matched: &'a PatternMatch,
    resolve_capture: F,
    out: String,
}

impl<F: Fn(TextSpan) -> Option<String>> Writer<'_, F> {
    /// The text of what an occurrence captured; `None` when it cannot be read.
    /// `Some(None)` is a variadic variable that captured nothing.
    fn read_capture(&self, occurrence: usize) -> Option<Option<String>> {
        let variable =
            &self.plan.scanned.variables[self.plan.scanned.occurrences[occurrence]];
        let (_, span) = self
            .matched
            .captures
            .iter()
            .find(|(name, _)| *name == variable.name)?;
        if span.is_empty() && variable.kind == VariableKind::Variadic {
            return Some(None);
        }
        (self.resolve_capture)(*span).map(Some)
    }

    fn needs_parentheses(&self, occurrence: usize) -> bool {
        let slot = self.plan.slots[occurrence];
        let name = &self.plan.scanned.variables
            [self.plan.scanned.occurrences[occurrence]]
            .name;
        let compound = self.matched.compound.contains(name);
        compound && (slot.operand || slot.at_root && self.matched.is_operand)
    }

    /// A Jinja call: a variable outside a string is written as a string of its own, one
    /// for each item of a variadic variable; inside a string it is written escaped for
    /// that string's quote. What a capture holds can never end the string or the braces.
    fn write_parts(&mut self) -> Option<()> {
        let mut quote: Option<char> = None;
        let mut escaped = false;
        let mut drop_comma = false;
        for part in &self.plan.scanned.parts {
            match part {
                Part::Text(text) => {
                    let text = match drop_comma {
                        true => text
                            .trim_start()
                            .strip_prefix(',')
                            .map_or(text.as_str(), str::trim_start),
                        false => text.as_str(),
                    };
                    drop_comma = false;
                    self.out.push_str(text);
                    for character in text.chars() {
                        match (quote, escaped, character) {
                            (Some(_), true, _) => escaped = false,
                            (Some(_), false, '\\') => escaped = true,
                            (Some(open), false, found) if found == open => quote = None,
                            (None, _, '\'' | '"') => quote = Some(character),
                            _ => {}
                        }
                    }
                }
                Part::Occurrence(occurrence) => {
                    let written = match quote {
                        Some(open) => self
                            .read_capture(*occurrence)?
                            .map(|text| escape_for_jinja(&text, open))
                            .unwrap_or_default(),
                        None => self.write_jinja_strings(*occurrence)?,
                    };
                    if written.is_empty() && quote.is_none() {
                        // A list of nothing: the comma that set it apart goes too.
                        let kept = self.out.trim_end().len();
                        match self.out[..kept].ends_with(',') {
                            true => self.out.truncate(kept - 1),
                            false => drop_comma = true,
                        }
                    }
                    self.out.push_str(&written);
                }
            }
        }
        Some(())
    }

    /// A capture outside a Jinja string: a string literal, or a list of them.
    fn write_jinja_strings(&self, occurrence: usize) -> Option<String> {
        let variable =
            &self.plan.scanned.variables[self.plan.scanned.occurrences[occurrence]];
        let literal = |text: &str| format!("'{}'", escape_for_jinja(text, '\''));
        if variable.kind != VariableKind::Variadic {
            return Some(literal(&self.read_capture(occurrence)??));
        }
        let (_, items) = self
            .matched
            .items
            .iter()
            .find(|(name, _)| *name == variable.name)?;
        let mut literals = Vec::with_capacity(items.len());
        for span in items {
            literals.push(literal(&(self.resolve_capture)(*span)?));
        }
        Some(literals.join(", "))
    }

    fn write_tokens(&mut self, words: WordCase) -> Option<()> {
        let skeleton = self.plan.skeleton.as_str();
        let tokens = locate_tokens(skeleton)?;
        let mut skip_comma = false;
        let mut skip_white = false;
        for (at, located) in tokens.iter().enumerate() {
            let written = skeleton.get(located.span.start..located.span.end)?;
            let is_white = matches!(
                located.token,
                Token::Whitespace(
                    Whitespace::Space | Whitespace::Newline | Whitespace::Tab
                )
            );
            if (skip_comma || skip_white) && is_white {
                continue;
            }
            if skip_comma && located.token == Token::Comma {
                skip_comma = false;
                skip_white = true;
                continue;
            }
            skip_comma = false;
            skip_white = false;
            let Token::Word(word) = &located.token else {
                self.out.push_str(written);
                continue;
            };
            if word.quote_style.is_some() {
                self.out.push_str(written);
            } else if let Some(occurrence) = self.plan.scanned.read_atom(&word.value) {
                match self.read_capture(occurrence)? {
                    Some(text) => match self.needs_parentheses(occurrence) {
                        true => self.out.push_str(&format!("({text})")),
                        false => self.out.push_str(&text),
                    },
                    None => {
                        // Nothing was captured: the comma that set it apart goes too.
                        let kept = self.out.trim_end().len();
                        if self.out[..kept].ends_with(',') {
                            self.out.truncate(kept - 1);
                        } else {
                            skip_comma = true;
                        }
                    }
                }
            } else if is_call_name(&tokens, at) || is_syntax_word(&word.value) {
                self.out.push_str(&words.write(written));
            } else {
                self.out.push_str(written);
            }
        }
        Some(())
    }
}

fn is_syntax_word(word: &str) -> bool {
    SYNTAX_WORDS
        .iter()
        .any(|known| word.eq_ignore_ascii_case(known))
}

/// A word followed by a parenthesis.
fn is_call_name(tokens: &[s2_sql::LocatedToken], at: usize) -> bool {
    tokens[at + 1..]
        .iter()
        .find(|located| !matches!(located.token, Token::Whitespace(_)))
        .is_some_and(|located| located.token == Token::LParen)
}

/// Where each placeholder of a replacement tree stands.
pub(super) fn find_slots(tree: &Expr, scanned: &Scanned) -> Vec<Slot> {
    struct Slots<'s> {
        scanned: &'s Scanned,
        /// For each expression above: whether its sub-expressions are operands.
        above: Vec<bool>,
        slots: Vec<Slot>,
    }
    impl Visitor for Slots<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
            if let Some(occurrence) = read_atom(expr, self.scanned) {
                self.slots[occurrence] = Slot {
                    operand: self.above.last().copied().unwrap_or(false),
                    at_root: self.above.is_empty(),
                };
            }
            self.above.push(super::shape::has_operand_places(expr));
            ControlFlow::Continue(())
        }
        fn post_visit_expr(&mut self, _expr: &Expr) -> ControlFlow<()> {
            self.above.pop();
            ControlFlow::Continue(())
        }
    }
    let mut slots = Slots {
        scanned,
        above: Vec::new(),
        slots: vec![
            Slot {
                operand: false,
                at_root: false
            };
            scanned.occurrences.len()
        ],
    };
    let _ = Visit::visit(tree, &mut slots);
    slots.slots
}

/// Whether a replacement tree is no single term.
pub(super) fn is_compound_tree(tree: &Expr) -> bool {
    !is_single_term(tree)
}

/// The tree with each placeholder replaced by what the match captured for it.
pub(super) fn instantiate(
    tree: &Expr,
    plan: &Plan,
    bindings: &Bindings,
) -> Option<Expr> {
    struct Filler<'a> {
        plan: &'a Plan,
        bindings: &'a Bindings,
        failed: bool,
    }
    impl Filler<'_> {
        fn captured(&self, occurrence: usize) -> Option<&[Expr]> {
            let variable = self.plan.scanned.occurrences[occurrence];
            self.bindings.of(*self.plan.pattern_variable.get(variable)?)
        }
    }
    impl VisitorMut for Filler<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
            if let Some(occurrence) = read_atom(expr, &self.plan.scanned) {
                match self.captured(occurrence).and_then(<[Expr]>::first) {
                    Some(found) => *expr = found.clone(),
                    None => {
                        self.failed = true;
                        return ControlFlow::Break(());
                    }
                }
                return ControlFlow::Continue(());
            }
            let Expr::Function(function) = expr else {
                return ControlFlow::Continue(());
            };
            let FunctionArguments::List(list) = &mut function.args else {
                return ControlFlow::Continue(());
            };
            let mut args = Vec::with_capacity(list.args.len());
            for argument in std::mem::take(&mut list.args) {
                let occurrence = match &argument {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(inner)) => {
                        read_atom(inner, &self.plan.scanned)
                    }
                    _ => None,
                };
                let variadic = occurrence.filter(|occurrence| {
                    let variable = self.plan.scanned.occurrences[*occurrence];
                    self.plan.scanned.variables[variable].kind == VariableKind::Variadic
                });
                match variadic {
                    Some(occurrence) => {
                        let Some(found) = self.captured(occurrence) else {
                            self.failed = true;
                            return ControlFlow::Break(());
                        };
                        args.extend(found.iter().cloned().map(|inner| {
                            FunctionArg::Unnamed(FunctionArgExpr::Expr(inner))
                        }));
                    }
                    None => args.push(argument),
                }
            }
            list.args = args;
            ControlFlow::Continue(())
        }
    }
    let mut filled = tree.clone();
    let mut filler = Filler {
        plan,
        bindings,
        failed: false,
    };
    let _ = VisitMut::visit(&mut filled, &mut filler);
    (!filler.failed).then_some(filled)
}

/// The names of calls in lower case: `NVL` and `nvl` are one function.
pub(super) fn fold_call_names(expr: &mut Expr) {
    if let Expr::Function(function) = expr {
        for part in &mut function.name.0 {
            if let ObjectNamePart::Identifier(ident) = part
                && ident.quote_style.is_none()
            {
                ident.value = ident.value.to_lowercase();
            }
        }
    }
}

/// The tree with each variadic placeholder written `copies` times.
pub(super) fn instantiate_variadics(
    tree: &Expr,
    scanned: &Scanned,
    copies: usize,
) -> Expr {
    struct Copier<'s> {
        scanned: &'s Scanned,
        copies: usize,
    }
    impl VisitorMut for Copier<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
            let Expr::Function(function) = expr else {
                return ControlFlow::Continue(());
            };
            let FunctionArguments::List(list) = &mut function.args else {
                return ControlFlow::Continue(());
            };
            let mut args = Vec::with_capacity(list.args.len());
            for argument in std::mem::take(&mut list.args) {
                let is_variadic = match &argument {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(inner)) => {
                        read_atom(inner, self.scanned).is_some_and(|occurrence| {
                            let variable = self.scanned.occurrences[occurrence];
                            self.scanned.variables[variable].kind
                                == VariableKind::Variadic
                        })
                    }
                    _ => false,
                };
                match is_variadic {
                    true => args.extend(std::iter::repeat_n(argument, self.copies)),
                    false => args.push(argument),
                }
            }
            list.args = args;
            ControlFlow::Continue(())
        }
    }
    let mut written = tree.clone();
    let _ = VisitMut::visit(&mut written, &mut Copier { scanned, copies });
    written
}

/// The text as it stands inside a Jinja string quoted with `quote`: backslashes, that
/// quote, line breaks and braces written as escapes.
fn escape_for_jinja(text: &str, quote: char) -> String {
    let mut written = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => written.push_str("\\\\"),
            '\n' => written.push_str("\\n"),
            '\r' => written.push_str("\\r"),
            '{' => written.push_str("\\x7b"),
            '}' => written.push_str("\\x7d"),
            found if found == quote => {
                written.push('\\');
                written.push(found);
            }
            found => written.push(found),
        }
    }
    written
}
