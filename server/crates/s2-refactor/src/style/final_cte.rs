//! `final-cte`: the last select becomes the CTE `final` and the model ends in
//! `select * from final`; a model that ends in `select * from <another cte>` has that
//! CTE renamed.

use s2_sql::{TextSpan, find_model_query};

use super::StyleRule;
use super::candidates::Rewrite;
use super::model_text::{Model, RenderRead, Spot};
use super::options::FinalCteWhen;
use super::outline::{find_import_relation, find_star_from_name};
use super::pipeline::RenameCteError;
use super::place::{Finding, Place, PlacedFix};
use super::shift::push_in_lines;
use super::undo::Introduced;

/// Renames the CTE defined at the span to the name, in every place that reads it.
pub(crate) type RenameCte<'a> =
    &'a dyn Fn(TextSpan, &str, &str) -> Result<Vec<Rewrite>, RenameCteError>;

pub(crate) fn find_final_cte(model: &Model, rename: Option<RenameCte>) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for render in &model.reads {
        let found = match model.holds_dbt_text {
            true => Some(left_place(model, 0, model.describe_dbt_text().to_string())),
            false => judge(model, render, rename),
        };
        if let Some(place) = found
            && !places.contains(&place)
        {
            places.push(place);
        }
    }
    let made = places.iter().filter(|place| place.is_rewritten()).count();
    if made == 0 {
        // The renders may leave it for the same reason in different places.
        let mut reasons: Vec<Option<String>> = Vec::new();
        places.retain(|place| {
            let fresh = !reasons.contains(&place.blocked);
            reasons.push(place.blocked.clone());
            fresh
        });
    } else if places.len() > 1 {
        let at = places[0].shown_at.map_or(0, |at| at.start);
        return vec![left_place(
            model,
            at,
            "the renders of this model do not end in the same place".to_string(),
        )];
    }
    places
}

fn left_place(model: &Model, offset: usize, reason: String) -> Place {
    Place {
        finding: Finding::NoHint,
        rule: StyleRule::FinalCte.into(),
        shown_at: None,
        line: model.line_of(offset),
        what: String::new(),
        fixes: Vec::new(),
        blocked: Some(reason),
        change: None,
        needs_engine: None,
    }
}

/// What to do with the end of one render's query; `None` when it ends as it should.
fn judge(
    model: &Model,
    render: &RenderRead,
    rename: Option<RenameCte>,
) -> Option<Place> {
    let sql = &render.compiled.sql;
    let outline = &render.outline;
    let final_name = model.settings.final_cte.clone();
    // A project that wants `final` only where a model has CTEs leaves the others.
    if model.settings.final_cte_when == FinalCteWhen::WithCtes
        && outline.ctes.is_empty()
    {
        return None;
    }
    if let Some((_, called)) = find_star_from_name(sql, outline)
        && let Some(cte) = outline
            .ctes
            .iter()
            .find(|cte| cte.called.eq_ignore_ascii_case(&called))
    {
        if called.eq_ignore_ascii_case(&final_name) {
            return None;
        }
        if find_import_relation(sql, cte).is_none() {
            return Some(rename_place(
                model,
                render,
                cte.name,
                &called,
                &final_name,
                rename,
            ));
        }
    }
    Some(wrap_place(model, render, &final_name))
}

/// The last CTE is read by `select * from it`: it is named `final`.
fn rename_place(
    model: &Model,
    render: &RenderRead,
    name: usize,
    old: &str,
    new: &str,
    rename: Option<RenameCte>,
) -> Place {
    let at = model
        .offset_of(&model.locate_token(render, name))
        .unwrap_or(0);
    if render.tree.takes_name(new) {
        return left_place(
            model,
            at,
            format!(
                "the name `{new}` is taken: dbt S2 does not rename the CTE `{old}` to it"
            ),
        );
    }
    let defined = match model.locate_token(render, name) {
        Spot::Written(span) => span,
        spot => {
            let what = format!("the CTE `{old}`");
            let reason = model.why_not_written(&spot, &what).unwrap_or_default();
            return left_place(model, at, reason);
        }
    };
    let edits = match rename {
        Some(rename) => match rename(defined, old, new) {
            Ok(edits) => edits,
            Err(reason) => return left_place(model, at, reason.to_string()),
        },
        None => Vec::new(),
    };
    Place {
        finding: Finding::Hint,
        rule: StyleRule::FinalCte.into(),
        shown_at: Some(defined),
        line: model.line_of(defined.start),
        what: format!("`{old}` is the last CTE: it is named `{new}`"),
        fixes: vec![PlacedFix {
            title: format!("rename the CTE `{old}` to `{new}`"),
            edits,
            introduced: vec![Introduced::FinalRename {
                old: old.to_string(),
                new: new.to_string(),
            }],
        }],
        blocked: None,
        change: Some((old.to_string(), new.to_string())),
        needs_engine: None,
    }
}

/// The last select is written as the CTE `final`, and the model ends in
/// `select * from final`.
fn wrap_place(model: &Model, render: &RenderRead, new: &str) -> Place {
    let outline = &render.outline;
    let start_spot = model.locate_token(render, outline.body);
    let at = model.offset_of(&start_spot).unwrap_or(0);
    let left = |reason: String| left_place(model, at, reason);
    if let Some(query) = find_model_query(&render.compiled.parsed)
        && query.order_by.is_some()
        && query.limit_clause.is_none()
        && query.fetch.is_none()
    {
        return left(format!(
            "the last select has an `order by` without `limit`: the order would no longer be promised by `{new}`"
        ));
    }
    if render.tree.takes_name(new) {
        return left(format!(
            "the name `{new}` is taken: dbt S2 does not write the last select as a CTE with it"
        ));
    }
    let what = "the last select";
    let Spot::Written(first) = start_spot else {
        let reason = model.why_not_written(&start_spot, what).unwrap_or_default();
        return left(reason);
    };
    let end = content_end(model.template);
    let wrapped = TextSpan::new(first.start, end);
    if end < first.end
        || model.cuts_a_block(wrapped)
        || model.find_block(first).is_some()
    {
        return left(
            "the last select starts or ends inside a Jinja block: dbt S2 wraps only text of the file outside blocks"
                .to_string(),
        );
    }
    let previous = match outline.ctes.last() {
        None => None,
        Some(last) => match model.locate_token(render, last.close) {
            Spot::Written(span) => Some(span.end),
            Spot::Macro(call) => Some(call.end),
            spot => {
                let reason = model
                    .why_not_written(&spot, "the CTE before the last select")
                    .unwrap_or_default();
                return left(reason);
            }
        },
    };
    let unit = model.file.indent.clone();
    let indent = model.indent_at(first.start);
    let (comma_after_previous, opening) = match (previous, model.file.comma) {
        (None, _) => (
            None,
            format!("{} {new} {} (", model.word("with"), model.word("as")),
        ),
        (Some(end), super::file_style::CommaPosition::Trailing) => {
            (Some(end), format!("{new} {} (", model.word("as")))
        }
        (Some(_), super::file_style::CommaPosition::Leading) => {
            (None, format!(", {new} {} (", model.word("as")))
        }
    };
    let mut edits = Vec::new();
    if let Some(end) = comma_after_previous {
        edits.push(Rewrite::insert(end, ","));
    }
    edits.push(Rewrite::insert(
        first.start,
        format!("{opening}\n{indent}{unit}"),
    ));
    edits.extend(push_in_lines(
        model.template,
        first.start,
        end,
        &unit,
        &model.quoted,
    ));
    edits.push(Rewrite::insert(
        end,
        format!(
            "\n{indent})\n\n{indent}{} * {} {new}",
            model.word("select"),
            model.word("from")
        ),
    ));
    Place {
        finding: Finding::Hint,
        rule: StyleRule::FinalCte.into(),
        shown_at: Some(first),
        line: model.line_of(first.start),
        what: format!("the last select is written as the CTE `{new}`"),
        fixes: vec![PlacedFix {
            title: format!("write the last select as the CTE `{new}`"),
            edits,
            introduced: vec![Introduced::FinalWrap {
                name: new.to_string(),
            }],
        }],
        blocked: None,
        change: Some((String::new(), new.to_string())),
        needs_engine: None,
    }
}

/// Where the model's SQL ends in the template: before the white space after it and a
/// `;`.
fn content_end(template: &str) -> usize {
    let end = template.trim_end().len();
    match template[..end].strip_suffix(';') {
        Some(before) => before.trim_end().len(),
        None => end,
    }
}
