//! The structure rules this stage builds: the shape of the expression changes, and the
//! model is rendered and traced again to prove that what it returns does not.

use s2_sql::TextSpan;

use super::StyleRule;
use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::sql::{Call, Sql};

/// Whether a comment stands in the text between two tokens of a call, where the
/// rewrite would take it away.
fn is_comment_in_gap(sql: &Sql, from: usize, to: usize) -> bool {
    sql.has_comment_between(from, to)
}

pub(crate) fn find_case_over_if(find: &Find) -> Vec<Candidate> {
    let sql = &find.compiled.sql;
    let mut found = Vec::new();
    for at in 0..sql.len() {
        if !sql.is_word(at, "if") {
            continue;
        }
        let Some(call) = sql.call_at(at) else {
            continue;
        };
        let [test, then, otherwise] = call.arguments.as_slice() else {
            continue;
        };
        let gaps = [
            (call.name, test.first),
            (test.last, then.first),
            (then.last, otherwise.first),
            (otherwise.last, call.close),
        ];
        if gaps
            .iter()
            .any(|(from, to)| is_comment_in_gap(sql, *from, *to))
        {
            continue;
        }
        found.push(case_candidate(sql, &call, [*test, *then, *otherwise], find));
    }
    found
}

fn case_candidate(
    sql: &Sql,
    call: &Call,
    [test, then, otherwise]: [super::sql::Argument; 3],
    find: &Find,
) -> Candidate {
    let word = |words: &str| find.words.write(words);
    let gap = |from_end: usize, to_start: usize| TextSpan::new(from_end, to_start);
    let edits = vec![
        Rewrite::replace(
            gap(sql.span(call.name).start, sql.span(test.first).start),
            format!("{} ", word("case when")),
        ),
        Rewrite::replace(
            gap(sql.span(test.last).end, sql.span(then.first).start),
            format!(" {} ", word("then")),
        ),
        Rewrite::replace(
            gap(sql.span(then.last).end, sql.span(otherwise.first).start),
            format!(" {} ", word("else")),
        ),
        Rewrite::replace(
            gap(sql.span(otherwise.last).end, sql.span(call.close).end),
            format!(" {}", word("end")),
        ),
    ];
    Candidate {
        rule: StyleRule::CaseOverIf,
        shown_at: sql.span(call.name),
        what: "`if()` is written `case`".to_string(),
        fixes: vec![FixOffer {
            title: format!("write `{}`", word("case")),
            edits,
        }],
        change: None,
        refused: None,
    }
}
