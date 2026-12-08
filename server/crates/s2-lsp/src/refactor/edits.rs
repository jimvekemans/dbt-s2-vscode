//! A change as the editor takes it: one workspace edit, and the places it leaves to
//! the user.

use std::collections::HashMap;
use std::path::Path;

use lsp_types::{
    AnnotatedTextEdit, ChangeAnnotation, CreateFile, CreateFileOptions,
    DocumentChangeOperation, DocumentChanges, OneOf,
    OptionalVersionedTextDocumentIdentifier, Position, Range, RenameFile, ResourceOp,
    TextDocumentEdit, TextEdit, Uri, WorkspaceEdit,
};
use s2_refactor::{ChangeSet, Edit, ProjectFiles, Proof, describe_change_set};
use s2_sql::{SqlText, TextSpan};

use crate::protocol::{
    ChangePlace, ChangePlacesParams, PlannedEdit, PlannedRename, TextPosition,
    TextRange,
};
use crate::refactor::ports::{EditorFiles, editor_range_of};

/// Whether the editor applies the edit at once or shows it first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    AtOnce,
    Preview,
}

const ANNOTATION: &str = "dbt-s2-change";

/// The preview's group of the edits that write a `*` out: the report says why on each.
const WRITTEN_OUT_ANNOTATION: &str = "dbt-s2-written-out";

/// The edits of `changes`, in the text each file had when the change was planned:
/// text edits first, then new files, then renamed files.
pub fn prepare_workspace_edit(
    changes: &ChangeSet,
    files: &EditorFiles,
    confirmation: Confirmation,
) -> WorkspaceEdit {
    let annotation = match confirmation {
        Confirmation::AtOnce => None,
        Confirmation::Preview => Some(ANNOTATION.to_string()),
    };
    let star_annotation = annotation
        .as_ref()
        .map(|_| WRITTEN_OUT_ANNOTATION.to_string());
    let mut operations = Vec::new();
    for file in changes.gather_edited_files() {
        let Some(text) = files.read_file(file) else {
            continue;
        };
        let text = SqlText::new(&text);
        let edits = changes
            .edits
            .iter()
            .filter(|edit| &edit.file == file)
            .map(|edit| {
                let group = match edit.writes_star_out() {
                    true => &star_annotation,
                    false => &annotation,
                };
                annotate(prepare_text_edit(&text, edit.span, &edit.text), group)
            })
            .collect();
        let Some(uri) = parse_uri(&files.uri_of(file)) else {
            continue;
        };
        operations.push(DocumentChangeOperation::Edit(TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier {
                uri,
                version: files.version_of(file),
            },
            edits,
        }));
    }
    for new_file in &changes.new_files {
        let Some(uri) = parse_uri(&files.uri_of(&new_file.path)) else {
            continue;
        };
        operations.push(DocumentChangeOperation::Op(ResourceOp::Create(
            CreateFile {
                uri: uri.clone(),
                options: Some(CreateFileOptions {
                    overwrite: Some(false),
                    ignore_if_exists: Some(false),
                }),
                annotation_id: annotation.clone(),
            },
        )));
        let start = Position::new(0, 0);
        let insert = TextEdit {
            range: Range::new(start, start),
            new_text: new_file.text.clone(),
        };
        operations.push(DocumentChangeOperation::Edit(TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier {
                uri,
                version: None,
            },
            edits: vec![annotate(insert, &annotation)],
        }));
    }
    for rename in &changes.renamed_files {
        let (Some(old_uri), Some(new_uri)) = (
            parse_uri(&files.uri_of(&rename.from)),
            parse_uri(&files.uri_of(&rename.to)),
        ) else {
            continue;
        };
        operations.push(DocumentChangeOperation::Op(ResourceOp::Rename(
            RenameFile {
                old_uri,
                new_uri,
                options: None,
                annotation_id: annotation.clone(),
            },
        )));
    }
    let writes_star_out = changes.edits.iter().any(Edit::writes_star_out);
    let change_annotations = annotation.map(|id| {
        let mut annotations = HashMap::from([(
            id,
            ChangeAnnotation {
                label: changes.title.clone(),
                needs_confirmation: Some(true),
                description: Some(describe_counts(changes)),
            },
        )]);
        if let (true, Some(id)) = (writes_star_out, star_annotation) {
            annotations.insert(
                id,
                ChangeAnnotation {
                    label: "The * is written out".to_string(),
                    needs_confirmation: Some(true),
                    description: Some(
                        "its columns stand in its place, and the renamed one has its new name"
                            .to_string(),
                    ),
                },
            );
        }
        annotations
    });
    WorkspaceEdit {
        changes: None,
        document_changes: Some(DocumentChanges::Operations(operations)),
        change_annotations,
    }
}

fn prepare_text_edit(text: &SqlText, span: TextSpan, new_text: &str) -> TextEdit {
    TextEdit {
        range: to_lsp_range(editor_range_of(text, span)),
        new_text: new_text.to_string(),
    }
}

fn annotate(
    edit: TextEdit,
    annotation: &Option<String>,
) -> OneOf<TextEdit, AnnotatedTextEdit> {
    match annotation {
        Some(id) => OneOf::Right(AnnotatedTextEdit {
            text_edit: edit,
            annotation_id: id.clone(),
        }),
        None => OneOf::Left(edit),
    }
}

/// The counts of the report on one line; a change found by name says so.
fn describe_counts(changes: &ChangeSet) -> String {
    let report = describe_change_set(changes);
    let counts: Vec<&str> = report
        .lines()
        .skip(2)
        .take_while(|line| !line.is_empty())
        .map(str::trim)
        .collect();
    let proof = match &changes.proof {
        Proof::FoundByName { .. } => Some("found by name, not proven"),
        _ => None,
    };
    let mut parts: Vec<String> = counts.iter().map(|count| count.to_string()).collect();
    parts.extend(proof.map(str::to_string));
    parts.join(" · ")
}

/// What the change leaves to the user; `None` when it leaves nothing.
pub fn prepare_change_places(
    changes: &ChangeSet,
    files: &EditorFiles,
) -> Option<ChangePlacesParams> {
    if changes.by_hand.is_empty()
        && changes.look_at.is_empty()
        && changes.notes.is_empty()
    {
        return None;
    }
    let place = |file: &Path, span: TextSpan, line: u64, column: u64, reason: &str| {
        let text = files.read_file(file).unwrap_or_default();
        ChangePlace {
            uri: files.uri_of(file),
            range: editor_range_of(&SqlText::new(&text), span),
            place: format!("{}:{line}:{column}", file.display()),
            reason: reason.to_string(),
        }
    };
    let mut edits = Vec::new();
    for file in changes.gather_edited_files() {
        let text = SqlText::new(&files.read_file(file).unwrap_or_default());
        for edit in changes.edits.iter().filter(|edit| &edit.file == file) {
            edits.push(PlannedEdit {
                uri: files.uri_of(file),
                range: editor_range_of(&text, edit.span),
                new_text: edit.text.clone(),
            });
        }
    }
    Some(ChangePlacesParams {
        title: changes.title.clone(),
        edits,
        renamed_files: changes
            .renamed_files
            .iter()
            .map(|rename| PlannedRename {
                old_uri: files.uri_of(&rename.from),
                new_uri: files.uri_of(&rename.to),
            })
            .collect(),
        by_hand: changes
            .by_hand
            .iter()
            .map(|hand| {
                place(
                    &hand.file,
                    hand.span,
                    hand.at.line,
                    hand.at.column,
                    &hand.reason,
                )
            })
            .collect(),
        look_at: changes
            .look_at
            .iter()
            .map(|look| {
                place(
                    &look.file,
                    look.span,
                    look.at.line,
                    look.at.column,
                    look.reason.as_deref().unwrap_or(&look.text),
                )
            })
            .collect(),
        notes: changes.notes.clone(),
    })
}

pub(crate) fn to_lsp_range(range: TextRange) -> Range {
    let position = |at: TextPosition| Position::new(at.line, at.character);
    Range::new(position(range.start), position(range.end))
}

fn parse_uri(uri: &str) -> Option<Uri> {
    uri.parse::<Uri>().ok()
}
