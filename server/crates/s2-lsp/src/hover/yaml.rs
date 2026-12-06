//! The cards of a project's YAML files: a model or a source table by its name, a
//! column under it, and a setting key. The places come from the locating `s2-lint`
//! has (where is this setting, this column, this model's entry); it has none that
//! says what is at a place, so each candidate is asked where it is and compared with
//! the cursor.

use s2_cards::{Card, find_setting};
use s2_graph::ColumnId;
use s2_lint::{locate_yaml_column, locate_yaml_setting};
use s2_project::{NodeKind, ProjectNode};
use s2_sourcemap::TextSpan;

use crate::analysis::Analysis;
use crate::hover::column::describe_column;
use crate::hover::table::describe_table;
use crate::hover::words::describe_setting;
use crate::hover::{HoverCard, HoverInput};
use crate::symbols::{find_column_line, find_source_line, source_name_of};

pub fn find_yaml_card(input: &HoverInput, project: &Analysis) -> Option<HoverCard> {
    let text = input.on_screen.text;
    let offset = input.on_screen.offset_of(input.position)?;
    dbt_yaml::from_str::<dbt_yaml::Value>(text).ok()?;
    let word = read_word_at(text, offset)?;
    let relative = project.relative_path(input.file)?;
    let line = input.position.line;
    let here = |span: Option<TextSpan>| {
        span.is_some_and(|span| span.start <= offset && offset <= span.end)
    };
    for node in project
        .project
        .snapshot
        .enabled_nodes()
        .filter(|node| node.yaml_path.as_deref() == Some(relative.as_path()))
    {
        let card = match node.kind {
            NodeKind::Source => find_in_source_table(project, node, text, line, word),
            _ => find_in_entry(project, node, text, word, &here),
        };
        if let Some(card) = card {
            return Some(HoverCard {
                card,
                from_analysis: false,
            });
        }
    }
    None
}

/// The entry of a model, seed or snapshot: its name, its settings, its columns.
fn find_in_entry(
    project: &Analysis,
    node: &ProjectNode,
    text: &str,
    word: &str,
    here: &dyn Fn(Option<TextSpan>) -> bool,
) -> Option<Card> {
    if word.eq_ignore_ascii_case(&node.name)
        && here(locate_yaml_setting(
            text,
            &node.name,
            "name",
            Some(&node.name),
        ))
    {
        return describe_table(project, &node.id)
            .map(|facts| Card::Table(Box::new(facts)));
    }
    if find_setting(word).is_some()
        && here(locate_yaml_setting(text, &node.name, word, None))
    {
        return describe_setting(Some(project), word, Some(&node.id))
            .map(Card::Setting);
    }
    if has_column(project, node, word)
        && here(locate_yaml_column(text, &node.name, word))
    {
        let column = ColumnId::new(&node.id, word);
        return Some(Card::Column(describe_column(project, &column)));
    }
    None
}

/// The entry of a source table: its name and the columns under it.
fn find_in_source_table(
    project: &Analysis,
    node: &ProjectNode,
    text: &str,
    line: u32,
    word: &str,
) -> Option<Card> {
    let source = source_name_of(node);
    if word.eq_ignore_ascii_case(&node.name)
        && find_source_line(text, &source, Some(&node.name)) == Some(line)
    {
        return describe_table(project, &node.id)
            .map(|facts| Card::Table(Box::new(facts)));
    }
    if has_column(project, node, word)
        && find_column_line(text, &source, &node.name, word) == Some(line)
    {
        let column = ColumnId::new(&node.id, word);
        return Some(Card::Column(describe_column(project, &column)));
    }
    None
}

/// A column the node returns, or the YAML declares.
fn has_column(project: &Analysis, node: &ProjectNode, name: &str) -> bool {
    let returned = project
        .find_lineage(&node.id)
        .is_some_and(|lineage| lineage.find_column(name).is_some());
    returned
        || node
            .declared_columns
            .iter()
            .any(|declared| declared.name.eq_ignore_ascii_case(name))
}

fn read_word_at(text: &str, offset: usize) -> Option<&str> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(offset, |(index, _)| index);
    let end = offset
        + text[offset..]
            .char_indices()
            .find(|(_, c)| !is_word(*c))
            .map_or(text.len() - offset, |(index, _)| index);
    let word = &text[start..end];
    (!word.is_empty()).then_some(word)
}
