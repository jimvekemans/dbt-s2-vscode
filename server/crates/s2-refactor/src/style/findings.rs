//! What the editor shows for a model that is open: a hint where a wording or a
//! structure rule would change something, information where the author decides.
//! Found from the renders the analysis made, without rendering again and without proof;
//! each fix is proven when it is asked for.

use s2_catalog::SchemaLookup;
use s2_graph::{NodeLineage, ProjectLineage};
use s2_project::ProjectNode;
use s2_sql::TextSpan;

use super::file_style::FileStyle;
use super::finder::{Reading, Text, find_custom_places, find_places_of};
use super::pipeline::StyleOptions;
use super::pipeline::separate_places;
use super::place::{Finding, Place};
use super::{RuleKind, StyleRule, StyleRuleRef};
use crate::view::ModelView;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleFinding {
    pub rule: StyleRuleRef,
    /// 1-based, in the file as it is on screen.
    pub line: u64,
    pub span: TextSpan,
    pub message: String,
    /// The titles of the fixes the light bulb offers, in the order of the fix index.
    pub fixes: Vec<String>,
    /// Why no fix can be made in this file, when none can.
    pub fix_unavailable: Option<String>,
    pub shown_as: ShownAs,
}

/// How the editor shows a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownAs {
    /// Something *Refactor File* changes.
    Hint,
    /// Something the author decides: listed in Problems.
    Information,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleFindings {
    pub findings: Vec<StyleFinding>,
    /// How many places *Refactor File* would change, if every step is proven: what
    /// the lens counts.
    pub changes: usize,
}

/// What the findings of a model are made from.
#[derive(Clone, Copy)]
pub struct StyleFindingsRequest<'a> {
    pub node: &'a ProjectNode,
    pub lineage: &'a NodeLineage,
    pub catalog: &'a dyn SchemaLookup,
    /// Gives the offline types of the columns the model reads.
    pub project: &'a ProjectLineage,
    /// The model's text as it is on screen.
    pub template: &'a str,
    pub options: StyleOptions<'a>,
}

/// The findings of every rule for the model, in the order of the file.
pub fn find_style_findings(request: &StyleFindingsRequest) -> StyleFindings {
    let StyleFindingsRequest {
        node,
        lineage,
        catalog,
        project,
        template,
        options,
    } = *request;
    let view = ModelView::from_parts(node, lineage, template);
    let view = view.as_ref();
    let text = Text {
        template,
        renders: &node.renders,
        view,
        rename: None,
        catalog: Some(catalog),
        project: Some(project),
    };
    let reading = Reading {
        settings: options.settings(),
        words: FileStyle::resolve(template, options.settings()).words,
        conversion_level: options.conversion_level,
    };
    let allowed = &node.config.allowed_rules;
    let mut found = StyleFindings::default();
    let wanted: Vec<StyleRule> = StyleRule::ALL
        .into_iter()
        .filter(|rule| options.is_wanted(*rule, allowed))
        .collect();
    let found_places = find_places_of(&wanted, &text, &reading);
    // The alias of a subquery that becomes a CTE is gone: it needs no `as`.
    let consumed: Vec<TextSpan> = found_places
        .iter()
        .filter(|(rule, _)| *rule == StyleRule::SubqueryToCte)
        .flat_map(|(_, places)| places.iter())
        .filter(|place| place.is_rewritten())
        .filter_map(|place| place.shown_at)
        .collect();
    for (rule, places) in found_places {
        let made = rule.kind() != RuleKind::Decide || options.is_decided(rule);
        for place in places {
            let alias_that_goes = rule == StyleRule::AliasAs
                && place.shown_at.is_some_and(|at| consumed.contains(&at));
            if alias_that_goes {
                continue;
            }
            if made && place.is_rewritten() && place.needs_engine.is_none() {
                found.changes += 1;
            }
            let shown_as = match made && !place.fixes.is_empty() {
                true => ShownAs::Hint,
                false => ShownAs::Information,
            };
            found.findings.extend(describe_finding(place, shown_as));
        }
    }
    for rule in options.rules.custom_rules() {
        if !options.is_custom_wanted(rule, allowed) {
            continue;
        }
        let made = options.makes_custom(rule);
        let places = find_custom_places(rule, &text, &reading);
        if made {
            let rewritten = places
                .iter()
                .filter(|place| place.is_rewritten() && place.needs_engine.is_none())
                .cloned()
                .collect();
            found.changes += separate_places(rewritten).len();
        }
        for place in places {
            let shown_as = match made && !place.fixes.is_empty() {
                true => ShownAs::Hint,
                false => ShownAs::Information,
            };
            found.findings.extend(describe_finding(place, shown_as));
        }
    }
    found
        .findings
        .sort_by_key(|finding| (finding.span.start, finding.rule.clone()));
    found
}

fn describe_finding(place: Place, shown_as: ShownAs) -> Option<StyleFinding> {
    let span = place.shown_at.filter(|_| place.finding == Finding::Hint)?;
    let has_fixes = !place.fixes.is_empty();
    Some(StyleFinding {
        rule: place.rule,
        line: place.line,
        span,
        message: place.what,
        fixes: place.fixes.into_iter().map(|fix| fix.title).collect(),
        fix_unavailable: place.blocked.or(place.needs_engine).filter(|_| has_fixes),
        shown_as,
    })
}
