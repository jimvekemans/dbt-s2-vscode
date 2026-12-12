//! The synthesized house form of a rule the project defines: a tree normal form in which
//! everything the pattern matches is written as its replacement. The SQL before and
//! after a rewrite is one tree in that form exactly when the edit is the rule's rewrite
//! and nothing else: a replacement with another capture, a changed operator or a
//! stray edit elsewhere is another tree.
//!
//! Parentheses only group, so the form takes them away: the tree keeps what binds to
//! what. The names of calls are in lower case.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{Expr, Statement, Visit, VisitMut, Visitor, VisitorMut};
use s2_sql::{ParsedSql, parse_statements};

use super::render::{fold_call_names, instantiate};
use super::scan::ATOM_PREFIX;
use super::shape::read_as_call;
use super::{MOST_TREE_DEPTH, Program};

/// The tree of an expression without its parentheses and with calls in lower case.
pub(super) fn put_in_tree_form(expr: &mut Expr) {
    struct Plain;
    impl VisitorMut for Plain {
        type Break = ();
        fn post_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
            strip_parentheses(expr);
            put_in_call_form(expr);
            fold_call_names(expr);
            ControlFlow::Continue(())
        }
    }
    let _ = expr.visit(&mut Plain);
}

/// A call that has a node of its own in the parser is the plain call: `substr(a, 1)`
/// is one tree whichever way it is read.
fn put_in_call_form(expr: &mut Expr) {
    if let Some(call) = read_as_call(expr) {
        *expr = call;
    }
}

fn strip_parentheses(expr: &mut Expr) {
    while let Expr::Nested(inner) = expr {
        let hole = Expr::Identifier(s2_sql::sqlparser::ast::Ident::new("__s2ph_hole"));
        let inner = std::mem::replace(inner.as_mut(), hole);
        *expr = inner;
    }
}

/// The expression nodes the form may write, counted before they are made, besides a
/// share of the nodes the SQL has: a replacement that writes its capture many times,
/// applied to a call in a call, writes a tree whose size is the power of that count.
const NODES_WRITTEN_BESIDES: usize = 50_000;
const NODES_WRITTEN_PER_NODE: usize = 20;

/// Why a text has no tree in the form of the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoForm {
    /// The SQL does not parse.
    Unreadable,
    /// The form would be larger than it may.
    TooLarge,
}

/// The expressions in a tree.
fn count_nodes(tree: &impl Visit) -> usize {
    struct Count(usize);
    impl Visitor for Count {
        type Break = ();
        fn pre_visit_expr(&mut self, _expr: &Expr) -> ControlFlow<()> {
            self.0 += 1;
            ControlFlow::Continue(())
        }
    }
    let mut count = Count(0);
    let _ = tree.visit(&mut count);
    count.0
}

/// The statements of the SQL in the form of the rule.
pub(super) fn read_in_tree_form(
    program: &Program,
    sql: &str,
) -> Result<Vec<Statement>, NoForm> {
    // A hole of the form is a word of its own: SQL that holds it has no tree of the form.
    if sql.contains(ATOM_PREFIX) {
        return Err(NoForm::Unreadable);
    }
    let ParsedSql {
        statements,
        problems,
        ..
    } = parse_statements(sql);
    if !problems.is_empty() {
        return Err(NoForm::Unreadable);
    }
    let mut trees: Vec<Statement> = statements
        .into_iter()
        .map(|parsed| parsed.statement)
        .collect();
    let own: usize = trees.iter().map(count_nodes).sum();
    let mut form = Form {
        program,
        depth: 0,
        written: 0,
        most_written: own
            .saturating_mul(NODES_WRITTEN_PER_NODE)
            .saturating_add(NODES_WRITTEN_BESIDES),
        too_large: false,
    };
    for tree in &mut trees {
        let _ = tree.visit(&mut form);
    }
    match form.too_large {
        true => Err(NoForm::TooLarge),
        false => Ok(trees),
    }
}

struct Form<'p> {
    program: &'p Program,
    depth: usize,
    /// The nodes the replacements would have written so far, by their upper bound.
    written: usize,
    most_written: usize,
    too_large: bool,
}

impl VisitorMut for Form<'_> {
    type Break = ();

    fn pre_visit_expr(&mut self, _expr: &mut Expr) -> ControlFlow<()> {
        self.depth += 1;
        ControlFlow::Continue(())
    }

    /// Bottom up: what is inside is in the form when its parent is read.
    fn post_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
        self.depth -= 1;
        strip_parentheses(expr);
        put_in_call_form(expr);
        fold_call_names(expr);
        // As where the places are found: deeper than a pattern is matched, nothing is.
        if self.depth >= MOST_TREE_DEPTH {
            return ControlFlow::Continue(());
        }
        let Some(plan) = &self.program.plan else {
            return ControlFlow::Continue(());
        };
        let Some(tree) = &plan.tree else {
            return ControlFlow::Continue(());
        };
        if let Some(bindings) = self.program.matcher().match_at(expr) {
            // The captures are parts of what matched: no tree is larger than the
            // replacement's own nodes and the match, once for each place that names one.
            let bound = count_nodes(tree).saturating_add(
                count_nodes(expr).saturating_mul(plan.scanned.occurrences.len()),
            );
            self.written = self.written.saturating_add(bound);
            if self.written > self.most_written {
                self.too_large = true;
                return ControlFlow::Break(());
            }
            if let Some(written) = instantiate(tree, plan, &bindings) {
                *expr = written;
            }
        }
        ControlFlow::Continue(())
    }
}
