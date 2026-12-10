//! What a rule finds in the compiled SQL of a render, as edits of that SQL. A place is
//! a candidate until it is placed in the template and proven.

use s2_sql::TextSpan;

use super::StyleRule;
use super::file_style::WordCase;
use super::project_file::StyleSettings;
use super::sql::Compiled;

/// The text in `span` of the compiled SQL replaced by `text`; an empty span is an
/// insertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rewrite {
    pub span: TextSpan,
    pub text: String,
}

impl Rewrite {
    pub fn replace(span: TextSpan, text: impl Into<String>) -> Rewrite {
        Rewrite {
            span,
            text: text.into(),
        }
    }

    pub fn insert(offset: usize, text: impl Into<String>) -> Rewrite {
        Rewrite::replace(TextSpan::new(offset, offset), text)
    }

    pub fn delete(span: TextSpan) -> Rewrite {
        Rewrite::replace(span, "")
    }
}

/// One way to change a place, as the light bulb titles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FixOffer {
    pub title: String,
    pub edits: Vec<Rewrite>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub rule: StyleRule,
    /// What the finding sits on.
    pub shown_at: TextSpan,
    pub what: String,
    /// A wording or structure rule has one; a rule to decide has none, one or two.
    pub fixes: Vec<FixOffer>,
    /// What changes, old to new, as the report words it.
    pub change: Option<(String, String)>,
    /// Why the rule does not rewrite this place, when it is not the spelling of
    /// another thing here. Such a place is named in the report and gets no finding.
    pub refused: Option<String>,
}

/// What a finder reads.
pub(crate) struct Find<'a> {
    pub compiled: &'a Compiled,
    pub words: WordCase,
    pub settings: &'a StyleSettings,
}

/// Every place of the rule in the compiled SQL.
pub(crate) fn find_candidates(rule: StyleRule, find: &Find) -> Vec<Candidate> {
    use super::{decide, structure, wording};
    match rule {
        StyleRule::NotEqual => wording::find_not_equal(find),
        StyleRule::AliasAs => wording::find_alias_as(find),
        StyleRule::JoinType => wording::find_join_type(find),
        StyleRule::CastOperator => wording::find_cast_operator(find),
        StyleRule::Coalesce => wording::find_coalesce(find),
        StyleRule::FunctionNames => wording::find_function_names(find),
        StyleRule::TypeNames => wording::find_type_names(find),
        StyleRule::CaseOverIf => structure::find_case_over_if(find),
        StyleRule::LengthBytes => decide::find_length_bytes(find),
        StyleRule::PipesConcat => decide::find_pipes_concat(find),
        StyleRule::JoinUsing => decide::find_join_using(find),
        StyleRule::CommaJoin => decide::find_comma_join(find),
        StyleRule::UnionDistinct => decide::find_union_distinct(find),
        StyleRule::AvoidFunction => decide::find_avoid_function(find),
        StyleRule::CommentRemove
        | StyleRule::ImportsFirst
        | StyleRule::SubqueryToCte
        | StyleRule::FinalCte
        | StyleRule::QualifyColumns
        | StyleRule::RelationToRef
        | StyleRule::CaseOverDecode => Vec::new(),
    }
}

/// `text` with the rewrites made; a rewrite that starts inside the one before it is
/// not made.
pub(crate) fn apply_rewrites(text: &str, rewrites: &[Rewrite]) -> String {
    let mut ordered: Vec<&Rewrite> = rewrites.iter().collect();
    ordered.sort_by_key(|rewrite| (rewrite.span.start, rewrite.span.end));
    let mut written = String::with_capacity(text.len());
    let mut copied = 0;
    for rewrite in ordered {
        let (Some(kept), Some(_)) = (
            text.get(copied..rewrite.span.start),
            text.get(rewrite.span.start..rewrite.span.end),
        ) else {
            continue;
        };
        written.push_str(kept);
        written.push_str(&rewrite.text);
        copied = rewrite.span.end;
    }
    written.push_str(text.get(copied..).unwrap_or_default());
    written
}
