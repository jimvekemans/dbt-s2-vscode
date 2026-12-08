//! The models a rename reaches: where the new name begins, the models whose columns get
//! it, and the models that read them. Elsewhere in the project the old name is another
//! column.

use std::collections::BTreeSet;
use std::path::Path;

use s2_graph::ColumnId;
use s2_project::{NodeId, NodeKind, ProjectNode};
use s2_sql::TextSpan;

use crate::World;
use crate::column::display_node;
use crate::macros::find_macro_definitions;
use crate::names::find_words;
use crate::yaml::{YamlText, is_yaml_file};

pub(crate) struct Reach<'a> {
    world: &'a World<'a>,
    nodes: BTreeSet<NodeId>,
}

impl<'a> Reach<'a> {
    pub fn gather(
        world: &'a World<'a>,
        start: &NodeId,
        renamed: &BTreeSet<ColumnId>,
    ) -> Reach<'a> {
        let mut nodes = BTreeSet::from([start.clone()]);
        for column in renamed {
            nodes.insert(column.node.clone());
            nodes.extend(
                world
                    .project
                    .lineage
                    .children_of(&column.node)
                    .iter()
                    .cloned(),
            );
        }
        Reach { world, nodes }
    }

    /// Whether the place at `span` of `file`, whose text is `text`, belongs to a model
    /// that is reached: its own file or entry in YAML; for what belongs to no model (a
    /// macro, a test, an analysis), whether a reached model is named or calls it.
    pub fn contains_place(&self, file: &Path, text: &str, span: TextSpan) -> bool {
        if let Some(node) = self.world.find_node_of_file(file) {
            return self.nodes.contains(&node.id);
        }
        if is_yaml_file(file)
            && let Some(node) = self.find_entry_owner(text, span)
        {
            return self.nodes.contains(&node.id);
        }
        self.names_a_reached_node(text) || self.is_called_from_a_reached_node(file)
    }

    /// The model or source whose entry of the YAML text holds the place.
    fn find_entry_owner(&self, text: &str, span: TextSpan) -> Option<&'a ProjectNode> {
        let yaml = YamlText::new(text);
        let line = yaml.find_line_of(span.start)?;
        let nodes = self.world.project.snapshot.enabled_nodes();
        if let Some((section, name, _)) = yaml.find_entry_at(line) {
            let kind = match section.as_str() {
                "snapshots" => NodeKind::Snapshot,
                "seeds" => NodeKind::Seed,
                _ => NodeKind::Model,
            };
            return nodes
                .into_iter()
                .find(|node| node.kind == kind && node.name == name);
        }
        let (source, table, _) = yaml.find_table_entry_at(line)?;
        nodes
            .into_iter()
            .find(|node| display_node(node) == format!("{source}.{table}"))
    }

    fn names_a_reached_node(&self, text: &str) -> bool {
        self.nodes.iter().any(|id| {
            let node = self.world.project.snapshot.nodes.get(id);
            node.is_some_and(|node| !find_words(text, &node.name).is_empty())
        })
    }

    /// Whether a macro of the file is called in the text of a reached model.
    fn is_called_from_a_reached_node(&self, file: &Path) -> bool {
        let defined: Vec<String> = find_macro_definitions(self.world)
            .into_iter()
            .filter(|definition| definition.file == file)
            .map(|definition| definition.name)
            .collect();
        self.nodes
            .iter()
            .filter_map(|id| self.world.project.snapshot.nodes.get(id))
            .filter_map(|node| node.file_path.as_ref())
            .filter_map(|path| self.world.files.read_file(path))
            .any(|text| {
                defined
                    .iter()
                    .any(|name| text.contains(&format!("{name}(")))
            })
    }
}
