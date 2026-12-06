//! The links of a card: a file opens at a line, a column where it is defined.

use std::path::Path;

use s2_cards::Linked;
use s2_graph::ColumnId;
use s2_project::{NodeId, NodeKind, ProjectNode};

use crate::analysis::Analysis;
use crate::protocol::{FileLocation, TextPosition, TextRange};
use crate::symbols::{display_path, find_source_line, source_name_of};

/// `uri#L<line>`, or `uri#L<line>,<character>` when the place is inside the line;
/// both counted from 1, as VS Code reads them.
pub fn write_place(location: &FileLocation) -> String {
    let start = location.range.start;
    match start.character {
        0 => format!("{}#L{}", location.uri, start.line + 1),
        character => {
            format!("{}#L{},{}", location.uri, start.line + 1, character + 1)
        }
    }
}

/// A file of the project, project-relative as the text, at a line (from 0).
pub fn link_file(analysis: &Analysis, relative: &Path, line: u32) -> Linked {
    let at = TextPosition { line, character: 0 };
    let place = FileLocation {
        uri: analysis.file_uri(relative),
        range: TextRange { start: at, end: at },
    };
    Linked::new(display_path(relative), write_place(&place))
}

/// The 0-based line of a source table's entry in its YAML; 0 for any other node.
fn find_entry_line(analysis: &Analysis, found: &ProjectNode, yaml: &Path) -> u32 {
    if found.kind != NodeKind::Source {
        return 0;
    }
    std::fs::read_to_string(analysis.root.join(yaml))
        .ok()
        .and_then(|text| {
            find_source_line(&text, &source_name_of(found), Some(&found.name))
        })
        .unwrap_or(0)
}

/// A model, seed or snapshot by its file, a source by its entry in the YAML.
pub fn link_node(analysis: &Analysis, node: &NodeId) -> Linked {
    let text = analysis.display_node(node);
    let Some(found) = analysis.find_project_node(node) else {
        return Linked::plain(text);
    };
    let file = match found.kind {
        NodeKind::Source => found.yaml_path.as_ref(),
        _ => found.file_path.as_ref(),
    };
    match file {
        Some(file) => {
            let line = find_entry_line(analysis, found, file);
            let linked = link_file(analysis, file, line);
            Linked {
                text,
                target: linked.target,
            }
        }
        None => Linked::plain(text),
    }
}

/// The file that is the node: its SQL, a source's YAML; as the text its path.
pub fn link_definition(analysis: &Analysis, node: &NodeId) -> Option<Linked> {
    let found = analysis.find_project_node(node)?;
    let file = match found.kind {
        NodeKind::Source => found.yaml_path.as_ref()?,
        _ => found.file_path.as_ref()?,
    };
    Some(link_file(
        analysis,
        file,
        find_entry_line(analysis, found, file),
    ))
}

/// `model.column`, opening on the column's name where it is written.
pub fn link_column(analysis: &Analysis, column: &ColumnId) -> Linked {
    let text = analysis.display_column(column);
    match analysis.column_name_location(column) {
        Some(location) => Linked::new(text, write_place(&location)),
        None => Linked::plain(text),
    }
}

/// The YAML file that declares a node's columns, at the node's entry.
pub fn link_declaration(analysis: &Analysis, node: &NodeId) -> Option<Linked> {
    let found = analysis.find_project_node(node)?;
    let yaml = found.yaml_path.as_ref()?;
    Some(link_file(
        analysis,
        yaml,
        find_entry_line(analysis, found, yaml),
    ))
}
