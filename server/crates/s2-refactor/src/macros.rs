//! Where the macros of the project are defined and called.

use std::path::PathBuf;

use s2_draft::{BlockRole, TagKind, scan_jinja};
use s2_sql::TextSpan;

use crate::World;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MacroDefinition {
    pub file: PathBuf,
    pub name: String,
    /// The name in `{% macro name(`.
    pub at: TextSpan,
    /// From the opening tag to the end of `{% endmacro %}`.
    pub whole: TextSpan,
}

/// Every `{% macro %}` of the `.sql` files of the project.
pub(crate) fn find_macro_definitions(world: &World) -> Vec<MacroDefinition> {
    let mut found = Vec::new();
    for file in world.files.list_files() {
        if file.extension().is_none_or(|ext| ext != "sql") {
            continue;
        }
        let Some(text) = world.files.read_file(&file) else {
            continue;
        };
        if !text.contains("macro") {
            continue;
        }
        found.extend(find_definitions_in(&file, &text));
    }
    found
}

fn find_definitions_in(file: &std::path::Path, text: &str) -> Vec<MacroDefinition> {
    let scan = scan_jinja(text);
    let mut found = Vec::new();
    let mut open: Option<(String, TextSpan, usize)> = None;
    for tag in &scan.tags {
        if tag.kind != TagKind::Statement {
            continue;
        }
        match (tag.block_word.as_deref(), tag.block_role) {
            (Some("macro"), BlockRole::Opens) => {
                let inner = &text[tag.inner.start..tag.inner.end];
                let Some(after) = inner.trim_start().strip_prefix("macro") else {
                    continue;
                };
                let lead = inner.len() - after.len();
                let name_text = after.trim_start();
                let length = name_text
                    .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(name_text.len());
                if length == 0 {
                    continue;
                }
                let start = tag.inner.start + lead + (after.len() - name_text.len());
                let at = TextSpan::new(start, start + length);
                open = Some((name_text[..length].to_string(), at, tag.span.start));
            }
            (Some("endmacro"), _) => {
                if let Some((name, at, start)) = open.take() {
                    found.push(MacroDefinition {
                        file: file.to_path_buf(),
                        name,
                        at,
                        whole: TextSpan::new(start, tag.span.end),
                    });
                }
            }
            _ => {}
        }
    }
    found
}
