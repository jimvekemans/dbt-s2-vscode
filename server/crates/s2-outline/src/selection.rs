//! Expand Selection: the spans around an offset, innermost first, each larger than the
//! one before.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    CastKind, Expr, Query, Select, Spanned, TableFactor, Visit, Visitor,
};
use s2_sql::sqlparser::tokenizer::Span;
use s2_sql::{SqlText, TextSpan, locate_span, parse_statements};

use crate::lexer::{Lexeme, LexemeKind, lex_sql, lex_template, pair_brackets};

const JOIN_WORDS: &[&str] = &[
    "join",
    "inner",
    "left",
    "right",
    "full",
    "outer",
    "cross",
    "natural",
    "straight_join",
    "semi",
    "anti",
];

const CAST_WORDS: &[&str] = &["cast", "try_cast", "safe_cast", "convert"];

/// Words that may follow the first word of a type after `:>`.
const TYPE_CONTINUATIONS: &[&str] = &[
    "unsigned",
    "signed",
    "precision",
    "varying",
    "zerofill",
    "int",
    "integer",
];

/// By meaning, from the parse of the statement around the offset: name, qualified
/// name, expression and the larger ones around it, select item or join, clause, query,
/// CTE, statement. A statement that does not parse grows by brackets instead.
pub fn gather_enclosing_spans(sql: &str, offset: usize) -> Vec<TextSpan> {
    let parsed = parse_statements(sql);
    let Some(statement) = parsed.statements.iter().find(|statement| {
        statement.span.start <= offset && offset <= statement.span.end
    }) else {
        return gather_enclosing_spans_by_brackets(sql, offset);
    };
    let lexemes = gather_significant(lex_sql(sql));
    let partners = pair_brackets(&lexemes);
    let mut collector = SpanCollector {
        sql,
        text: &parsed.text,
        lexemes: &lexemes,
        partners: &partners,
        found: find_word_steps(&lexemes, offset),
    };
    let _ = statement.statement.visit(&mut collector);
    collector.found.push(statement.span);
    chain_steps(collector.found, offset)
}

/// The word, each pair of brackets around it, the statement. Works on a template:
/// inside a Jinja tag, the tag's own brackets and then the tag come first.
pub fn gather_enclosing_spans_by_brackets(text: &str, offset: usize) -> Vec<TextSpan> {
    let (lexemes, tags) = lex_template(text);
    let lexemes = gather_significant(lexemes);
    let around_tag = tags.iter().find(|tag| {
        tag.span.start < offset && offset < tag.span.end && tag.inner.start <= offset
    });
    let mut found = match around_tag {
        Some(tag) => {
            let inner = &text[tag.inner.start..tag.inner.end];
            let shifted: Vec<Lexeme> = gather_significant(lex_sql(inner))
                .into_iter()
                .map(|lexeme| Lexeme {
                    kind: lexeme.kind,
                    at: TextSpan::new(
                        lexeme.at.start + tag.inner.start,
                        lexeme.at.end + tag.inner.start,
                    ),
                })
                .collect();
            let mut found = find_word_steps(&shifted, offset);
            found.extend(find_bracket_steps(&shifted, offset));
            found.push(tag.span);
            found
        }
        None => find_word_steps(&lexemes, offset),
    };
    found.extend(find_bracket_steps(&lexemes, offset));
    found.extend(find_statement(&lexemes, offset));
    chain_steps(found, offset)
}

fn gather_significant(lexemes: Vec<Lexeme>) -> Vec<Lexeme> {
    lexemes
        .into_iter()
        .filter(|lexeme| !lexeme.is_comment())
        .collect()
}

/// Of the spans around the offset, from small to large, each one that holds the one
/// before and is larger.
fn chain_steps(mut found: Vec<TextSpan>, offset: usize) -> Vec<TextSpan> {
    found.retain(|span| !span.is_empty() && span.start <= offset && offset <= span.end);
    found.sort_by_key(|span| (span.len(), span.start));
    let mut steps: Vec<TextSpan> = Vec::new();
    for span in found {
        let grows = steps
            .last()
            .is_none_or(|last| span.contains(*last) && span != *last);
        if grows {
            steps.push(span);
        }
    }
    steps
}

/// The word, number, string or quoted name at the offset (or just before it); inside
/// quotes, the text inside them first.
fn find_word_steps(lexemes: &[Lexeme], offset: usize) -> Vec<TextSpan> {
    let is_wordlike = |lexeme: &&Lexeme| {
        matches!(
            lexeme.kind,
            LexemeKind::Word
                | LexemeKind::Number
                | LexemeKind::Text
                | LexemeKind::QuotedName
        )
    };
    let word = lexemes
        .iter()
        .filter(is_wordlike)
        .find(|lexeme| lexeme.at.start <= offset && offset < lexeme.at.end)
        .or_else(|| {
            lexemes
                .iter()
                .filter(is_wordlike)
                .find(|lexeme| lexeme.at.end == offset)
        });
    let Some(word) = word else {
        return Vec::new();
    };
    let quoted = matches!(word.kind, LexemeKind::Text | LexemeKind::QuotedName);
    let inside = TextSpan::new(word.at.start + 1, word.at.end.saturating_sub(1));
    match quoted && word.at.len() > 2 && inside.start <= offset && offset <= inside.end
    {
        true => vec![inside, word.at],
        false => vec![word.at],
    }
}

fn find_bracket_steps(lexemes: &[Lexeme], offset: usize) -> Vec<TextSpan> {
    let partners = pair_brackets(lexemes);
    lexemes
        .iter()
        .zip(&partners)
        .filter(|(lexeme, _)| matches!(lexeme.kind, LexemeKind::Open(_)))
        .filter_map(|(open, partner)| {
            let close = lexemes[(*partner)?].at.end;
            (open.at.start <= offset && offset <= close)
                .then(|| TextSpan::new(open.at.start, close))
        })
        .collect()
}

/// From the first to the last lexeme of the statement around the offset, without `;`.
fn find_statement(lexemes: &[Lexeme], offset: usize) -> Option<TextSpan> {
    lexemes
        .split(|lexeme| lexeme.kind == LexemeKind::Semicolon)
        .filter_map(|statement| {
            Some(TextSpan::new(
                statement.first()?.at.start,
                statement.last()?.at.end,
            ))
        })
        .find(|span| span.start <= offset && offset <= span.end)
}

/// The spans of the tree's nodes, mended where the parser leaves a part out: the
/// parentheses and `OVER` of a call, the parentheses of a subquery, the type of a cast,
/// the keywords of a clause and a join.
struct SpanCollector<'c> {
    sql: &'c str,
    text: &'c SqlText,
    lexemes: &'c [Lexeme],
    partners: &'c [Option<usize>],
    found: Vec<TextSpan>,
}

impl Visitor for SpanCollector<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        self.push(query.span());
        if let Some(with) = &query.with {
            for cte in &with.cte_tables {
                self.push(cte.span());
            }
        }
        if let Some(order_by) = &query.order_by {
            let span = self.locate(order_by.span());
            self.push_located(
                span.map(|span| self.extend_back(span, &["order", "by"])),
            );
        }
        if let Some(limit) = &query.limit_clause {
            let span = self.locate(limit.span());
            self.push_located(span.map(|span| self.extend_back(span, &["limit"])));
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        self.push(select.span());
        if let Some(last) = select.projection.last() {
            self.push(select.select_token.0.span.union(&last.span()));
        }
        for item in &select.projection {
            self.push(item.span());
        }
        if let (Some(first), Some(last)) = (select.from.first(), select.from.last()) {
            let span = self.locate(first.span().union(&last.span()));
            self.push_located(span.map(|span| self.extend_back(span, &["from"])));
        }
        for table in &select.from {
            for join in &table.joins {
                let span = self.locate(join.span());
                self.push_located(span.map(|span| self.extend_back(span, JOIN_WORDS)));
            }
        }
        let clauses = [
            (select.selection.as_ref().map(Spanned::span), &["where"][..]),
            (Some(select.group_by.span()), &["group", "by"][..]),
            (select.having.as_ref().map(Spanned::span), &["having"][..]),
            (select.qualify.as_ref().map(Spanned::span), &["qualify"][..]),
        ];
        for (span, words) in clauses {
            let span = span.and_then(|span| self.locate(span));
            self.push_located(span.map(|span| self.extend_back(span, words)));
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(
        &mut self,
        table_factor: &TableFactor,
    ) -> ControlFlow<()> {
        self.push(table_factor.span());
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        let Some(span) = self.locate(expr.span()) else {
            return ControlFlow::Continue(());
        };
        let mended = match expr {
            Expr::Function(_) => self.extend_over_window(self.extend_call(span)),
            Expr::Nested(_) | Expr::Subquery(_) => self.wrap_in_parentheses(span),
            Expr::Exists { .. } => {
                self.extend_back(self.wrap_in_parentheses(span), &["exists", "not"])
            }
            Expr::Cast {
                kind: CastKind::ColonGt | CastKind::BangColonGt,
                ..
            } => self.extend_over_type(span),
            Expr::Cast { .. } => self.extend_to_cast_call(span),
            _ => span,
        };
        self.push_located(Some(mended));
        ControlFlow::Continue(())
    }
}

impl SpanCollector<'_> {
    /// `None` for the parser's empty span.
    fn locate(&self, span: Span) -> Option<TextSpan> {
        locate_span(self.text, span).filter(|span| !span.is_empty())
    }

    fn push(&mut self, span: Span) {
        let located = self.locate(span);
        self.push_located(located);
    }

    fn push_located(&mut self, span: Option<TextSpan>) {
        if let Some(span) = span {
            let balanced = self.balance(span);
            self.found.push(balanced);
        }
    }

    fn word(&self, index: usize) -> &str {
        let at = self.lexemes[index].at;
        &self.sql[at.start..at.end]
    }

    fn is_word_in(&self, index: usize, words: &[&str]) -> bool {
        self.lexemes[index].kind == LexemeKind::Word
            && words
                .iter()
                .any(|word| word.eq_ignore_ascii_case(self.word(index)))
    }

    /// The first lexeme that starts at or after `offset`.
    fn index_from(&self, offset: usize) -> usize {
        self.lexemes
            .partition_point(|lexeme| lexeme.at.start < offset)
    }

    /// The last lexeme that ends at or before `offset`.
    fn index_before(&self, offset: usize) -> Option<usize> {
        self.lexemes
            .partition_point(|lexeme| lexeme.at.end <= offset)
            .checked_sub(1)
    }

    /// Grown to hold both brackets of every bracket it holds one of.
    fn balance(&self, span: TextSpan) -> TextSpan {
        let mut balanced = span;
        loop {
            let first = self.index_from(balanced.start);
            let inside = self.lexemes[first..]
                .iter()
                .take_while(|lexeme| lexeme.at.end <= balanced.end)
                .count();
            let mut grown = balanced;
            for index in first..first + inside {
                if let Some(partner) = self.partners[index] {
                    grown.start = grown.start.min(self.lexemes[partner].at.start);
                    grown.end = grown.end.max(self.lexemes[partner].at.end);
                }
            }
            if grown == balanced {
                return balanced;
            }
            balanced = grown;
        }
    }

    fn extend_back(&self, span: TextSpan, words: &[&str]) -> TextSpan {
        let mut extended = span;
        while let Some(before) = self.index_before(extended.start)
            && self.is_word_in(before, words)
        {
            extended.start = self.lexemes[before].at.start;
        }
        extended
    }

    /// Up to the `)` of the call's arguments: the parser's span ends at the last one.
    fn extend_call(&self, span: TextSpan) -> TextSpan {
        let mut index = self.index_from(span.start);
        while self.lexemes.get(index).is_some_and(|lexeme| {
            matches!(
                lexeme.kind,
                LexemeKind::Word | LexemeKind::QuotedName | LexemeKind::Dot
            )
        }) {
            index += 1;
        }
        let close = self
            .lexemes
            .get(index)
            .and_then(|lexeme| match lexeme.kind {
                LexemeKind::Open(_) => self.partners[index],
                _ => None,
            });
        match close {
            Some(close) => {
                TextSpan::new(span.start, span.end.max(self.lexemes[close].at.end))
            }
            None => span,
        }
    }

    /// With `over (…)` or `over name`, which the parser's span leaves out.
    fn extend_over_window(&self, span: TextSpan) -> TextSpan {
        let over = self.index_from(span.end);
        if !self
            .lexemes
            .get(over)
            .is_some_and(|_| self.is_word_in(over, &["over"]))
        {
            return span;
        }
        let end = match self.lexemes.get(over + 1).map(|lexeme| lexeme.kind) {
            Some(LexemeKind::Open(_)) => {
                self.partners[over + 1].map(|close| self.lexemes[close].at.end)
            }
            Some(LexemeKind::Word) => Some(self.lexemes[over + 1].at.end),
            _ => None,
        };
        TextSpan::new(span.start, end.unwrap_or(span.end))
    }

    fn wrap_in_parentheses(&self, span: TextSpan) -> TextSpan {
        let Some(before) = self.index_before(span.start) else {
            return span;
        };
        let after = self.index_from(span.end);
        match self.partners[before] == Some(after) && after > before {
            true => {
                TextSpan::new(self.lexemes[before].at.start, self.lexemes[after].at.end)
            }
            false => span,
        }
    }

    /// `x :> t`: the parser's span is `x` alone.
    fn extend_over_type(&self, span: TextSpan) -> TextSpan {
        let operator = self.index_from(span.end);
        let mut index = operator + 1;
        let is_cast = self
            .lexemes
            .get(operator)
            .is_some_and(|lexeme| lexeme.kind == LexemeKind::CastOperator);
        if !is_cast
            || self
                .lexemes
                .get(index)
                .is_none_or(|lexeme| lexeme.kind != LexemeKind::Word)
        {
            return span;
        }
        let mut end = self.lexemes[index].at.end;
        index += 1;
        if let Some(close) = self
            .lexemes
            .get(index)
            .filter(|lexeme| matches!(lexeme.kind, LexemeKind::Open(_)))
            .and_then(|_| self.partners[index])
        {
            end = self.lexemes[close].at.end;
            index = close + 1;
        }
        while self.lexemes.get(index).is_some()
            && self.is_word_in(index, TYPE_CONTINUATIONS)
        {
            end = self.lexemes[index].at.end;
            index += 1;
        }
        TextSpan::new(span.start, end)
    }

    /// `cast(x as t)`: the parser's span is `x` alone.
    fn extend_to_cast_call(&self, span: TextSpan) -> TextSpan {
        let Some(open) = self.index_before(span.start) else {
            return span;
        };
        let call = open
            .checked_sub(1)
            .filter(|&call| self.is_word_in(call, CAST_WORDS));
        match (call, self.partners[open]) {
            (Some(call), Some(close)) => {
                TextSpan::new(self.lexemes[call].at.start, self.lexemes[close].at.end)
            }
            _ => span,
        }
    }
}
