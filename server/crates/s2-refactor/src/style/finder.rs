//! Every place of a rule in a model: found in the compiled SQL of each of its renders,
//! and placed in the template.

use s2_catalog::{ConversionLevel, SchemaLookup};
use s2_graph::ProjectLineage;
use s2_project::CompiledRender;

use super::StyleRule;
use super::candidates::{Find, find_candidates};
use super::comments::find_comment_places;
use super::custom::CompiledCustomRule;
use super::file_style::WordCase;
use super::final_cte::{RenameCte, find_final_cte};
use super::imports::find_imports_first;
use super::model_text::Model;
use super::place::{Mapped, Place, Placement, find_jinja_blocks};
use super::project_file::StyleSettings;
use super::qualify_rule::find_qualify_columns;
use super::sql::Compiled;
use super::subquery::find_subquery_to_cte;
use super::types::RenderTypes;
use crate::view::ModelView;

/// A model as a rule reads it: the template, and what it renders to.
pub(crate) struct Text<'a> {
    pub template: &'a str,
    pub renders: &'a [CompiledRender],
    /// The model traced as the text has it: the rules that read columns need it.
    pub view: Option<&'a ModelView<'a>>,
    /// Renames a CTE in every place that reads it.
    pub rename: Option<RenameCte<'a>>,
    /// The columns of the relations the model reads, for the rules that read columns.
    pub catalog: Option<&'a dyn SchemaLookup>,
    /// The columns of the other models and the sources, with their offline types.
    pub project: Option<&'a ProjectLineage>,
}

impl Text<'_> {
    /// The offline types of a render's expressions, when the text was traced.
    fn find_render_types(&self, render: &CompiledRender) -> Option<RenderTypes<'_>> {
        let traced = self.view?.renders.iter().find(|traced| {
            traced.variant == render.variant && traced.render.sql == render.sql
        })?;
        Some(RenderTypes {
            render: traced,
            project: self.project?,
        })
    }
}

pub(crate) struct Reading<'a> {
    pub settings: &'a StyleSettings,
    pub words: WordCase,
    pub conversion_level: Option<ConversionLevel>,
}

/// The places of the rule, in the order of the file, each once however many renders
/// show it. A render whose SQL does not parse shows nothing.
pub(crate) fn find_places(
    rule: StyleRule,
    text: &Text,
    reading: &Reading,
) -> Vec<Place> {
    let mut found = find_places_of(&[rule], text, reading);
    found.pop().map(|(_, places)| places).unwrap_or_default()
}

/// The places of each of the rules, reading the SQL of each render once.
pub(crate) fn find_places_of(
    rules: &[StyleRule],
    text: &Text,
    reading: &Reading,
) -> Vec<(StyleRule, Vec<Place>)> {
    let blocks = find_jinja_blocks(text.template);
    let mut found: Vec<(StyleRule, Vec<Place>)> =
        rules.iter().map(|rule| (*rule, Vec::new())).collect();
    for render in text.renders {
        let Some(compiled) = Compiled::read(&render.sql) else {
            continue;
        };
        let find = Find {
            compiled: &compiled,
            words: reading.words,
            settings: reading.settings,
            conversion_level: reading.conversion_level,
            types: text.find_render_types(render),
            source_map: render.source_map.as_ref(),
        };
        let placement = Placement {
            template: text.template,
            render,
            blocks: &blocks,
        };
        for (rule, places) in &mut found {
            collect_places(*rule, &find, &placement, places);
        }
    }
    let wants_model = rules.iter().any(|rule| {
        matches!(
            rule,
            StyleRule::ImportsFirst | StyleRule::SubqueryToCte | StyleRule::FinalCte
        )
    });
    let model = match wants_model {
        true => Model::read(text.template, text.renders, reading.settings),
        false => None,
    };
    for (rule, places) in &mut found {
        match rule {
            StyleRule::CommentRemove => {
                *places =
                    find_comment_places(text.template, text.renders, reading.settings);
            }
            StyleRule::ImportsFirst => {
                *places = model.as_ref().map(find_imports_first).unwrap_or_default();
            }
            StyleRule::SubqueryToCte => {
                *places = model.as_ref().map(find_subquery_to_cte).unwrap_or_default();
            }
            StyleRule::FinalCte => {
                *places = model
                    .as_ref()
                    .map(|model| find_final_cte(model, text.rename))
                    .unwrap_or_default();
            }
            StyleRule::QualifyColumns => {
                *places = text
                    .view
                    .zip(text.catalog)
                    .map(|(view, catalog)| {
                        find_qualify_columns(
                            view,
                            catalog,
                            reading.settings.qualify_columns,
                        )
                    })
                    .unwrap_or_default();
            }
            _ => {}
        }
        places.sort_by_key(|place| (place.line, place.shown_at.map(|at| at.start)));
    }
    found
}

/// The places of a rule of the project, in the order of the file, each once however many
/// renders show it.
pub(crate) fn find_custom_places(
    rule: &CompiledCustomRule,
    text: &Text,
    reading: &Reading,
) -> Vec<Place> {
    let blocks = find_jinja_blocks(text.template);
    let mut places: Vec<Place> = Vec::new();
    for render in text.renders {
        let Some(compiled) = Compiled::read(&render.sql) else {
            continue;
        };
        let find = Find {
            compiled: &compiled,
            words: reading.words,
            settings: reading.settings,
            conversion_level: reading.conversion_level,
            types: text.find_render_types(render),
            source_map: render.source_map.as_ref(),
        };
        let placement = Placement {
            template: text.template,
            render,
            blocks: &blocks,
        };
        for candidate in rule.find_candidates(&find) {
            // What the rule's own macro writes is no place to rewrite again.
            if let (Some(name), Mapped::ByMacro(call)) =
                (rule.macro_name(), placement.map(candidate.shown_at))
                && text
                    .template
                    .get(call.start..call.end)
                    .is_some_and(|written| written.contains(&name))
            {
                continue;
            }
            let place = placement.place(&candidate, &placement.render.sql);
            if !places.contains(&place) {
                places.push(place);
            }
        }
    }
    places.sort_by_key(|place| (place.line, place.shown_at.map(|at| at.start)));
    places
}

/// The places of one rule in one render that are not known already.
fn collect_places(
    rule: StyleRule,
    find: &Find,
    placement: &Placement,
    places: &mut Vec<Place>,
) {
    if rule == StyleRule::CommentRemove {
        return;
    }
    for candidate in find_candidates(rule, find) {
        let place = placement.place(&candidate, &placement.render.sql);
        if !places.contains(&place) {
            places.push(place);
        }
    }
}

/// Whether the SQL of every render reads: tokenizes and parses.
pub(crate) fn is_readable(renders: &[CompiledRender]) -> bool {
    renders
        .iter()
        .all(|render| Compiled::read(&render.sql).is_some())
}
