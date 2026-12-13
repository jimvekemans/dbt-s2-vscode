//! The edit that writes what a person typed: only what differs from what the file says,
//! spliced into the file's own lines.

use std::ops::Range;
use std::path::Path;

use s2_graph::NodeColumn;
use s2_project::{NodeId, ProjectNode};
use s2_sql::TextSpan;

use crate::World;
use crate::changes::{ChangeSet, Proof};
use crate::describe::read::{
    find_new_home, find_obstacle, find_rendered_description, read_description_at,
};
use crate::describe::{
    DescribeRefusal, Descriptions, EntryInFile, MOST_COLUMNS_PER_SAVE,
    MOST_DESCRIPTION_BYTES, find_documentable,
};
use crate::names::same_column;
use crate::refusal::Refusal;
use crate::sources::is_one_plain_line;
use crate::splice::{self, FileLines, Splice, has_overlap};
use crate::yaml::{
    BlockAllowed, ColumnEntry, DescriptionForm, ScalarStyle, ValueSpan, YamlText,
    find_column_entry, find_description_form, indent_lines, write_description_key,
};
use crate::yaml_columns::{
    ColumnToWrite, ColumnsPlace, NewEntry, find_entry_file, find_entry_in,
    find_entry_style, place_columns, plan_new_entry,
};

/// What a plan writes: the change, and how many descriptions it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescribePlan {
    pub changes: ChangeSet,
    pub written: usize,
}

/// The edit that makes the properties file say what was typed, and nothing else: no edit
/// when it says it already.
pub fn plan_describe(
    world: &World,
    model: &NodeId,
    wanted: &Descriptions,
) -> Result<ChangeSet, Refusal> {
    plan_descriptions(world, model, wanted).map(|plan| plan.changes)
}

/// `plan_describe`, with the number of descriptions it writes.
pub fn plan_descriptions(
    world: &World,
    model: &NodeId,
    wanted: &Descriptions,
) -> Result<DescribePlan, Refusal> {
    let node = find_documentable(world, model)?;
    refuse_odd_request(node, wanted)?;
    let plan = Plan {
        world: *world,
        node,
        wanted,
        returned: find_returned_columns(world, node),
    };
    Ok(plan.plan()?)
}

/// A request is input: its sizes, its names and its characters are checked here, whatever
/// the editor checked.
fn refuse_odd_request(
    node: &ProjectNode,
    wanted: &Descriptions,
) -> Result<(), DescribeRefusal> {
    refuse_odd_columns(wanted)?;
    let model = wanted
        .model
        .iter()
        .map(|text| (node.name.as_str(), text.as_str()));
    let columns = wanted
        .columns
        .iter()
        .map(|column| (column.name.as_str(), column.description.as_str()));
    model
        .chain(columns)
        .try_for_each(|(what, text)| refuse_odd_text(what, text))
}

fn refuse_odd_columns(wanted: &Descriptions) -> Result<(), DescribeRefusal> {
    if wanted.columns.len() > MOST_COLUMNS_PER_SAVE {
        return Err(DescribeRefusal::TooManyColumns {
            count: wanted.columns.len(),
        });
    }
    for (index, column) in wanted.columns.iter().enumerate() {
        if !is_one_plain_line(&column.name) {
            return Err(DescribeRefusal::NotOnePlainLine {
                name: column.name.clone(),
            });
        }
        let twice = wanted.columns[..index]
            .iter()
            .find(|earlier| same_column(&earlier.name, &column.name));
        if let Some(earlier) = twice {
            return Err(DescribeRefusal::ColumnNamedTwice {
                column: earlier.name.clone(),
            });
        }
    }
    Ok(())
}

fn refuse_odd_text(what: &str, text: &str) -> Result<(), DescribeRefusal> {
    if text.len() > MOST_DESCRIPTION_BYTES {
        return Err(DescribeRefusal::TooLong {
            what: what.to_string(),
            bytes: text.len(),
        });
    }
    let is_odd =
        |character: char| character.is_control() && !matches!(character, '\n' | '\t');
    match text.contains(is_odd) {
        true => Err(DescribeRefusal::ControlCharacter {
            what: what.to_string(),
        }),
        false => Ok(()),
    }
}

/// What the model returns, in its order, as the text on screen has it.
fn find_returned_columns<'w>(
    world: &World<'w>,
    node: &ProjectNode,
) -> Vec<&'w NodeColumn> {
    let lineage = match world.open {
        Some(open) if open.node.id == node.id => Some(open.lineage),
        _ => world.project.lineage.find_node(&node.id),
    };
    lineage
        .map(|lineage| lineage.columns.iter().collect())
        .unwrap_or_default()
}

/// What a person typed about a model, and what the model returns.
struct Plan<'w, 'a> {
    world: World<'w>,
    node: &'w ProjectNode,
    wanted: &'a Descriptions,
    returned: Vec<&'w NodeColumn>,
}

/// The thing a description is of, for a sentence.
#[derive(Clone, Copy)]
enum Subject<'n> {
    Model(&'n str),
    Column(&'n str),
}

impl Subject<'_> {
    fn name(self) -> String {
        match self {
            Subject::Model(name) | Subject::Column(name) => name.to_string(),
        }
    }
}

/// A description that is to say `text`.
struct Typed<'a> {
    /// The lines of the entry or the column that has it.
    lines: &'a Range<usize>,
    subject: Subject<'a>,
    text: &'a str,
    /// What dbt renders the description to, for one written with Jinja.
    rendered: Option<&'a str>,
}

/// The entry being written in, and the splices made in it so far.
struct Writing<'e> {
    entry: &'e EntryInFile<'e>,
    splices: Vec<Splice>,
    written: usize,
}

impl Writing<'_> {
    fn push(&mut self, splice: Splice, descriptions: usize) {
        self.splices.push(splice);
        self.written += descriptions;
    }
}

impl<'w> Plan<'w, '_> {
    fn plan(&self) -> Result<DescribePlan, DescribeRefusal> {
        let found = find_entry_file(&self.world, self.node).and_then(|(path, text)| {
            let lines = find_entry_in(&YamlText::new(&text), self.node)?;
            Some((path, text, lines))
        });
        let Some((path, text, lines)) = found else {
            return self.plan_new_entry();
        };
        let yaml = YamlText::new(&text);
        let entry = EntryInFile {
            path: &path,
            file: FileLines::new(&yaml, &text),
            lines,
        };
        self.plan_in_entry(&entry)
    }

    fn find_returned(&self, name: &str) -> Option<&'w NodeColumn> {
        self.returned
            .iter()
            .copied()
            .find(|column| same_column(&column.name, name))
    }

    fn refuse_unknown(&self, column: &str) -> DescribeRefusal {
        DescribeRefusal::UnknownColumn {
            model: self.node.name.clone(),
            column: column.to_string(),
        }
    }

    fn plan_in_entry(
        &self,
        entry: &EntryInFile,
    ) -> Result<DescribePlan, DescribeRefusal> {
        if let Some(obstacle) = find_obstacle(&self.world, self.node, entry) {
            return Err(obstacle);
        }
        let listed = entry.file.yaml.find_columns(entry.lines.clone());
        let mut writing = Writing {
            entry,
            splices: Vec::new(),
            written: 0,
        };
        self.plan_model_description(&mut writing)?;
        self.plan_listed_columns(&mut writing, &listed)?;
        self.plan_added_columns(&mut writing, &listed)?;
        if has_overlap(&writing.splices) {
            return Err(DescribeRefusal::CannotPlace {
                file: entry.path.to_path_buf(),
            });
        }
        let title = find_title(self.node, entry.path);
        let mut changes = ChangeSet::new(title, Proof::NothingRead);
        changes.edits =
            splice::prepare_edits(entry.path, entry.file.text, writing.splices);
        Ok(DescribePlan {
            changes,
            written: writing.written,
        })
    }

    fn plan_model_description(
        &self,
        writing: &mut Writing,
    ) -> Result<(), DescribeRefusal> {
        let Some(text) = &self.wanted.model else {
            return Ok(());
        };
        let typed = Typed {
            lines: &writing.entry.lines,
            subject: Subject::Model(&self.node.name),
            text,
            rendered: None,
        };
        if let Some(splice) = self.plan_one(writing, &typed)? {
            writing.push(splice, 1);
        }
        Ok(())
    }

    /// The columns the entry lists are changed in place; one it does not list must be one
    /// the model returns.
    fn plan_listed_columns(
        &self,
        writing: &mut Writing,
        listed: &[ColumnEntry],
    ) -> Result<(), DescribeRefusal> {
        for column in &self.wanted.columns {
            let Some(known) = find_column_entry(listed, &column.name) else {
                match self.find_returned(&column.name) {
                    Some(_) => continue,
                    None => return Err(self.refuse_unknown(&column.name)),
                }
            };
            let typed = Typed {
                lines: &known.lines,
                subject: Subject::Column(&known.name),
                text: &column.description,
                rendered: find_rendered_description(self.node, &known.name),
            };
            if let Some(splice) = self.plan_one(writing, &typed)? {
                writing.push(splice, 1);
            }
        }
        Ok(())
    }

    /// The columns the model returns and the entry does not list, that have a description,
    /// in the order the model returns them.
    fn plan_added_columns(
        &self,
        writing: &mut Writing,
        listed: &[ColumnEntry],
    ) -> Result<(), DescribeRefusal> {
        let added = self.find_columns_to_add(listed);
        if added.is_empty() {
            return Ok(());
        }
        let entry = writing.entry;
        let style = find_entry_style(self.node);
        let place = ColumnsPlace {
            file: &entry.file,
            entry: &entry.lines,
            listed,
            style: &style,
        };
        let placed = place_columns(&place, &added).map_err(|_| {
            DescribeRefusal::ColumnsInBrackets {
                file: entry.path.to_path_buf(),
                model: self.node.name.clone(),
            }
        })?;
        writing.push(placed, added.len());
        Ok(())
    }

    fn find_columns_to_add(&self, listed: &[ColumnEntry]) -> Vec<ColumnToWrite<'_>> {
        self.returned
            .iter()
            .filter(|column| find_column_entry(listed, &column.name).is_none())
            .filter_map(|column| {
                let typed = self
                    .wanted
                    .columns
                    .iter()
                    .find(|typed| same_column(&typed.name, &column.name))?;
                (!typed.description.is_empty()).then_some(ColumnToWrite {
                    name: &column.name,
                    data_type: column.data_type.as_deref(),
                    description: Some(&typed.description),
                })
            })
            .collect()
    }

    /// The splice that makes the description say what was typed; `None` when it does.
    fn plan_one(
        &self,
        writing: &Writing,
        typed: &Typed,
    ) -> Result<Option<Splice>, DescribeRefusal> {
        let yaml = writing.entry.file.yaml;
        let (current, at) = read_description_at(yaml, typed.lines, typed.rendered);
        if current.text == typed.text {
            return Ok(None);
        }
        if current.read_only {
            return Err(DescribeRefusal::ReadOnly {
                what: typed.subject.name(),
                file: writing.entry.path.to_path_buf(),
            });
        }
        Ok(Some(match at.and_then(|at| at.value) {
            Some(value) => replace_value(yaml, &value, typed.text),
            None => insert_description(&writing.entry.file, typed),
        }))
    }

    /// A model without an entry: one is written, listing every column the model returns.
    fn plan_new_entry(&self) -> Result<DescribePlan, DescribeRefusal> {
        let wanted = self.wanted;
        let unknown = wanted
            .columns
            .iter()
            .find(|column| self.find_returned(&column.name).is_none());
        if let Some(unknown) = unknown {
            return Err(self.refuse_unknown(&unknown.name));
        }
        let home = find_new_home(&self.world, self.node);
        if let Some(obstacle) = home.obstacle {
            return Err(obstacle);
        }
        let model_text = wanted.model.as_deref().unwrap_or_default();
        let typed = wanted
            .columns
            .iter()
            .filter(|column| !column.description.is_empty())
            .count();
        let written = typed + usize::from(!model_text.is_empty());
        if written == 0 {
            let title = find_title(self.node, &home.path);
            let changes = ChangeSet::new(title, Proof::NothingRead);
            return Ok(DescribePlan {
                changes,
                written: 0,
            });
        }
        let entry = NewEntry {
            description: model_text,
            columns: self.find_columns_of_new_entry(),
        };
        let changes =
            plan_new_entry(&self.world, self.node, &entry).map_err(|brackets| {
                DescribeRefusal::ListInBrackets {
                    file: brackets.file,
                    section: brackets.section,
                    model: self.node.name.clone(),
                }
            })?;
        Ok(DescribePlan { changes, written })
    }

    fn find_columns_of_new_entry(&self) -> Vec<ColumnToWrite<'_>> {
        self.returned
            .iter()
            .map(|column| {
                let typed = self
                    .wanted
                    .columns
                    .iter()
                    .find(|typed| same_column(&typed.name, &column.name));
                ColumnToWrite {
                    name: &column.name,
                    data_type: column.data_type.as_deref(),
                    description: typed
                        .map(|typed| typed.description.as_str())
                        .filter(|text| !text.is_empty()),
                }
            })
            .collect()
    }
}

/// `Describe orders in orders.yml`.
fn find_title(node: &ProjectNode, path: &Path) -> String {
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    format!("Describe {} in {file}", node.name)
}

/// The value written in the place of the one the file has: in the style that reads back as
/// the text, with the comment that stood beside the old one kept.
fn replace_value(yaml: &YamlText, value: &ValueSpan, text: &str) -> Splice {
    let allowed = match value.starts_below {
        true => BlockAllowed::No,
        false => BlockAllowed::Yes,
    };
    match find_description_form(text, allowed) {
        DescriptionForm::Line(line) => replace_by_line(yaml, value, &line),
        DescriptionForm::Block(lines) => replace_by_block(yaml, value, &lines),
    }
}

/// ` # note`: a comment kept where the new value's first line ends.
fn find_comment_after(yaml: &YamlText, value: &ValueSpan) -> String {
    let comment = value.comment.map(|span| yaml.slice(span));
    comment.map_or_else(String::new, |text| format!(" {text}"))
}

/// A value of nothing is written after its colon with a space; any other replaces what
/// stands there.
fn find_lead(value: &ValueSpan) -> &'static str {
    match value.style {
        ScalarStyle::Empty => " ",
        _ => "",
    }
}

fn replace_by_line(yaml: &YamlText, value: &ValueSpan, line: &str) -> Splice {
    // A comment after a value that is not a block stays where it is; one in a block's
    // header is part of what is replaced.
    let kept = match value.style.is_block() {
        true => find_comment_after(yaml, value),
        false => String::new(),
    };
    Splice {
        span: value.span,
        text: format!("{}{line}{kept}", find_lead(value)),
    }
}

fn replace_by_block(yaml: &YamlText, value: &ValueSpan, lines: &[String]) -> Splice {
    // A comment after a value that is not a block would stand inside the block's text:
    // it moves to the header, and the span reaches to its end.
    let end = match (value.style.is_block(), value.comment) {
        (false, Some(comment)) => comment.end,
        _ => value.span.end,
    };
    let content = indent_lines(lines, value.key_indent + 2);
    Splice {
        span: TextSpan::new(value.span.start, end),
        text: format!(
            "{}|-{}\n{content}",
            find_lead(value),
            find_comment_after(yaml, value)
        ),
    }
}

/// A `description:` key after the `- name:` line, at the indent of the keys.
fn insert_description(file: &FileLines, typed: &Typed) -> Splice {
    let indent = file.yaml.find_key_indent(typed.lines);
    file.insert_before(
        typed.lines.start + 1,
        write_description_key(indent, typed.text),
    )
}
