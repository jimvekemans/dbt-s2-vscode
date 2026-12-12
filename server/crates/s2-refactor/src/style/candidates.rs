//! What a rule finds in the compiled SQL of a render, as edits of that SQL. A place is
//! a candidate until it is placed in the template and proven.

use s2_catalog::ConversionLevel;
use s2_sourcemap::{SourceMap, TemplateLocation};
use s2_sql::TextSpan;

use super::file_style::WordCase;
use super::project_file::StyleSettings;
use super::sql::Compiled;
use super::types::RenderTypes;
use super::{StyleRule, StyleRuleRef};

/// The text in `span` of the compiled SQL replaced by `text`; an empty span is an
/// insertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rewrite {
    pub span: TextSpan,
    pub text: String,
    /// Several places write into one span (the imports at the top): see [`Chain`].
    pub chain: Option<Chain>,
}

/// How the texts of the rewrites of one span are written together, so that a place that
/// is made alone reads as well as all of them made together: each text once, in the
/// order of `order`, with `between` between them, after `head` and before `tail`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chain {
    pub order: usize,
    pub head: String,
    pub between: String,
    pub tail: String,
}

impl Rewrite {
    pub fn replace(span: TextSpan, text: impl Into<String>) -> Rewrite {
        Rewrite {
            span,
            text: text.into(),
            chain: None,
        }
    }

    pub fn chained(span: TextSpan, text: impl Into<String>, chain: Chain) -> Rewrite {
        Rewrite {
            chain: Some(chain),
            ..Rewrite::replace(span, text)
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
    pub rule: StyleRuleRef,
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
    /// Why the type of the result is not proven the same offline: only SingleStore's
    /// check can prove it, so the place is changed only when dbt S2 is live.
    pub needs_engine: Option<String>,
}

/// What a finder reads.
pub(crate) struct Find<'a> {
    pub compiled: &'a Compiled,
    pub words: WordCase,
    pub settings: &'a StyleSettings,
    /// How the warehouse converts values; `None` when that is not known.
    pub conversion_level: Option<ConversionLevel>,
    /// The offline types of the render's expressions, when it was traced.
    pub types: Option<RenderTypes<'a>>,
    /// Where the render's text comes from; `None` reads every text as the file's own.
    pub source_map: Option<&'a SourceMap>,
}

impl Find<'_> {
    /// The case that function names are written in: the project's, else the file's.
    pub fn function_words(&self) -> WordCase {
        self.settings.sql_case.functions.apply_to(self.words)
    }

    /// The case that type names are written in: the project's, else the file's.
    pub fn type_words(&self) -> WordCase {
        self.settings.sql_case.types.apply_to(self.words)
    }

    /// Whether the file writes the compiled text at `span` as it stands, not Jinja: what
    /// Jinja writes can come from the environment, and a finding never quotes it.
    pub fn is_written_in_the_file(&self, span: TextSpan) -> bool {
        self.source_map.is_none_or(|map| {
            matches!(map.locate_in_template(span), TemplateLocation::Exact(_))
        })
    }
}

/// Every place of the rule in the compiled SQL.
pub(crate) fn find_candidates(rule: StyleRule, find: &Find) -> Vec<Candidate> {
    use super::{casts, decide, spellings, structure, wording};
    match rule {
        StyleRule::NotEqual => wording::find_not_equal(find),
        StyleRule::AliasAs => wording::find_alias_as(find),
        StyleRule::JoinType => wording::find_join_type(find),
        StyleRule::CastOperator => casts::find_cast_operator(find),
        StyleRule::Coalesce => wording::find_coalesce(find),
        StyleRule::FunctionNames => wording::find_function_names(find),
        StyleRule::TypeNames => wording::find_type_names(find),
        StyleRule::CaseOverIf => structure::find_case_over_if(find),
        StyleRule::CaseOverDecode => structure::find_case_over_decode(find),
        StyleRule::LengthBytes => decide::find_length_bytes(find),
        StyleRule::PipesConcat => decide::find_pipes_concat(find),
        StyleRule::JoinUsing => decide::find_join_using(find),
        StyleRule::CommaJoin => decide::find_comma_join(find),
        StyleRule::UnionDistinct => decide::find_union_distinct(find),
        StyleRule::AvoidFunction => decide::find_avoid_function(find),
        StyleRule::CastFunction => casts::find_cast_function(find),
        StyleRule::CommentRemove
        | StyleRule::ImportsFirst
        | StyleRule::SubqueryToCte
        | StyleRule::FinalCte
        | StyleRule::QualifyColumns => Vec::new(),
        StyleRule::OuterJoin => spellings::find_outer_join(find),
        StyleRule::RedundantElseNull => spellings::find_redundant_else_null(find),
        StyleRule::OrderDirection => spellings::find_order_direction(find),
        StyleRule::CountStar => spellings::find_count_star(find),
        StyleRule::KeywordCase => spellings::find_keyword_case(find),
        StyleRule::IsNullOperator => spellings::find_is_null_operator(find),
    }
}

/// `text` with the rewrites made; a rewrite that starts inside the one before it is
/// not made.
pub(crate) fn apply_rewrites(text: &str, rewrites: &[Rewrite]) -> String {
    apply_rewrites_noting(text, rewrites).0
}

/// `text` with the rewrites made, and the rewrites that were not: each starts inside the
/// one before it.
pub(crate) fn apply_rewrites_noting(
    text: &str,
    rewrites: &[Rewrite],
) -> (String, Vec<Rewrite>) {
    let rewrites = join_chains(rewrites);
    let mut ordered: Vec<&Rewrite> = rewrites.iter().collect();
    ordered.sort_by_key(|rewrite| (rewrite.span.start, rewrite.span.end));
    let mut written = String::with_capacity(text.len());
    let mut copied = 0;
    let mut left = Vec::new();
    for rewrite in ordered {
        let (Some(kept), Some(_)) = (
            text.get(copied..rewrite.span.start),
            text.get(rewrite.span.start..rewrite.span.end),
        ) else {
            left.push(rewrite.clone());
            continue;
        };
        written.push_str(kept);
        written.push_str(&rewrite.text);
        copied = rewrite.span.end;
    }
    written.push_str(text.get(copied..).unwrap_or_default());
    (written, left)
}

/// The rewrites with the chained ones of one span written as one.
fn join_chains(rewrites: &[Rewrite]) -> Vec<Rewrite> {
    let mut joined: Vec<Rewrite> = Vec::new();
    let mut chains: Vec<(TextSpan, Vec<&Rewrite>)> = Vec::new();
    for rewrite in rewrites {
        if rewrite.chain.is_none() {
            if !joined.contains(rewrite) {
                joined.push(rewrite.clone());
            }
            continue;
        }
        match chains.iter_mut().find(|(span, _)| *span == rewrite.span) {
            Some((_, group)) => group.push(rewrite),
            None => chains.push((rewrite.span, vec![rewrite])),
        }
    }
    for (span, mut group) in chains {
        group.sort_by_key(|rewrite| rewrite.chain.as_ref().map(|chain| chain.order));
        group.dedup_by(|a, b| a.text == b.text && a.chain == b.chain);
        let Some(first) = group.first().and_then(|rewrite| rewrite.chain.as_ref())
        else {
            continue;
        };
        let texts: Vec<&str> =
            group.iter().map(|rewrite| rewrite.text.as_str()).collect();
        let text =
            format!("{}{}{}", first.head, texts.join(&first.between), first.tail);
        joined.push(Rewrite::replace(span, text));
    }
    joined
}
