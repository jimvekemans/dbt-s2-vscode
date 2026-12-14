//! Cyclomatic complexity, nesting depth and `.unwrap()` calls of one function body.

use syn::visit::{self, Visit};
use syn::{
    BinOp, Block, Expr, ExprBinary, ExprClosure, ExprForLoop, ExprIf, ExprLoop,
    ExprMatch, ExprMethodCall, ExprTry, ExprWhile, Item, LocalInit, Pat,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyMetrics {
    pub complexity: u32,
    pub nesting: u32,
    pub unwraps: u32,
}

pub fn measure_body(block: &Block) -> BodyMetrics {
    let mut meter = BodyMeter {
        complexity: 1,
        depth: 0,
        deepest: 0,
        unwraps: 0,
    };
    meter.visit_block(block);
    BodyMetrics {
        complexity: meter.complexity,
        nesting: meter.deepest,
        unwraps: meter.unwraps,
    }
}

struct BodyMeter {
    complexity: u32,
    depth: u32,
    deepest: u32,
    unwraps: u32,
}

impl BodyMeter {
    /// Walks what lies one level inside the construct being visited.
    fn inside(&mut self, walk: impl FnOnce(&mut Self)) {
        self.depth += 1;
        self.deepest = self.deepest.max(self.depth);
        walk(self);
        self.depth -= 1;
    }
}

impl<'ast> Visit<'ast> for BodyMeter {
    // A nested item is a function of its own, measured on its own.
    fn visit_item(&mut self, _item: &'ast Item) {}

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        self.complexity += 1;
        self.visit_expr(&node.cond);
        self.inside(|me| me.visit_block(&node.then_branch));
        match node.else_branch.as_ref().map(|(_, branch)| &**branch) {
            // An `else if` goes on at the level of the `if` it follows.
            Some(Expr::If(chain)) => self.visit_expr_if(chain),
            Some(other) => self.inside(|me| me.visit_expr(other)),
            None => {}
        }
    }

    fn visit_expr_match(&mut self, node: &'ast ExprMatch) {
        let guards = node
            .arms
            .iter()
            .filter(|arm| matches!(arm.pat, Pat::Guard(_)))
            .count();
        self.complexity += node.arms.len().saturating_sub(1) as u32 + guards as u32;
        self.visit_expr(&node.expr);
        self.inside(|me| node.arms.iter().for_each(|arm| me.visit_arm(arm)));
    }

    fn visit_expr_while(&mut self, node: &'ast ExprWhile) {
        self.complexity += 1;
        self.visit_expr(&node.cond);
        self.inside(|me| me.visit_block(&node.body));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast ExprForLoop) {
        self.complexity += 1;
        self.visit_expr(&node.expr);
        self.inside(|me| me.visit_block(&node.body));
    }

    fn visit_expr_loop(&mut self, node: &'ast ExprLoop) {
        self.complexity += 1;
        self.inside(|me| me.visit_block(&node.body));
    }

    fn visit_expr_closure(&mut self, node: &'ast ExprClosure) {
        self.inside(|me| me.visit_expr(&node.body));
    }

    fn visit_local_init(&mut self, node: &'ast LocalInit) {
        self.visit_expr(&node.expr);
        if let Some((_, diverge)) = &node.diverge {
            self.complexity += 1;
            self.inside(|me| me.visit_expr(diverge));
        }
    }

    fn visit_expr_binary(&mut self, node: &'ast ExprBinary) {
        if matches!(node.op, BinOp::And(_) | BinOp::Or(_)) {
            self.complexity += 1;
        }
        visit::visit_expr_binary(self, node);
    }

    fn visit_expr_try(&mut self, node: &'ast ExprTry) {
        self.complexity += 1;
        visit::visit_expr_try(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        if node.method == "unwrap" && node.args.is_empty() {
            self.unwraps += 1;
        }
        visit::visit_expr_method_call(self, node);
    }
}
