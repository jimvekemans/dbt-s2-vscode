//! Where a place is written in the files the user edits: one function for
//! `dbt-s2 lint` and the editor. Files are read through the caller's function.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use s2_project::{ProjectNode, ProjectSnapshot, RenderVariant};
use s2_sourcemap::TemplateLocation;
use s2_sql::sqlparser::tokenizer::Span;
use s2_sql::{LineColumn, SqlText, TextSpan, locate_span};

use crate::Place;
use crate::yaml::{
    find_setting_value_end, locate_config_call_setting, locate_yaml_column,
    locate_yaml_setting,
};

/// Where a setting is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// In the model's `config()` or its YAML entry; every other place too.
    WithTheModel,
    /// Neither: in `dbt_project.yml` or another file. The place is the model's first
    /// line.
    Elsewhere,
}

/// A place in a file, 1-based, the column counted in characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePlace {
    /// Project-relative.
    pub file: PathBuf,
    pub start: LineColumn,
    /// Where what the place names ends.
    pub end: LineColumn,
    pub written: Written,
}

/// Reads a project-relative file; `None` when it cannot.
pub type ReadFile<'r> = Box<dyn Fn(&Path) -> Option<String> + 'r>;

/// Turns places into file positions, reading each file once.
pub struct Locator<'s> {
    snapshot: &'s ProjectSnapshot,
    read: ReadFile<'s>,
    files: RefCell<HashMap<PathBuf, Option<Rc<SqlText>>>>,
}

impl<'s> Locator<'s> {
    pub fn new(snapshot: &'s ProjectSnapshot, read: ReadFile<'s>) -> Locator<'s> {
        Locator {
            snapshot,
            read,
            files: RefCell::new(HashMap::new()),
        }
    }

    pub fn snapshot(&self) -> &'s ProjectSnapshot {
        self.snapshot
    }

    /// The text the positions are in.
    pub fn read(&self, file: &Path) -> Option<Rc<SqlText>> {
        self.files
            .borrow_mut()
            .entry(file.to_path_buf())
            .or_insert_with(|| {
                (self.read)(file).map(|text| Rc::new(SqlText::new(&text)))
            })
            .clone()
    }

    /// The template of a model; its YAML file when it has none.
    pub fn model_file(node: &ProjectNode) -> PathBuf {
        node.file_path
            .clone()
            .or_else(|| node.yaml_path.clone())
            .unwrap_or_else(|| PathBuf::from(&node.name))
    }

    pub fn locate(&self, node: &ProjectNode, place: &Place) -> FilePlace {
        let file = Self::model_file(node);
        match place {
            Place::Sql {
                variant,
                span,
                relation,
            } => self
                .locate_sql(node, *variant, *span, relation.as_deref())
                .unwrap_or_else(|| self.locate_first_line(&file)),
            Place::Setting { key, item } => {
                let item = item.as_deref();
                let in_template = || {
                    let template = self.read(&file)?;
                    let found =
                        locate_config_call_setting(template.as_str(), key, item)?;
                    let found = match item {
                        Some(_) => found,
                        None => extend_to_value(template.as_str(), found),
                    };
                    Some(prepare_place(&file, &template, found))
                };
                let in_yaml = || {
                    let yaml_path = node.yaml_path.as_ref()?;
                    let yaml = self.read(yaml_path)?;
                    let found =
                        locate_yaml_setting(yaml.as_str(), &node.name, key, item)?;
                    let found = match item {
                        Some(_) => found,
                        None => TextSpan::new(
                            found.start,
                            find_line_end(yaml.as_str(), found.start),
                        ),
                    };
                    Some(prepare_place(yaml_path, &yaml, found))
                };
                match in_template().or_else(in_yaml) {
                    Some(found) => found,
                    None => FilePlace {
                        written: Written::Elsewhere,
                        ..self.locate_first_line(&file)
                    },
                }
            }
            Place::DeclaredColumn { name } => {
                let in_yaml = node.yaml_path.as_ref().and_then(|yaml_path| {
                    let yaml = self.read(yaml_path)?;
                    let found = locate_yaml_column(yaml.as_str(), &node.name, name)?;
                    Some(prepare_place(yaml_path, &yaml, found))
                });
                let fallback = node.yaml_path.as_deref().unwrap_or(&file);
                in_yaml.unwrap_or_else(|| self.locate_first_line(fallback))
            }
            Place::Model => self.locate_first_line(&file),
        }
    }

    /// Line 1 as a whole.
    fn locate_first_line(&self, file: &Path) -> FilePlace {
        let start = LineColumn { line: 1, column: 1 };
        match self.read(file) {
            Some(text) => prepare_place(
                file,
                &text,
                TextSpan::new(0, find_line_end(text.as_str(), 0)),
            ),
            None => FilePlace {
                file: file.to_path_buf(),
                start,
                end: start,
                written: Written::WithTheModel,
            },
        }
    }

    /// Through the render's source map; inside a macro call, the call or the argument
    /// that names `relation`.
    fn locate_sql(
        &self,
        node: &ProjectNode,
        variant: RenderVariant,
        span: Span,
        relation: Option<&str>,
    ) -> Option<FilePlace> {
        let render = node.find_render(variant)?;
        let compiled_text = SqlText::new(&render.sql);
        let compiled = locate_span(&compiled_text, span)?;
        let file = Self::model_file(node);
        let template = self.read(&file);
        let (Some(map), Some(template)) = (&render.source_map, template) else {
            return Some(prepare_place(&file, &compiled_text, compiled));
        };
        let text = template.as_str();
        let start = TextSpan::new(compiled.start, compiled.start);
        let found = match map.locate_in_template(start) {
            TemplateLocation::Exact(at) => match find_enclosing_call(text, at.start) {
                Some(open) => {
                    let close = text[open..]
                        .find("}}")
                        .map_or(text.len(), |found| open + found + 2);
                    locate_in_call(text, TextSpan::new(open, close), relation)
                }
                None => {
                    let end = match map.locate_in_template(compiled) {
                        TemplateLocation::Exact(whole) => whole.end,
                        _ => find_line_end(text, at.start),
                    };
                    TextSpan::new(at.start, end.max(at.start))
                }
            },
            TemplateLocation::InsideMacroCall { call } => {
                locate_in_call(text, call, relation)
            }
            TemplateLocation::Injected => {
                return Some(self.locate_first_line(&file));
            }
        };
        Some(prepare_place(&file, &template, found))
    }
}

fn prepare_place(file: &Path, text: &SqlText, span: TextSpan) -> FilePlace {
    FilePlace {
        file: file.to_path_buf(),
        start: text.line_column(span.start),
        end: text.line_column(span.end),
        written: Written::WithTheModel,
    }
}

/// The `{{` of the macro call whose text holds `offset`: a finding in the SQL a
/// call renders sits on the call, also where it repeats an argument of the call.
fn find_enclosing_call(template: &str, offset: usize) -> Option<usize> {
    let before = template.get(..offset)?;
    let opened = before.rfind("{{")?;
    let closed_since = before[opened..].contains("}}");
    (!closed_since).then_some(opened)
}

/// The argument of the call that names `relation`; else the call up to the end of
/// its first line.
fn locate_in_call(template: &str, call: TextSpan, relation: Option<&str>) -> TextSpan {
    let call_text = template.get(call.start..call.end).unwrap_or_default();
    let argument = relation.and_then(|name| find_named_argument(call_text, name));
    match argument {
        Some(found) => TextSpan::new(call.start + found.start, call.start + found.end),
        None => TextSpan::new(
            call.start,
            call.end.min(find_line_end(template, call.start)),
        ),
    }
}

/// The inside of the one quoted string in `call` whose whole content is `name`.
pub fn find_named_argument(call: &str, name: &str) -> Option<TextSpan> {
    let mut found = Vec::new();
    let mut open: Option<(char, usize)> = None;
    for (offset, character) in call.char_indices() {
        match (open, character) {
            (Some((quote, start)), _) if character == quote => {
                if call[start..offset].eq_ignore_ascii_case(name) {
                    found.push(TextSpan::new(start, offset));
                }
                open = None;
            }
            (Some(_), _) => {}
            (None, '\'' | '"') => open = Some((character, offset + 1)),
            _ => {}
        }
    }
    match found.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// The offset of the end of the line `offset` is on, without a trailing `\r`.
fn find_line_end(text: &str, offset: usize) -> usize {
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |found| offset + found);
    match text[..end].ends_with('\r') {
        true => end - 1,
        false => end,
    }
}

/// From a `config()` key to the end of its value, on the key's line.
fn extend_to_value(template: &str, key: TextSpan) -> TextSpan {
    let end = find_setting_value_end(template, key.end)
        .unwrap_or(key.end)
        .min(find_line_end(template, key.start));
    TextSpan::new(key.start, end.max(key.end))
}
