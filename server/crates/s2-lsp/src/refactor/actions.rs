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

use crate::protocol::command;
use crate::refactor::edits::{Confirmation, prepare_workspace_edit};
use crate::refactor::ports::{EditorFiles, offset_of_editor_position};
use crate::style::{StyleState, find_style_rule};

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

/// What the house style adds to the code actions of a model.
pub struct StyleAsk<'a> {
    pub state: &'a StyleState,
    pub connectivity: s2_refactor::Connectivity,
}

pub fn gather_refactor_actions(
    world: &World,
    files: &EditorFiles,
    relative: &Path,
    params: &CodeActionParams,
    styled: &StyleAsk,
) -> Vec<CodeActionOrCommand> {
    let Some(text) = files.read_file(relative) else {
        return Vec::new();
    };
    let Some(offset) = offset_of_editor_position(&text, params.range.start) else {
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
            actions.extend(prepare_style_actions(
                world, files, relative, params, &text, styled,
            ));
            actions.extend(crate::sources::prepare_add_source_actions(
                world,
                &text,
                &params.context.diagnostics,
            ));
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

/// *Refactor File* in the Refactor menu, and the fixes of the style findings under the
/// cursor: each proven, or greyed out in the Refactor menu with its reason.
fn prepare_style_actions(
    world: &World,
    files: &EditorFiles,
    relative: &Path,
    params: &CodeActionParams,
    text: &str,
    styled: &StyleAsk,
) -> Vec<CodeAction> {
    let menu = is_refactor_menu(params);
    let mut actions = Vec::new();
    if menu {
        actions.push(prepare_refactor_file_action(params));
    }
    let options = styled.state.options(styled.connectivity);
    for diagnostic in &params.context.diagnostics {
        let Some(rule) = find_style_rule(diagnostic) else {
            continue;
        };
        let Some(offset) = offset_of_editor_position(text, diagnostic.range.start)
        else {
            continue;
        };
        let request = s2_refactor::FixOfferRequest {
            world,
            file: relative,
            rule,
            offset,
            options,
        };
        for offered in s2_refactor::offer_style_fixes(&request) {
            // The one fix of a finding is what Ctrl+. applies; Explain comes after it.
            let preferred = offered.title.starts_with("Fix: ");
            let offer = match offered.plan {
                Ok(planned) => Offer::Changes(Box::new(planned.changes)),
                Err(refusal) => Offer::Greyed {
                    title: offered.title,
                    reason: refusal.describe(),
                },
            };
            let ask = match menu {
                true => Ask::Menu,
                false => Ask::Problem(vec![diagnostic.clone()]),
            };
            if let Some(mut action) = prepare_action(offer, files, ask) {
                action.is_preferred = preferred.then_some(true);
                actions.push(action);
            }
        }
    }
    actions
}

fn is_refactor_menu(params: &CodeActionParams) -> bool {
    params.context.only.as_ref().is_some_and(|only| {
        only.iter()
            .any(|kind| kind.as_str().starts_with(CodeActionKind::REFACTOR.as_str()))
    })
}

fn prepare_refactor_file_action(params: &CodeActionParams) -> CodeAction {
    let title = "Refactor File to the house style".to_string();
    CodeAction {
        title: title.clone(),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        command: Some(lsp_types::Command {
            title,
            command: command::REFACTOR_FILE.to_string(),
            arguments: Some(vec![serde_json::Value::String(
                params.text_document.uri.to_string(),
            )]),
        }),
        ..CodeAction::default()
    }
}
