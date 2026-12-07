//! The card beside an item of the list: the card of its hover, built by the same
//! functions from what the item is.

use std::path::Path;

use s2_cards::Card;
use s2_graph::ColumnId;
use s2_lineage::{BaseColumn, SymbolKind};
use s2_project::{NodeId, NodeKind};
use s2_sourcemap::TextSpan;

use crate::analysis::{Analysis, LocatedTarget};
use crate::completion::CardOf;
use crate::hover::{
    ItemView, ProjectVars, describe_column, describe_cte, describe_function,
    describe_item, describe_macro, describe_setting, describe_star_column,
    describe_table, describe_variable,
};
use crate::names::gather_cte_names;
use crate::navigate::name_of_item;
use crate::reading::ModelView;

pub struct CardContext<'a> {
    pub project: Option<&'a Analysis>,
    /// The file the list was asked in, when the project read it.
    pub model: Option<&'a ModelView<'a>>,
    pub root: &'a Path,
    pub vars: Option<&'a str>,
}

/// `None` where the thing has no card, or the project does not know it any more.
pub fn describe_card(of: &CardOf, context: &CardContext) -> Option<Card> {
    let project = context.project;
    let table = |node: &NodeId| {
        let facts = describe_table(project?, node)?;
        Some(Card::Table(Box::new(facts)))
    };
    match of {
        CardOf::Model(name) => table(&find_model(project?, name)?),
        CardOf::Source {
            source,
            table: name,
        } => table(&project?.find_source(source, name)?),
        CardOf::Cte(name) => {
            let (view, definition) = find_cte(context, name)?;
            describe_cte(&view, definition).map(Card::Cte)
        }
        CardOf::RelationColumn {
            database,
            table,
            column,
        } => {
            let project = project?;
            let node = project
                .project
                .lineage
                .resolve_column(&BaseColumn {
                    relation: s2_catalog::RelationKey::new(database, table),
                    column: String::new(),
                })
                .node;
            project.find_project_node(&node)?;
            let facts = describe_column(project, &ColumnId::new(&node, column));
            Some(Card::Column(facts))
        }
        CardOf::CteColumn { cte, column } => {
            let (view, definition) = find_cte(context, cte)?;
            let body = view.render.find_cte_body(definition)?;
            let written = view.render.items.iter().copied().find(|item| {
                body.contains(*item)
                    && name_of_item(view.render, *item).eq_ignore_ascii_case(column)
            });
            if let Some(item) = written {
                return Some(Card::Column(describe_item(&view, item, None)));
            }
            // A star passes it on: the card of a line that reads it.
            let read = view.render.symbols.iter().find(|symbol| {
                symbol.kind == SymbolKind::Column
                    && symbol.name.eq_ignore_ascii_case(column)
                    && matches!(
                        symbol.targets.first(),
                        Some(LocatedTarget::Definition(star))
                            if view.render.is_star(*star) && body.contains(*star)
                    )
            })?;
            Some(Card::Column(describe_star_column(&view, read)))
        }
        CardOf::ModelColumn { model, column } => {
            let project = project?;
            let node = find_model(project, model)?;
            Some(Card::Column(describe_column(
                project,
                &ColumnId::new(&node, column),
            )))
        }
        CardOf::Function(name) => describe_function(name, None).map(Card::Function),
        CardOf::Macro(name) | CardOf::DbtName(name) => {
            describe_macro(project, name, None).map(Card::Macro)
        }
        CardOf::Setting(key) => {
            let node = context.model.map(|view| &view.file.node);
            describe_setting(project, key, node).map(Card::Setting)
        }
        CardOf::Variable(name) => {
            let vars = ProjectVars {
                root: context.root,
                given: context.vars,
                project_name: project.map_or("", |project| {
                    project.project.snapshot.project_name.as_str()
                }),
            };
            Some(Card::Variable(describe_variable(&vars, name, None)))
        }
        CardOf::Declared { .. } => None,
    }
}

fn find_model(project: &Analysis, name: &str) -> Option<NodeId> {
    project
        .project
        .snapshot
        .enabled_nodes()
        .find(|node| node.kind != NodeKind::Source && node.name == name)
        .map(|node| node.id.clone())
}

/// The CTE of the file's analysed text with this name, and where it is defined.
fn find_cte<'a>(
    context: &'a CardContext,
    name: &str,
) -> Option<(ItemView<'a>, TextSpan)> {
    let view = context.model?;
    let render = view.render()?;
    let definition = gather_cte_names(render)
        .into_iter()
        .find(|at| render.compiled.slice(*at).eq_ignore_ascii_case(name))?;
    Some((ItemView::new(view.analysis, view.file, render), definition))
}
