//! Forms the parser reads and SingleStore refuses as a syntax error. Each was refused when
//! the dialect corpus was measured (`fixtures/dialect`); a form the corpus holds no
//! refusal for gets no check.

use std::ops::ControlFlow;

use s2_sql::sqlparser::ast::{
    BinaryOperator, Expr, GroupByExpr, GroupByWithModifier, Join, JoinConstraint,
    JoinOperator, Query, Select, Spanned, Statement, TableFactor, TableWithJoins, Top,
    TopQuantity, Visit, Visitor,
};
use s2_sql::sqlparser::tokenizer::{Span, Token};
use s2_sql::{LocatedToken, SqlText, TextSpan, locate_span, locate_tokens};

use crate::functions::problem;
use crate::{Problem, ProblemCode, World, messages};

/// The forms in text the person wrote.
pub(crate) fn check_forms(
    text: &SqlText,
    statement: &Statement,
    span: TextSpan,
    world: &World,
) -> Vec<Problem> {
    find_forms(text, statement, span, world)
        .into_iter()
        .filter_map(|(problem, produced)| (!produced).then_some(problem))
        .collect()
}

/// The forms in text that Jinja wrote: a macro's SQL, a tag's text.
pub(crate) fn check_forms_written_by_jinja(
    text: &SqlText,
    statement: &Statement,
    span: TextSpan,
    world: &World,
) -> Vec<Problem> {
    find_forms(text, statement, span, world)
        .into_iter()
        .filter_map(|(problem, produced)| produced.then_some(problem))
        .collect()
}

/// Each form with whether Jinja wrote it.
fn find_forms(
    text: &SqlText,
    statement: &Statement,
    span: TextSpan,
    world: &World,
) -> Vec<(Problem, bool)> {
    let mut forms = Forms {
        text,
        found: Vec::new(),
    };
    forms.check_creation(statement);
    let _ = statement.visit(&mut forms);
    if forms.found.is_empty() {
        return Vec::new();
    }
    let tokens = significant_tokens(text, span);
    forms
        .found
        .into_iter()
        .map(|finding| {
            let at = finding
                .search
                .and_then(|search| search.run(&tokens))
                .or(finding.known)
                .unwrap_or(span);
            let problem = problem(
                ProblemCode::UnsupportedSyntax,
                at,
                finding.form.message().to_string(),
            );
            (problem, world.is_produced(at))
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Form {
    WithRollup,
    ILike,
    Qualify,
    Arrow,
    LongArrow,
    CreateOrReplaceTable,
    CreateOrReplaceView,
    Top,
    Fetch,
    LeftJoinWithoutOn,
}

impl Form {
    fn message(self) -> &'static str {
        match self {
            Form::WithRollup => messages::WITH_ROLLUP,
            Form::ILike => messages::ILIKE,
            Form::Qualify => messages::QUALIFY,
            Form::Arrow => messages::ARROW,
            Form::LongArrow => messages::LONG_ARROW,
            Form::CreateOrReplaceTable => messages::CREATE_OR_REPLACE_TABLE,
            Form::CreateOrReplaceView => messages::CREATE_OR_REPLACE_VIEW,
            Form::Top => messages::TOP,
            Form::Fetch => messages::FETCH,
            Form::LeftJoinWithoutOn => messages::LEFT_JOIN_WITHOUT_ON,
        }
    }
}

enum Needle {
    Words(&'static [&'static str]),
    Operator(Token),
}

/// Where the form's own words stand: the tree gives a window, the tokens the place.
struct Search {
    needle: Needle,
    after: Option<usize>,
    before: Option<usize>,
}

impl Search {
    /// With a window that ends before the form, the last match; otherwise the first.
    fn run(&self, tokens: &[LocatedToken]) -> Option<TextSpan> {
        let length = match &self.needle {
            Needle::Words(words) => words.len(),
            Needle::Operator(_) => 1,
        };
        let after = self.after.unwrap_or(0);
        let before = self.before.unwrap_or(usize::MAX);
        let mut matches = tokens.windows(length).filter_map(|run| {
            let (first, last) = (run.first()?, run.last()?);
            let inside = first.span.start >= after && last.span.end <= before;
            (inside && self.matches(run))
                .then(|| TextSpan::new(first.span.start, last.span.end))
        });
        match self.before {
            Some(_) => matches.next_back(),
            None => matches.next(),
        }
    }

    fn matches(&self, run: &[LocatedToken]) -> bool {
        match &self.needle {
            Needle::Words(words) => run.iter().zip(words.iter()).all(|(located, word)| {
                matches!(&located.token, Token::Word(found)
                    if found.quote_style.is_none() && found.value.eq_ignore_ascii_case(word))
            }),
            Needle::Operator(operator) => run
                .first()
                .is_some_and(|located| located.token == *operator),
        }
    }
}

struct Finding {
    form: Form,
    search: Option<Search>,
    /// Where the tree says the form is, when the words are not found.
    known: Option<TextSpan>,
}

struct Forms<'a> {
    text: &'a SqlText,
    found: Vec<Finding>,
}

/// The tokens of the statement, without whitespace and comments, placed in the text.
fn significant_tokens(text: &SqlText, span: TextSpan) -> Vec<LocatedToken> {
    let Some(tokens) = locate_tokens(text.slice(span)) else {
        return Vec::new();
    };
    tokens
        .into_iter()
        .filter(|located| !matches!(located.token, Token::Whitespace(_)))
        .map(|located| LocatedToken {
            token: located.token,
            span: TextSpan::new(
                located.span.start + span.start,
                located.span.end + span.start,
            ),
        })
        .collect()
}

impl Forms<'_> {
    fn start_of(&self, span: Span) -> Option<usize> {
        locate_span(self.text, span).map(|at| at.start)
    }

    fn end_of(&self, span: Span) -> Option<usize> {
        locate_span(self.text, span).map(|at| at.end)
    }

    fn add(
        &mut self,
        form: Form,
        needle: Needle,
        after: Option<usize>,
        before: Option<usize>,
        known: Span,
    ) {
        self.found.push(Finding {
            form,
            search: Some(Search {
                needle,
                after,
                before,
            }),
            known: locate_span(self.text, known),
        });
    }

    fn check_creation(&mut self, statement: &Statement) {
        let form = match statement {
            Statement::CreateTable(create)
                if create.or_replace
                    && !create.temporary
                    && create.global.is_none()
                    && !create.external
                    && !create.reference =>
            {
                Form::CreateOrReplaceTable
            }
            Statement::CreateView(create)
                if create.or_replace && !create.materialized && !create.temporary =>
            {
                Form::CreateOrReplaceView
            }
            _ => return,
        };
        self.add(
            form,
            Needle::Words(&["OR", "REPLACE"]),
            None,
            None,
            Span::empty(),
        );
    }

    fn check_select(&mut self, select: &Select) {
        if let Some(Top {
            quantity: Some(TopQuantity::Constant(_)),
            ..
        }) = &select.top
        {
            let after = self.end_of(select.select_token.0.span);
            self.add(
                Form::Top,
                Needle::Words(&["TOP"]),
                after,
                None,
                Span::empty(),
            );
        }
        if let Some(condition) = &select.qualify {
            let before = self.start_of(condition.span());
            self.add(
                Form::Qualify,
                Needle::Words(&["QUALIFY"]),
                None,
                before,
                condition.span(),
            );
        }
        let (columns, modifiers) = match &select.group_by {
            GroupByExpr::Expressions(columns, modifiers) => {
                (columns.as_slice(), modifiers)
            }
            GroupByExpr::All(modifiers) => (&[][..], modifiers),
        };
        if modifiers.contains(&GroupByWithModifier::Rollup) {
            let after = columns.last().and_then(|last| self.end_of(last.span()));
            self.add(
                Form::WithRollup,
                Needle::Words(&["WITH", "ROLLUP"]),
                after,
                None,
                Span::empty(),
            );
        }
        for joined in &select.from {
            self.check_joins(joined);
        }
    }

    fn check_joins(&mut self, joined: &TableWithJoins) {
        for join in &joined.joins {
            if is_left_join_without_on(join) {
                let at = locate_span(self.text, join.relation.span());
                self.found.push(Finding {
                    form: Form::LeftJoinWithoutOn,
                    search: None,
                    known: at,
                });
            }
        }
    }

    fn check_query(&mut self, query: &Query) {
        if query.fetch.is_none() {
            return;
        }
        let after = [
            Some(query.body.span()),
            query.order_by.as_ref().map(|order_by| order_by.span()),
            query.limit_clause.as_ref().map(|limit| limit.span()),
        ]
        .into_iter()
        .flatten()
        .filter_map(|span| self.end_of(span))
        .max();
        self.add(
            Form::Fetch,
            Needle::Words(&["FETCH"]),
            after,
            None,
            Span::empty(),
        );
    }
}

fn is_left_join_without_on(join: &Join) -> bool {
    let measured_relation =
        matches!(&join.relation, TableFactor::Table { args: None, .. });
    let no_condition = matches!(
        &join.join_operator,
        JoinOperator::Left(JoinConstraint::None)
    );
    measured_relation && no_condition
}

impl Visitor for Forms<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        self.check_query(query);
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        self.check_select(select);
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        if let TableFactor::NestedJoin {
            table_with_joins, ..
        } = factor
        {
            self.check_joins(table_with_joins);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        match expr {
            Expr::ILike {
                expr: left,
                pattern,
                ..
            } => {
                let after = self.end_of(left.span());
                let before = self.start_of(pattern.span());
                self.add(
                    Form::ILike,
                    Needle::Words(&["ILIKE"]),
                    after,
                    before,
                    expr.span(),
                );
            }
            Expr::BinaryOp { left, op, right } => {
                let (form, operator) = match op {
                    BinaryOperator::Arrow => (Form::Arrow, Token::Arrow),
                    BinaryOperator::LongArrow => (Form::LongArrow, Token::LongArrow),
                    _ => return ControlFlow::Continue(()),
                };
                let after = self.end_of(left.span());
                let before = self.start_of(right.span());
                self.add(form, Needle::Operator(operator), after, before, expr.span());
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}
