//! `imports-first`: every `ref` and `source` is read in an import at the top, and the
//! body reads the import's name. Written as one CTE per input, or as entries of the
//! project's import macro.

use s2_sql::TextSpan;

use super::StyleRule;
use super::candidates::{Chain, Rewrite};
use super::dbt_call::{DbtCall, Input, read_dbt_tag};
use super::hand_imports::{
    CtesBegin, HandImport, HandVerdict, find_hand_imports, find_written_ctes,
    is_defined_twice, plan_removals, settle_gaps,
};
use super::import_call::{
    After, Call, ListShape, NewCall, NotKnown, add_entries, find_call_tags, read_call,
    write_entry,
};
use super::messages::plain_line;
use super::model_text::{Model, RenderRead, Slot, SlotKind, Spot};
use super::options::{ImportOrder, MaterializeHint};
use super::outline::{describe_relation, find_import_relation};
use super::place::{Finding, Place, PlacedFix};
use super::project_file::ImportStyle;
use super::sql::At;
use super::tree::AliasOfRead;
use super::undo::{HandAlias, ImportFor, Introduced, LeftAs};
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
    Entries { list: ListShape },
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
    let known_call = match &call {
        Some((_, Ok(Some(known)))) => Some(known),
        _ => None,
    };
    let call_imports = find_call_imports(model, known_call);
    let written = model
        .reads
        .first()
        .and_then(|render| find_written_ctes(model, render));
    let mut hand: Vec<HandImport> = Vec::new();
    if let Some(name) = macro_name {
        match find_hand_imports(model, name) {
            Ok(found) => hand = found,
            Err(reason) => places.push(left_place(model, 0, reason)),
        }
        settle_names(model, &mut hand, &call_imports, name);
        if let Some(ctes) = &written {
            let first_gap_at = find_first_gap_at(model, known_call);
            settle_gaps(model, &mut hand, ctes, first_gap_at, name);
        }
    }
    let moving: Vec<&HandImport> = hand
        .iter()
        .filter(|import| import.verdict == HandVerdict::Moves)
        .collect();
    let freed: Vec<(String, String)> = moving
        .iter()
        .map(|import| (import.name.to_lowercase(), import.relation.clone()))
        .collect();
    let existing: Vec<Existing> = existing
        .into_iter()
        .filter(|import| {
            !freed.contains(&(import.called.to_lowercase(), import.relation.clone()))
                && !is_defined_twice(model, &import.called)
        })
        .collect();
    let mut plans = plan_reads(model, &reads, &existing, &freed);
    for (read, plan) in reads.iter().zip(plans.iter_mut()) {
        let optioned = hand.iter().find_map(|import| match &import.verdict {
            HandVerdict::HasOption(reason) if import.def.contains(read.tag) => {
                Some(reason.clone())
            }
            _ => None,
        });
        if let Some(reason) = optioned {
            *plan = Plan::Refused(reason);
        }
    }
    let entries =
        gather_new_entries(&reads, &plans, &moving, &call_imports, style.order);
    let moved: Vec<usize> = match &written {
        Some(ctes) => moving
            .iter()
            .filter_map(|import| {
                ctes.iter().position(|cte| cte.start == import.def.start)
            })
            .collect(),
        None => Vec::new(),
    };
    let ctes_left = match &written {
        Some(ctes) if ctes.len() == moved.len() => CtesLeft::None,
        _ => CtesLeft::Some,
    };
    let head = match entries.is_empty() {
        true => None,
        false => Some(find_head(model, macro_name, &call, ctes_left)),
    };
    let order_of: Vec<String> =
        entries.iter().map(|entry| entry.relation.clone()).collect();
    if !moving.is_empty() {
        let conversion = Conversion {
            moving: &moving,
            written: written.as_deref(),
            moved: &moved,
            call: known_call,
            call_imports: &call_imports,
            head: head.as_ref(),
            order_of: &order_of,
            macro_name: macro_name.unwrap_or_default(),
        };
        places.extend(convert_hand_imports(model, &conversion));
    }
    for import in &hand {
        if let HandVerdict::Left(reason) = &import.verdict {
            places.push(left_place(model, import.name_at.start, reason.clone()));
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
                    edits.extend(write_import(
                        model,
                        head,
                        ImportToWrite {
                            name,
                            input: &read.input,
                            tag_text: &read.tag_text,
                        },
                        order,
                    ));
                    let import = Introduced::Import {
                        name: name.clone(),
                        entry: ImportFor {
                            input: read.input.describe(),
                            left: LeftAs::Read,
                        },
                    };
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
        rule: StyleRule::ImportsFirst.into(),
        shown_at: None,
        line: model.line_of(offset),
        what: String::new(),
        fixes: Vec::new(),
        blocked: Some(reason),
        change: None,
        needs_engine: None,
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
        rule: StyleRule::ImportsFirst.into(),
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
        needs_engine: None,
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

/// The name of the CTE that imports the input: the project's `imports.cte_names` for
/// CTEs; the macro of the project names its own.
fn name_import(model: &Model, input: &Input) -> String {
    let imports = &model.settings.imports;
    if imports.style == ImportStyle::Macro {
        return input.name().to_string();
    }
    let (pattern, source) = match input {
        Input::Ref(_) => (&imports.cte_names.reference, ""),
        Input::Source { source, .. } => (&imports.cte_names.source, source.as_str()),
    };
    pattern
        .replace("{model}", input.name())
        .replace("{table}", input.name())
        .replace("{source}", source)
}

/// `freed`: the names (in lower case) and relations of the import CTEs that become
/// entries of the call; such a name is not taken for an import of that relation.
fn plan_reads(
    model: &Model,
    reads: &[Read],
    existing: &[Existing],
    freed: &[(String, String)],
) -> Vec<Plan> {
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
        let name = name_import(model, &read.input);
        if !is_plain_name(&name) {
            plans.push(Plan::Refused(format!(
                "`{}` has no plain name that a CTE can have: dbt S2 does not write an import for it",
                read.input.describe()
            )));
            continue;
        }
        let freed_here = freed.contains(&(name.to_lowercase(), read.relation.clone()));
        let taken = !freed_here
            && model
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
    ctes_left: CtesLeft,
) -> Result<Head, String> {
    let mut found: Option<Head> = None;
    for render in &model.reads {
        let head = match (macro_name, call) {
            (Some(_), Some((_, Ok(Some(known))))) => Ok(Head::Entries {
                list: known.list.clone(),
            }),
            (Some(name), _) => find_new_call_head(model, render, name, ctes_left),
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
        (Head::Entries { list: a }, Head::Entries { list: b }) => a == b,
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
    ctes_left: CtesLeft,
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
            let then = match ctes_left {
                CtesLeft::Some => format!(",\n\n{indent}"),
                // Every CTE of the model becomes an entry: what stood after them follows.
                CtesLeft::None => String::new(),
            };
            Ok(Head::NewCall {
                plan,
                span: between,
                then,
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

/// An import to write: the name it has, the input and the tag that reads it.
struct ImportToWrite<'i> {
    name: &'i str,
    input: &'i Input,
    tag_text: &'i str,
}

/// The edits that write the import, as its tag reads the input.
fn write_import(
    model: &Model,
    head: &Head,
    import: ImportToWrite,
    order: usize,
) -> Vec<Rewrite> {
    let ImportToWrite {
        name,
        input,
        tag_text,
    } = import;
    match head {
        Head::Ctes(slot) => {
            let unit = &model.file.indent;
            let hint = match model.settings.imports.materialize {
                MaterializeHint::Plain => String::new(),
                MaterializeHint::Off => {
                    format!("{} ", model.word("with (materialize = off)"))
                }
            };
            let body = format!(
                "{}{unit}{} {hint}* {} {}",
                slot.indent,
                model.word("select"),
                model.word("from"),
                tag_text
            );
            let text = model.describe_cte(name, &body, &slot.indent);
            let chain = model.chain_of(slot, order);
            vec![Rewrite::chained(
                TextSpan::new(slot.at, slot.at),
                text,
                chain,
            )]
        }
        Head::Entries { list } => {
            let entry = write_entry(&model.settings.imports, input);
            add_entries(model.template, list, &[(order, entry)], |at| {
                model.indent_at(at)
            })
        }
        Head::NewCall { plan, span, then } => {
            let entry =
                plan.write_entry_line(&write_entry(&model.settings.imports, input));
            let chain: Chain = plan.chain(order, then);
            vec![Rewrite::chained(*span, entry, chain)]
        }
    }
}

/// Whether CTEs of the model's own stay once the hand-written imports are entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CtesLeft {
    Some,
    None,
}

/// What the call of the import macro already imports: its CTEs, by name and relation.
fn find_call_imports(model: &Model, call: Option<&Call>) -> Vec<(String, String)> {
    let Some(call) = call else {
        return Vec::new();
    };
    let mut found: Vec<(String, String)> = Vec::new();
    for render in &model.reads {
        let sql = &render.compiled.sql;
        for cte in &render.outline.ctes {
            let Spot::Macro(tag) = model.locate_token(render, cte.name) else {
                continue;
            };
            let Some(relation) = find_import_relation(sql, cte) else {
                continue;
            };
            let known = (cte.called.clone(), describe_relation(sql, relation));
            if tag == call.tag && !found.contains(&known) {
                found.push(known);
            }
        }
    }
    found
}

/// The name an import CTE that moves is read by: the CTE of the call that imports its
/// relation already, else the name the call gives its input.
fn target_name(import: &HandImport, call_imports: &[(String, String)]) -> String {
    call_imports
        .iter()
        .find(|(_, relation)| *relation == import.relation)
        .map(|(called, _)| called.clone())
        .unwrap_or_else(|| import.input.name().to_string())
}

/// Leaves an import CTE whose call name another CTE or table of the model has, or that
/// another moving one of another input would get too; until nothing changes.
fn settle_names(
    model: &Model,
    hand: &mut [HandImport],
    call_imports: &[(String, String)],
    macro_name: &str,
) {
    loop {
        let mut changed = false;
        for at in 0..hand.len() {
            if hand[at].verdict != HandVerdict::Moves
                || call_imports
                    .iter()
                    .any(|(_, relation)| *relation == hand[at].relation)
            {
                continue;
            }
            let wanted = hand[at].input.name().to_lowercase();
            let same_input = hand
                .iter()
                .filter(|other| {
                    other.verdict == HandVerdict::Moves
                        && other.relation == hand[at].relation
                        && other.name.eq_ignore_ascii_case(&wanted)
                })
                .count();
            let taken = model.reads.iter().any(|render| {
                let ctes = render
                    .tree
                    .cte_names
                    .iter()
                    .filter(|name| **name == wanted)
                    .count();
                let table = render.tree.tables.iter().any(|table| {
                    matches!(table.parts.as_slice(), [only] if only.to_lowercase() == wanted)
                });
                ctes > same_input || (ctes == 0 && table)
            });
            let twin = hand.iter().find(|other| {
                other.verdict == HandVerdict::Moves
                    && other.relation != hand[at].relation
                    && other.input.name().eq_ignore_ascii_case(&wanted)
            });
            let reason = match (taken, twin) {
                (true, _) => Some(format!(
                    "the name `{}` that {macro_name} would give `{}` is taken by another CTE or table of this model: dbt S2 leaves the CTE `{}`",
                    plain_line(hand[at].input.name()),
                    hand[at].input.describe(),
                    plain_line(&hand[at].name)
                )),
                (false, Some(other)) => Some(format!(
                    "`{}` and `{}` would both be imported as `{}`: dbt S2 leaves the CTEs `{}` and `{}`",
                    hand[at].input.describe(),
                    other.input.describe(),
                    plain_line(hand[at].input.name()),
                    plain_line(&hand[at].name),
                    plain_line(&other.name)
                )),
                (false, None) => None,
            };
            if let Some(reason) = reason {
                hand[at].verdict = HandVerdict::Left(reason);
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
}

/// An input that the call does not import yet.
struct NewEntry {
    relation: String,
    position: usize,
    /// The name its import has, for the alphabetical order.
    name: String,
    is_source: bool,
}

/// The inputs the call gets, in the order they stand in the file: the import CTEs that
/// move, and the `ref`s of the body that get an import.
fn gather_new_entries(
    reads: &[Read],
    plans: &[Plan],
    moving: &[&HandImport],
    call_imports: &[(String, String)],
    order: ImportOrder,
) -> Vec<NewEntry> {
    let mut entries: Vec<NewEntry> = Vec::new();
    let from_reads = reads
        .iter()
        .zip(plans)
        .filter_map(|(read, plan)| match plan {
            Plan::New { name, relation } => Some(NewEntry {
                relation: relation.clone(),
                position: read.tag.start,
                name: name.to_lowercase(),
                is_source: matches!(read.input, Input::Source { .. }),
            }),
            _ => None,
        });
    let from_ctes = moving
        .iter()
        .filter(|import| {
            !call_imports
                .iter()
                .any(|(_, relation)| *relation == import.relation)
        })
        .map(|import| NewEntry {
            relation: import.relation.clone(),
            position: import.def.start,
            name: import.input.name().to_lowercase(),
            is_source: matches!(import.input, Input::Source { .. }),
        });
    let mut all: Vec<NewEntry> = from_reads.chain(from_ctes).collect();
    match order {
        ImportOrder::FirstUse => all.sort_by_key(|entry| entry.position),
        ImportOrder::Alphabetical => {
            all.sort_by(|a, b| (&a.name, a.position).cmp(&(&b.name, b.position)))
        }
        ImportOrder::SourcesFirst => {
            all.sort_by_key(|entry| (!entry.is_source, entry.position))
        }
    }
    for entry in all {
        if !entries.iter().any(|known| known.relation == entry.relation) {
            entries.push(entry);
        }
    }
    entries
}

/// Where the text before the first CTE begins: after the comma that follows the call,
/// else after the `with`.
fn find_first_gap_at(model: &Model, call: Option<&Call>) -> Option<usize> {
    if let Some(comma) = call.and_then(|call| call.comma) {
        return Some(comma + 1);
    }
    let render = model.reads.first()?;
    match model.locate_token(render, render.outline.with?) {
        Spot::Written(at) => Some(at.end),
        _ => None,
    }
}

/// What the import CTEs that become entries need.
struct Conversion<'c> {
    moving: &'c [&'c HandImport],
    written: Option<&'c [super::hand_imports::WrittenCte]>,
    moved: &'c [usize],
    call: Option<&'c Call>,
    call_imports: &'c [(String, String)],
    head: Option<&'c Result<Head, String>>,
    order_of: &'c [String],
    macro_name: &'c str,
}

/// One place for every import CTE that becomes an entry: they go together, because
/// what joins them to the other CTEs depends on which of them go.
fn convert_hand_imports(model: &Model, conversion: &Conversion) -> Vec<Place> {
    let first = conversion.moving[0];
    let leave_all = |reason: &str| -> Vec<Place> {
        conversion
            .moving
            .iter()
            .map(|import| left_place(model, import.name_at.start, reason.to_string()))
            .collect()
    };
    let Some(written) = conversion.written else {
        return leave_all(
            "a CTE of this model is not written in this file: dbt S2 does not make its imports entries of the call",
        );
    };
    let begin = match conversion.call.and_then(|call| call.comma) {
        Some(comma) => CtesBegin::AfterCallComma(comma),
        None => CtesBegin::AfterWith,
    };
    let mut edits: Vec<Rewrite> =
        plan_removals(model.template, written, conversion.moved, begin)
            .into_iter()
            .map(Rewrite::delete)
            .collect();
    let mut introduced: Vec<Introduced> = Vec::new();
    for import in conversion.moving {
        let name = target_name(import, conversion.call_imports);
        let renamed = name != import.name;
        for read in &import.reads {
            let text = match (renamed, read.alias) {
                (false, _) => continue,
                (true, AliasOfRead::Aliased) => name.clone(),
                (true, AliasOfRead::Bare) => {
                    format!("{name} {} {}", model.word("as"), import.name)
                }
            };
            edits.push(Rewrite::replace(read.at, text));
        }
        introduced.push(Introduced::HandImport {
            name: import.name.clone(),
            alias: match renamed {
                true => HandAlias::Added,
                false => HandAlias::Kept,
            },
        });
        let in_call = conversion
            .call_imports
            .iter()
            .any(|(_, relation)| *relation == import.relation);
        let entry = match in_call {
            true => Introduced::ReadThrough { name: name.clone() },
            false => Introduced::Import {
                name: name.clone(),
                entry: ImportFor {
                    input: import.input.describe(),
                    left: LeftAs::Cte {
                        name: import.name.clone(),
                    },
                },
            },
        };
        if !introduced.iter().any(|known| known.is_same_as(&entry)) {
            introduced.push(entry);
        }
        if in_call {
            continue;
        }
        match conversion.head {
            Some(Ok(head)) => {
                let order = conversion
                    .order_of
                    .iter()
                    .position(|relation| *relation == import.relation)
                    .unwrap_or(0);
                for rewrite in write_import(
                    model,
                    head,
                    ImportToWrite {
                        name: import.input.name(),
                        input: &import.input,
                        tag_text: &import.tag_text,
                    },
                    order,
                ) {
                    if !edits.contains(&rewrite) {
                        edits.push(rewrite);
                    }
                }
            }
            Some(Err(reason)) => return leave_all(reason),
            None => return leave_all("dbt S2 found no place for the call"),
        }
    }
    let names: Vec<String> = conversion
        .moving
        .iter()
        .map(|import| format!("`{}`", plain_line(&import.name)))
        .collect();
    vec![Place {
        finding: Finding::Hint,
        rule: StyleRule::ImportsFirst.into(),
        shown_at: Some(first.name_at),
        line: model.line_of(first.name_at.start),
        what: format!(
            "the import CTEs {} are entries of {}",
            names.join(", "),
            conversion.macro_name
        ),
        fixes: vec![PlacedFix {
            title: format!(
                "write the import CTEs as entries of {}",
                conversion.macro_name
            ),
            edits,
            introduced,
        }],
        blocked: None,
        needs_engine: None,
        change: None,
    }]
}
