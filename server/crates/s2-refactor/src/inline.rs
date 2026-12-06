//! Rename a CTE or a table alias: every place of the file that reads the name.

use std::collections::BTreeMap;
use std::path::Path;

use s2_sql::TextSpan;

use crate::changes::{ChangeSet, Edit, HandPlace, Proof};
use crate::column::{check_new_name, find_error_line};
use crate::names::TABLE_USES;
use crate::refusal::Refusal;
use crate::syntax::DefinitionKind;
use crate::verify::{RenamedName, prepare_check, verify_model};
use crate::view::{ModelView, Place, Target};
use crate::World;

/// What is renamed: the CTE or the alias that is written at `defined`.
pub(crate) fn plan_name_rename(
    world: &World,
    file: &Path,
    kind: DefinitionKind,
    old: &str,
    defined: TextSpan,
    new: &str,
) -> Result<ChangeSet, Refusal> {
    let view = world.find_view_of_file(file).ok_or(Refusal::NoName)?;
    if let Some(line) = find_error_line(&view) {
        return Err(Refusal::FileError {
            file: view.path.clone(),
            line,
        });
    }
    check_new_name(new, &TABLE_USES)?;
    if old == new {
        return Err(Refusal::SameName {
            name: old.to_string(),
        });
    }
    refuse_taken_name(&view, kind, old, new)?;
    let (edits, by_hand) = gather_places(&view, kind, old, defined, new);
    let what = match kind {
        DefinitionKind::Cte => "the CTE",
        DefinitionKind::TableAlias => "the alias",
    };
    let title = format!("Rename {what} {old} to {new} in {}", view.path.display());
    let mut changes = ChangeSet::new(title, Proof::FileReadAgain);
    changes.edits = edits;
    changes.by_hand = by_hand;
    changes.renamed_names.push(RenamedName {
        file: view.path.clone(),
        old: old.to_string(),
        new: new.to_string(),
    });
    let check = prepare_check(world, &changes);
    let found = verify_model(&check, view.node, None);
    match found.first() {
        Some(first) => Err(crate::verify::refuse_difference(first)),
        None => Ok(changes),
    }
}

/// The name is another CTE of the statement, or another input of a select that reads
/// the renamed one.
fn refuse_taken_name(
    view: &ModelView,
    kind: DefinitionKind,
    old: &str,
    new: &str,
) -> Result<(), Refusal> {
    for render in &view.renders {
        let cte = render
            .syntax
            .definitions
            .iter()
            .any(|definition| definition.kind == DefinitionKind::Cte && definition.name == new);
        if cte {
            return Err(Refusal::CteExists {
                new: new.to_string(),
            });
        }
        for block in &render.lineage.shape.blocks {
            let s2_lineage::Block::Select(select) = block else {
                continue;
            };
            let reads_old = select.inputs.iter().any(|input| input.name == old);
            let has_new = select.inputs.iter().any(|input| input.name == new);
            if reads_old && has_new {
                return Err(Refusal::AliasExists {
                    new: new.to_string(),
                });
            }
        }
        if kind == DefinitionKind::TableAlias {
            let alias = render
                .syntax
                .definitions
                .iter()
                .any(|definition| definition.kind == DefinitionKind::TableAlias && definition.name == new);
            let _ = alias;
        }
    }
    Ok(())
}

/// The name where it is defined and where it is read, in every render.
fn gather_places(
    view: &ModelView,
    kind: DefinitionKind,
    old: &str,
    defined: TextSpan,
    new: &str,
) -> (Vec<Edit>, Vec<HandPlace>) {
    use s2_lineage::SymbolKind;
    let mut places: BTreeMap<TextSpan, ()> = BTreeMap::new();
    let mut by_hand: Vec<HandPlace> = Vec::new();
    places.insert(defined, ());
    for render in &view.renders {
        let defined_copies = render.gather_compiled_copies(defined);
        for symbol in &render.symbols {
            let kinds_match = match kind {
                DefinitionKind::Cte => {
                    matches!(symbol.kind, SymbolKind::Cte | SymbolKind::TableAlias)
                }
                DefinitionKind::TableAlias => symbol.kind == SymbolKind::TableAlias,
            };
            let reads_it = symbol.targets.iter().any(|target| match target {
                Target::Definition(span) => defined_copies.contains(span),
                _ => false,
            });
            if !kinds_match || !reads_it {
                continue;
            }
            match view.find_place(render, symbol.at) {
                Place::Written(at) => {
                    places.insert(at, ());
                }
                Place::Jinja(call) => by_hand.push(HandPlace {
                    file: view.path.clone(),
                    span: call,
                    at: view.template.line_column(call.start),
                    reason: format!(
                        "{} writes {old} here. The model has an error at this place until it \
                         is changed.",
                        view.template.slice(call).trim()
                    ),
                }),
                Place::Nowhere => {}
            }
        }
    }
    let edits = places
        .keys()
        .map(|span| Edit::replace(view.path.clone(), &view.template, *span, new, None))
        .collect();
    (edits, by_hand)
}
