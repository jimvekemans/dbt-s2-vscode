//! `imports-first`: every `ref` and `source` is read in an import at the top, and the
//! body reads the import's name. Written as one CTE per input, or as entries of the
//! project's import macro.

use s2_sql::TextSpan;

use super::StyleRule;
use super::candidates::{Chain, Rewrite};
use super::dbt_call::{DbtCall, Input, read_dbt_tag};
use super::import_call::{
    After, Call, ListShape, NewCall, NotKnown, add_entries, find_call_tags, read_call,
    write_entry,
};
use super::messages::plain_line;
use super::model_text::{Model, RenderRead, Slot, SlotKind, Spot};
use super::outline::{describe_relation, find_import_relation};
use super::place::{Finding, Place, PlacedFix};
use super::project_file::ImportStyle;
use super::sql::At;
use super::undo::Introduced;
use crate::names::is_plain_name;

/// A `ref` or a `source` that a table of the query reads.
struct Read {
    tag: TextSpan,
    tag_text: String,
    input: Input,
    /// The relation as the compiled SQL names it.
    relation: String,
    /// Which top-level CTE reads it; `None` for the query after them.
    container: Option<usize>,
}

/// A read that is not changed, and why.
struct Left {
    shown_at: Option<TextSpan>,
    line_of: usize,
    reason: String,
}

/// An import that the model already has.
struct Existing {
    called: String,
    relation: String,
    index: usize,
}

/// Where the imports are written.
enum Head {
    /// CTEs: before the first CTE or before the query.
    Ctes(Slot),
    /// Entries added to the call that is there.
    Entries { list: ListShape, indent_at: usize },
    /// A call that is not there yet.
    NewCall {
        plan: NewCall,
        span: TextSpan,
        then: String,
    },
}

pub(crate) fn find_imports_first(model: &Model) -> Vec<Place> {
    let mut places = Vec::new();
    let mut reads: Vec<Read> = Vec::new();
    let mut existing: Vec<Existing> = Vec::new();
    let mut left: Vec<Left> = Vec::new();
    for render in &model.reads {
        collect_render(model, render, &mut reads, &mut existing, &mut left);
    }
    if model.holds_dbt_text {
        if !reads.is_empty() {
            places.push(blocked_model(model, reads[0].tag));
        }
        return places;
    }
    reads.sort_by_key(|read| read.tag.start);
    let style = &model.settings.imports;
    let macro_name = match style.style {
        ImportStyle::Macro => style.macro_name.as_deref(),
        ImportStyle::Cte => None,
    };
    let call = macro_name.map(|name| (name, find_call(model, name)));
    if let Some((name, Err(why))) = &call {
        let reason = why.describe(name);
        for read in &reads {
            places.push(left_place(model, read.tag.start, reason.clone()));
        }
        places.extend(left.into_iter().map(|item| to_place(model, item)));
        return sorted(places);
    }
    let plans = plan_reads(model, &reads, &existing);
    let new_inputs: Vec<&Plan> = plans.iter().filter(|plan| plan.is_new()).collect();
    let head = match new_inputs.is_empty() {
        true => None,
        false => Some(find_head(model, macro_name, &call)),
    };
    let mut order_of: Vec<String> = Vec::new();
    for plan in &plans {
        if let Plan::New { relation, .. } = plan
            && !order_of.contains(relation)
        {
            order_of.push(relation.clone());
        }
    }
    for (read, plan) in reads.iter().zip(&plans) {
        let place = match plan {
            Plan::Existing(called) => {
                let edit = Rewrite::replace(read.tag, called.clone());
                let through = Introduced::ReadThrough {
                    name: called.clone(),
                };
                made_place(model, read, called, vec![edit], through)
            }
            Plan::Refused(reason) => left_place(model, read.tag.start, reason.clone()),
            Plan::New { name, relation } => match &head {
                Some(Ok(head)) => {
                    let order =
                        order_of.iter().position(|r| r == relation).unwrap_or(0);
                    let mut edits = vec![Rewrite::replace(read.tag, name.clone())];
                    edits.extend(write_import(model, head, &reads, relation, order));
                    let import = Introduced::Import { name: name.clone() };
                    made_place(model, read, name, edits, import)
                }
                Some(Err(reason)) => left_place(model, read.tag.start, reason.clone()),
                None => left_place(model, read.tag.start, String::new()),
            },
        };
        places.push(place);
    }
    places.extend(left.into_iter().map(|item| to_place(model, item)));
    sorted(places)
}

fn sorted(mut places: Vec<Place>) -> Vec<Place> {
    places.sort_by_key(|place| (place.line, place.shown_at.map(|at| at.start)));
    places
}

fn to_place(model: &Model, item: Left) -> Place {
    left_place(model, item.line_of, item.reason)
}

/// A place the rule leaves as it is, at `offset` of the file.
fn left_place(model: &Model, offset: usize, reason: String) -> Place {
    Place {
        finding: Finding::NoHint,
        rule: StyleRule::ImportsFirst,
        shown_at: None,
        line: model.line_of(offset),
        what: String::new(),
        fixes: Vec::new(),
        blocked: Some(reason),
        change: None,
    }
}

fn blocked_model(model: &Model, tag: TextSpan) -> Place {
    left_place(model, tag.start, model.describe_dbt_text().to_string())
}

fn made_place(
    model: &Model,
    read: &Read,
    name: &str,
    edits: Vec<Rewrite>,
    introduced: Introduced,
) -> Place {
    Place {
        finding: Finding::Hint,
        rule: StyleRule::ImportsFirst,
        shown_at: Some(read.tag),
        line: model.line_of(read.tag.start),
        what: format!(
            "`{}` is read in an import at the top",
            read.input.describe()
        ),
        fixes: vec![PlacedFix {
            title: format!("read the import `{name}`"),
            edits,
            introduced: vec![introduced],
        }],
        blocked: None,
        change: None,
    }
}

/// What a render shows: the reads, the imports, and what is left.
fn collect_render(
    model: &Model,
    render: &RenderRead,
    reads: &mut Vec<Read>,
    existing: &mut Vec<Existing>,
    left: &mut Vec<Left>,
) {
    let macro_name = model.settings.imports.macro_name.as_deref();
    let sql = &render.compiled.sql;
    let mut import_names: Vec<usize> = Vec::new();
    for (index, cte) in render.outline.ctes.iter().enumerate() {
        let Some(relation) = find_import_relation(sql, cte) else {
            continue;
        };
        import_names.push(sql.span(relation.first).start);
        let known = Existing {
            called: cte.called.clone(),
            relation: describe_relation(sql, relation),
            index,
        };
        if !existing
            .iter()
            .any(|seen| seen.called == known.called && seen.relation == known.relation)
        {
            existing.push(known);
        }
    }
    for table in &render.tree.tables {
        if import_names.contains(&table.name.start) {
            continue;
        }
        let Spot::Macro(call) = model.locate(render, table.name) else {
            continue;
        };
        let written = model.text(call).to_string();
        if is_the_model_itself(&written) || is_a_call_of(&written, macro_name) {
            continue;
        }
        let word = table.parts.last().cloned().unwrap_or_default();
        let at = find_token_at(render, table.name.start);
        let container = at.and_then(|at| container_of(render, at));
        let relation = table
            .parts
            .iter()
            .map(|part| part.to_lowercase())
            .collect::<Vec<_>>()
            .join(".");
        match read_dbt_tag(&written) {
            Some(tag) => {
                if reads.iter().any(|read| read.tag == call)
                    || left.iter().any(|item| item.shown_at == Some(call))
                {
                    continue;
                }
                if let Some(block) = model.find_block(call) {
                    let spot = Spot::Block {
                        at: call,
                        whole: block.whole,
                        word: block.word.clone(),
                    };
                    let what = format!("`{}`", plain_line(&written));
                    left.push(Left {
                        shown_at: Some(call),
                        line_of: call.start,
                        reason: model.why_not_written(&spot, &what).unwrap_or_default(),
                    });
                    continue;
                }
                let reason = match (&tag.call, tag.trims) {
                    (_, true) => Some(format!(
                        "`{}` trims white space with `-`: dbt S2 does not replace it",
                        plain_line(&written)
                    )),
                    (DbtCall::PackageOrVersion, _) => Some(format!(
                        "`{}` names a package or a version: dbt S2 does not write an import for it",
                        plain_line(&written)
                    )),
                    (DbtCall::NotWritten, _) => Some(format!(
                        "`{}` does not name its input with a text: dbt S2 does not write an import for it",
                        plain_line(&written)
                    )),
                    (DbtCall::Plain(_), false) => None,
                };
                match (&tag.call, reason) {
                    (DbtCall::Plain(input), None) => reads.push(Read {
                        tag: call,
                        tag_text: written,
                        input: input.clone(),
                        relation,
                        container,
                    }),
                    (_, reason) => left.push(Left {
                        shown_at: Some(call),
                        line_of: call.start,
                        reason: reason.unwrap_or_default(),
                    }),
                }
            }
            None => {
                let spot = match model.find_block_whole(call) {
                    Some(block) => Spot::Block {
                        at: call,
                        whole: block.whole,
                        word: block.word.clone(),
                    },
                    None => Spot::Macro(call),
                };
                let reason = model
                    .why_not_written(&spot, &format!("`{word}`"))
                    .unwrap_or_default();
                let at = find_read_in(model, call, &word).unwrap_or(call.start);
                if left.iter().any(|item| item.line_of == at) {
                    continue;
                }
                left.push(Left {
                    shown_at: None,
                    line_of: at,
                    reason,
                });
            }
        }
    }
}

/// Where in the Jinja at `call` a `ref` or a `source` of the name stands.
fn find_read_in(model: &Model, call: TextSpan, name: &str) -> Option<usize> {
    s2_draft::scan_jinja(model.text(call))
        .tags
        .into_iter()
        .find_map(|tag| {
            let at =
                TextSpan::new(call.start + tag.span.start, call.start + tag.span.end);
            match read_dbt_tag(model.text(at))?.call {
                DbtCall::Plain(input) if input.name() == name => Some(at.start),
                _ => None,
            }
        })
}

/// `{{ this }}`: the relation of the model itself.
fn is_the_model_itself(tag: &str) -> bool {
    let inner = tag.trim_start_matches("{{").trim_end_matches("}}");
    inner.trim_matches(['-', '+', ' ', '\n', '\t']) == "this"
}

/// A call of the project's import macro: what it writes is the imports themselves.
fn is_a_call_of(tag: &str, macro_name: Option<&str>) -> bool {
    let Some(name) = macro_name else {
        return false;
    };
    let inner = tag.trim_start_matches("{{").trim_start_matches(['-', '+']);
    inner
        .trim_start()
        .strip_prefix(name)
        .is_some_and(|rest| rest.trim_start().starts_with('('))
}

fn find_token_at(render: &RenderRead, offset: usize) -> Option<At> {
    let sql = &render.compiled.sql;
    (0..sql.len()).find(|at| sql.span(*at).start == offset)
}

/// The top-level CTE that holds the token.
fn container_of(render: &RenderRead, at: At) -> Option<usize> {
    render
        .outline
        .ctes
        .iter()
        .position(|cte| cte.open < at && at < cte.close)
}

/// What is done with one read.
enum Plan {
    /// The model has an import of it already, by this name.
    Existing(String),
    New {
        name: String,
        relation: String,
    },
    Refused(String),
}

impl Plan {
    fn is_new(&self) -> bool {
        matches!(self, Plan::New { .. })
    }
}

fn plan_reads(model: &Model, reads: &[Read], existing: &[Existing]) -> Vec<Plan> {
    let mut plans: Vec<Plan> = Vec::new();
    for read in reads {
        let usable = existing.iter().find(|import| {
            import.relation == read.relation
                && read
                    .container
                    .is_none_or(|container| import.index < container)
        });
        if let Some(import) = usable {
            plans.push(Plan::Existing(import.called.clone()));
            continue;
        }
        let name = read.input.name().to_string();
        if !is_plain_name(&name) {
            plans.push(Plan::Refused(format!(
                "`{}` has no plain name that a CTE can have: dbt S2 does not write an import for it",
                read.input.describe()
            )));
            continue;
        }
        let taken = model
            .reads
            .iter()
            .any(|render| render.tree.takes_name(&name));
        if taken {
            plans.push(Plan::Refused(format!(
                "the name `{name}` is taken by another CTE or table of this model: dbt S2 does not write an import with it"
            )));
            continue;
        }
        plans.push(Plan::New {
            name,
            relation: read.relation.clone(),
        });
    }
    // Two inputs that would get one name are both left.
    let mut names: Vec<(String, String, usize)> = Vec::new();
    for (position, plan) in plans.iter().enumerate() {
        if let Plan::New { name, relation } = plan {
            names.push((name.to_lowercase(), relation.clone(), position));
        }
    }
    for (name, relation, position) in &names {
        let other = names
            .iter()
            .find(|(other_name, other_relation, _)| {
                other_name == name && other_relation != relation
            })
            .map(|(_, _, other)| *other);
        if let Some(other) = other {
            plans[*position] = Plan::Refused(format!(
                "`{}` and `{}` would both be imported as `{name}`: dbt S2 writes neither",
                reads[*position].input.describe(),
                reads[other].input.describe()
            ));
        }
    }
    plans
}

fn find_call(model: &Model, name: &str) -> Result<Option<Call>, NotKnown> {
    let tags = find_call_tags(model.template, name);
    match tags.as_slice() {
        [] => Ok(None),
        [tag] => {
            let call = read_call(model.template, *tag, name)?;
            check_call_is_first(model, &call)?;
            Ok(Some(call))
        }
        _ => Err(NotKnown::More),
    }
}

/// The model's query starts with what the call writes, and a comma or a `select`
/// follows it.
fn check_call_is_first(model: &Model, call: &Call) -> Result<(), NotKnown> {
    if call.after == After::Other {
        return Err(NotKnown::NeitherCommaNorSelect);
    }
    for render in &model.reads {
        let Some(with) = render.outline.with else {
            return Err(NotKnown::SomethingBefore);
        };
        match model.locate_token(render, with) {
            Spot::Macro(written) if written == call.tag => {}
            _ => return Err(NotKnown::SomethingBefore),
        }
    }
    Ok(())
}

/// Where the new imports are written, or why they cannot be.
fn find_head(
    model: &Model,
    macro_name: Option<&str>,
    call: &Option<(&str, Result<Option<Call>, NotKnown>)>,
) -> Result<Head, String> {
    let mut found: Option<Head> = None;
    for render in &model.reads {
        let head = match (macro_name, call) {
            (Some(_), Some((_, Ok(Some(known))))) => Ok(Head::Entries {
                list: known.list.clone(),
                indent_at: known.tag.start,
            }),
            (Some(name), _) => find_new_call_head(model, render, name),
            (None, _) => find_cte_head(model, render),
        }?;
        match &found {
            None => found = Some(head),
            Some(other) if same_head(other, &head) => {}
            Some(_) => {
                return Err(
                    "the renders of this model start their query in different places"
                        .to_string(),
                );
            }
        }
    }
    found.ok_or_else(|| "the model has no query".to_string())
}

fn same_head(a: &Head, b: &Head) -> bool {
    match (a, b) {
        (Head::Ctes(a), Head::Ctes(b)) => a == b,
        (Head::Entries { list: a, .. }, Head::Entries { list: b, .. }) => a == b,
        (Head::NewCall { span: a, .. }, Head::NewCall { span: b, .. }) => a == b,
        _ => false,
    }
}

fn find_cte_head(model: &Model, render: &RenderRead) -> Result<Head, String> {
    let outline = &render.outline;
    match outline.ctes.first() {
        Some(first) => match model.locate_token(render, first.name) {
            Spot::Written(at) => {
                let first_on_line = model.template[..at.start]
                    .rsplit('\n')
                    .next()
                    .is_some_and(|before| before.trim().is_empty());
                let indent = match first_on_line {
                    true => model.indent_at(at.start),
                    false => String::new(),
                };
                Ok(Head::Ctes(Slot {
                    at: at.start,
                    kind: SlotKind::Before,
                    indent,
                }))
            }
            Spot::Macro(call) => Err(format!(
                "the model starts with the macro call `{}`: dbt S2 writes no import before it",
                plain_line(model.text(call))
            )),
            Spot::Block { .. } => Err(
                "the first CTE of the model is inside a Jinja block: dbt S2 writes no import before it"
                    .to_string(),
            ),
            Spot::Nowhere => Err(model.describe_dbt_text().to_string()),
        },
        None => match model.locate_token(render, outline.start) {
            Spot::Written(at) => Ok(Head::Ctes(Slot {
                at: at.start,
                kind: SlotKind::Alone,
                indent: model.indent_at(at.start),
            })),
            Spot::Macro(call) => Err(format!(
                "the query of the model is written by the macro call `{}`: dbt S2 writes no import before it",
                plain_line(model.text(call))
            )),
            Spot::Block { .. } => Err(
                "the query of the model starts inside a Jinja block: dbt S2 writes no import before it"
                    .to_string(),
            ),
            Spot::Nowhere => Err(model.describe_dbt_text().to_string()),
        },
    }
}

/// A call of the macro is written where the model's `with` or its query starts.
fn find_new_call_head(
    model: &Model,
    render: &RenderRead,
    macro_name: &str,
) -> Result<Head, String> {
    let outline = &render.outline;
    let plan = NewCall::plan(&model.settings.imports, macro_name);
    match (outline.with, outline.ctes.first()) {
        (Some(with), Some(first)) => {
            if outline.recursive {
                return Err(format!(
                    "a `with recursive` cannot be joined to a call of {macro_name}: dbt S2 writes no import before it"
                ));
            }
            let (Spot::Written(with_at), Spot::Written(first_at)) = (
                model.locate_token(render, with),
                model.locate_token(render, first.name),
            ) else {
                return Err(
                    "the `with` of the model is not written in this file: dbt S2 writes no call before it"
                        .to_string(),
                );
            };
            let between = TextSpan::new(with_at.start, first_at.start);
            let gap = &model.template[with_at.end..first_at.start];
            if !gap.trim().is_empty() {
                return Err(
                    "a comment stands between `with` and the first CTE: dbt S2 writes no call there"
                        .to_string(),
                );
            }
            let first_on_line = model.template[..first_at.start]
                .rsplit('\n')
                .next()
                .is_some_and(|before| before.trim().is_empty());
            let indent = match first_on_line {
                true => model.indent_at(first_at.start),
                false => String::new(),
            };
            Ok(Head::NewCall {
                plan,
                span: between,
                then: format!(",\n\n{indent}"),
            })
        }
        _ => match model.locate_token(render, outline.start) {
            Spot::Written(at) => Ok(Head::NewCall {
                plan,
                span: TextSpan::new(at.start, at.start),
                then: format!("\n\n{}", model.indent_at(at.start)),
            }),
            _ => Err(
                "the query of the model does not start in this file: dbt S2 writes no call before it"
                    .to_string(),
            ),
        },
    }
}

/// The edits that write the import of the input that `relation` names.
fn write_import(
    model: &Model,
    head: &Head,
    reads: &[Read],
    relation: &str,
    order: usize,
) -> Vec<Rewrite> {
    let Some(first) = reads.iter().find(|read| read.relation == relation) else {
        return Vec::new();
    };
    match head {
        Head::Ctes(slot) => {
            let unit = &model.file.indent;
            let body = format!(
                "{}{unit}{} * {} {}",
                slot.indent,
                model.word("select"),
                model.word("from"),
                first.tag_text
            );
            let text = model.describe_cte(first.input.name(), &body, &slot.indent);
            let chain = model.chain_of(slot, order);
            vec![Rewrite::chained(
                TextSpan::new(slot.at, slot.at),
                text,
                chain,
            )]
        }
        Head::Entries { list, indent_at } => {
            let entry = write_entry(&model.settings.imports, &first.input);
            let _ = indent_at;
            add_entries(model.template, list, &[(order, entry)], |at| {
                model.indent_at(at)
            })
        }
        Head::NewCall { plan, span, then } => {
            let entry = plan
                .write_entry_line(&write_entry(&model.settings.imports, &first.input));
            let chain: Chain = plan.chain(order, then);
            vec![Rewrite::chained(*span, entry, chain)]
        }
    }
}
