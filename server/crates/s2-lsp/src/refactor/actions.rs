//! The other changes as code actions: on the light bulb where a problem offers them,
//! in the Refactor menu, and greyed out there with the reason when they cannot be
//! offered.

use std::path::Path;

use lsp_types::{
    CodeAction, CodeActionDisabled, CodeActionKind, CodeActionOrCommand,
    CodeActionParams, Diagnostic, NumberOrString,
};
use s2_project::NodeKind;
use s2_refactor::{
    ChangeSet, ProjectFiles, Refusal, World, count_star_columns, describe_refusal,
    find_model_entry_at, plan_expand_star, plan_qualify, plan_yaml_columns,
};
use s2_sql::{SqlText, Utf16Position};

use crate::refactor::edits::{Confirmation, prepare_workspace_edit};
use crate::refactor::ports::EditorFiles;

/// Sentences that say a change has nothing to do at the place: no action at all.
const NOTHING_HERE: [&str; 4] = [
    "There is no `*` here to expand.",
    "There is no select here.",
    "This select reads one table: its columns need no table name.",
    "Every column here has its table name.",
];

/// When the light bulb shows an action, unasked: the Refactor menu shows them all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unasked {
    /// Wherever it can be made: it is about the place under the cursor.
    AtPlace,
    /// Only with a problem that offers it.
    WithProblem,
}

/// What a change answers at the place.
enum Offer {
    Changes(Box<ChangeSet>),
    Greyed { title: String, reason: String },
    Nothing,
}

pub fn gather_refactor_actions(
    world: &World,
    files: &EditorFiles,
    relative: &Path,
    params: &CodeActionParams,
) -> Vec<CodeActionOrCommand> {
    let Some(text) = files.read_file(relative) else {
        return Vec::new();
    };
    let Some(offset) = SqlText::new(&text).byte_offset_of_utf16(Utf16Position {
        line: params.range.start.line,
        character: params.range.start.character,
    }) else {
        return Vec::new();
    };
    let selected = match params.range.start == params.range.end {
        true => Unasked::WithProblem,
        false => Unasked::AtPlace,
    };
    let yaml_codes = &["yaml-column", "contract-column"][..];
    let extension = relative.extension().and_then(|ext| ext.to_str());
    let mut actions = Vec::new();
    let mut add = |unasked: Unasked, codes: &[&str], plan: &dyn Fn() -> Offer| {
        let ask = Ask::read(params, unasked, codes);
        if ask != Ask::Hidden {
            actions.extend(prepare_action(plan(), files, ask));
        }
    };
    match extension {
        Some("sql") => {
            let Some(model) = find_model_of_file(world, relative) else {
                return Vec::new();
            };
            add(Unasked::AtPlace, &["select-star"], &|| {
                offer_expand_star(world, relative, offset)
            });
            add(selected, &["ambiguous-column"], &|| {
                offer_qualify(world, relative, offset)
            });
            add(Unasked::WithProblem, yaml_codes, &|| {
                offer_yaml_columns(world, &model)
            });
        }
        Some("yml" | "yaml") => {
            let model = find_model_entry_at(&text, offset)
                .and_then(|name| find_model_named(world, &name));
            if let Some(model) = model {
                add(Unasked::AtPlace, yaml_codes, &|| {
                    offer_yaml_columns(world, &model)
                });
            }
        }
        _ => {}
    }
    actions
        .into_iter()
        .map(CodeActionOrCommand::CodeAction)
        .collect()
}

fn find_model_of_file(world: &World, relative: &Path) -> Option<s2_project::NodeId> {
    world
        .project
        .snapshot
        .enabled_nodes()
        .find(|node| {
            node.kind == NodeKind::Model && node.file_path.as_deref() == Some(relative)
        })
        .map(|node| node.id.clone())
}

fn find_model_named(world: &World, name: &str) -> Option<s2_project::NodeId> {
    world
        .project
        .snapshot
        .enabled_nodes()
        .find(|node| node.kind == NodeKind::Model && node.name == name)
        .map(|node| node.id.clone())
}

fn offer_expand_star(world: &World, relative: &Path, offset: usize) -> Offer {
    let title = match count_star_columns(world, relative, offset) {
        Ok(count) => format!("Expand `*` to {count} columns"),
        Err(_) => "Expand `*`".to_string(),
    };
    judge(plan_expand_star(world, relative, offset), title)
}

fn offer_qualify(world: &World, relative: &Path, offset: usize) -> Offer {
    judge(
        plan_qualify(world, relative, offset),
        "Add the table name to the columns".to_string(),
    )
}

fn offer_yaml_columns(world: &World, model: &s2_project::NodeId) -> Offer {
    let name = world
        .project
        .snapshot
        .nodes
        .get(model)
        .map(|node| node.name.clone())
        .unwrap_or_default();
    judge(
        plan_yaml_columns(world, model),
        format!("Add the columns of {name} to YAML"),
    )
}

fn judge(planned: Result<ChangeSet, Refusal>, greyed_title: String) -> Offer {
    match planned {
        Ok(changes) => Offer::Changes(Box::new(changes)),
        Err(refusal) => {
            let reason = describe_refusal(&refusal);
            let nothing = NOTHING_HERE.contains(&reason.as_str())
                || matches!(refusal, Refusal::NoName)
                || reason.contains(" lists every column of ");
            match nothing {
                true => Offer::Nothing,
                false => Offer::Greyed {
                    title: greyed_title,
                    reason,
                },
            }
        }
    }
}

/// How the request asks for an action: from the Refactor menu, on the light bulb with
/// a problem that offers it, unasked at its place, or not at all.
#[derive(Debug, Clone, PartialEq)]
enum Ask {
    Menu,
    Problem(Vec<Diagnostic>),
    Unasked,
    Hidden,
}

impl Ask {
    fn read(params: &CodeActionParams, unasked: Unasked, codes: &[&str]) -> Ask {
        let menu = params.context.only.as_ref().is_some_and(|only| {
            only.iter().any(|kind| {
                kind.as_str().starts_with(CodeActionKind::REFACTOR.as_str())
            })
        });
        let problems: Vec<Diagnostic> = params
            .context
            .diagnostics
            .iter()
            .filter(|diagnostic| match &diagnostic.code {
                Some(NumberOrString::String(code)) => codes.contains(&code.as_str()),
                _ => false,
            })
            .cloned()
            .collect();
        match (menu, problems.is_empty(), unasked) {
            (true, ..) => Ask::Menu,
            (false, false, _) => Ask::Problem(problems),
            (false, true, Unasked::AtPlace) => Ask::Unasked,
            (false, true, Unasked::WithProblem) => Ask::Hidden,
        }
    }
}

/// A quick fix with its problem on the light bulb, a refactoring otherwise; greyed out
/// with its reason only in the Refactor menu.
fn prepare_action(offer: Offer, files: &EditorFiles, ask: Ask) -> Option<CodeAction> {
    let menu = ask == Ask::Menu;
    let (kind, diagnostics) = match ask {
        Ask::Problem(problems) => (CodeActionKind::QUICKFIX, Some(problems)),
        _ => (CodeActionKind::REFACTOR_REWRITE, None),
    };
    match offer {
        Offer::Nothing => None,
        Offer::Greyed { .. } if !menu => None,
        Offer::Greyed { title, reason } => Some(CodeAction {
            title,
            kind: Some(CodeActionKind::REFACTOR_REWRITE),
            disabled: Some(CodeActionDisabled { reason }),
            ..CodeAction::default()
        }),
        Offer::Changes(changes) => Some(CodeAction {
            title: changes.title.clone(),
            kind: Some(kind),
            diagnostics,
            edit: Some(prepare_workspace_edit(
                &changes,
                files,
                Confirmation::AtOnce,
            )),
            ..CodeAction::default()
        }),
    }
}
