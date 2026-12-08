//! A list as the editor reads it: each item complete when it is shown, except its
//! card, which `completionItem/resolve` adds.

use lsp_types::{
    Command, CompletionItem, CompletionItemKind, CompletionItemLabelDetails,
    CompletionTextEdit, InsertTextFormat, Position, Range, TextEdit,
};
use s2_complete::{Candidate, CandidateKind, InsertFormat, NextList, Subject};
use s2_lineage::InputOrigin;
use s2_sourcemap::TextSpan;
use s2_sql::SqlText;
use serde_json::{Value, json};

/// What the editor shows of a candidate; `replaces` is in the text on screen.
pub fn prepare_item(
    candidate: &Candidate,
    replaces: TextSpan,
    text: &SqlText,
    uri: &str,
) -> CompletionItem {
    let start = text.utf16_position(replaces.start);
    let end = text.utf16_position(replaces.end);
    let range = Range::new(
        Position::new(start.line, start.character),
        Position::new(end.line, end.character),
    );
    CompletionItem {
        label: candidate.label.clone(),
        label_details: (!candidate.grey.is_empty()).then(|| {
            CompletionItemLabelDetails {
                detail: None,
                description: Some(candidate.grey.clone()),
            }
        }),
        kind: Some(find_item_kind(candidate.kind)),
        sort_text: Some(format!("{:06}", candidate.rank)),
        filter_text: Some(candidate.filter.clone()),
        insert_text_format: Some(match candidate.format {
            InsertFormat::Snippet => InsertTextFormat::SNIPPET,
            InsertFormat::Text => InsertTextFormat::PLAIN_TEXT,
        }),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
            range,
            new_text: candidate.insert.clone(),
        })),
        command: (candidate.next == NextList::Opens).then(|| Command {
            title: "Suggest".to_string(),
            command: "editor.action.triggerSuggest".to_string(),
            arguments: None,
        }),
        data: write_subject(&candidate.subject)
            .map(|subject| json!({"uri": uri, "subject": subject})),
        ..CompletionItem::default()
    }
}

fn find_item_kind(kind: CandidateKind) -> CompletionItemKind {
    match kind {
        CandidateKind::Cte => CompletionItemKind::MODULE,
        CandidateKind::Model | CandidateKind::Source | CandidateKind::Table => {
            CompletionItemKind::CLASS
        }
        CandidateKind::Input => CompletionItemKind::STRUCT,
        CandidateKind::Column => CompletionItemKind::FIELD,
        CandidateKind::Suggestion => CompletionItemKind::SNIPPET,
        CandidateKind::Function => CompletionItemKind::FUNCTION,
        CandidateKind::Macro => CompletionItemKind::METHOD,
        CandidateKind::Keyword | CandidateKind::JinjaTag => CompletionItemKind::KEYWORD,
        CandidateKind::Setting => CompletionItemKind::PROPERTY,
        CandidateKind::Value => CompletionItemKind::ENUM_MEMBER,
        CandidateKind::Variable | CandidateKind::Declared => {
            CompletionItemKind::VARIABLE
        }
    }
}

/// What the card of an item is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardOf {
    Model(String),
    Source {
        source: String,
        table: String,
    },
    Cte(String),
    /// A column of a relation, by the relation as `database.table`.
    RelationColumn {
        database: String,
        table: String,
        column: String,
    },
    CteColumn {
        cte: String,
        column: String,
    },
    ModelColumn {
        model: String,
        column: String,
    },
    Function(String),
    Macro(String),
    DbtName(String),
    Setting(String),
    Variable(String),
    /// A name of the procedure or function being written, seen from an offset.
    Declared {
        name: String,
        at: usize,
    },
}

/// `None` for what has no card: a keyword, a tag, a written suggestion.
fn write_subject(subject: &Subject) -> Option<Value> {
    Some(match subject {
        Subject::Model { name } => json!({"model": name}),
        Subject::Source { source, table } => {
            json!({"source": source, "table": table})
        }
        Subject::Cte { name, .. } => json!({"cte": name}),
        Subject::Column {
            origin: InputOrigin::Relation(key),
            column,
            ..
        } => {
            json!({"database": key.database, "table": key.table, "column": column.name})
        }
        Subject::Column {
            origin: InputOrigin::Cte(cte),
            column,
            ..
        } => json!({"cte": cte, "column": column.name}),
        Subject::ModelColumn { model, column } => {
            json!({"model": model, "column": column})
        }
        Subject::Function { name } => json!({"function": name}),
        Subject::Macro { name } => json!({"macro": name}),
        Subject::DbtName { name } => json!({"dbt": name}),
        Subject::Setting { key } => json!({"setting": key}),
        Subject::Variable { name } => json!({"variable": name}),
        Subject::Declared { name, at } => json!({"declared": name, "at": at}),
        _ => return None,
    })
}

pub fn read_subject(data: &Value) -> Option<(String, CardOf)> {
    let uri = data["uri"].as_str()?.to_string();
    let subject = &data["subject"];
    let text = |key: &str| subject[key].as_str().map(str::to_string);
    let card = match () {
        _ if subject.get("database").is_some() => CardOf::RelationColumn {
            database: text("database")?,
            table: text("table")?,
            column: text("column")?,
        },
        _ if subject.get("cte").is_some() && subject.get("column").is_some() => {
            CardOf::CteColumn {
                cte: text("cte")?,
                column: text("column")?,
            }
        }
        _ if subject.get("model").is_some() && subject.get("column").is_some() => {
            CardOf::ModelColumn {
                model: text("model")?,
                column: text("column")?,
            }
        }
        _ if subject.get("model").is_some() => CardOf::Model(text("model")?),
        _ if subject.get("source").is_some() => CardOf::Source {
            source: text("source")?,
            table: text("table")?,
        },
        _ if subject.get("cte").is_some() => CardOf::Cte(text("cte")?),
        _ if subject.get("function").is_some() => CardOf::Function(text("function")?),
        _ if subject.get("macro").is_some() => CardOf::Macro(text("macro")?),
        _ if subject.get("dbt").is_some() => CardOf::DbtName(text("dbt")?),
        _ if subject.get("setting").is_some() => CardOf::Setting(text("setting")?),
        _ if subject.get("variable").is_some() => CardOf::Variable(text("variable")?),
        _ if subject.get("declared").is_some() => CardOf::Declared {
            name: text("declared")?,
            at: subject["at"].as_u64()? as usize,
        },
        _ => return None,
    };
    Some((uri, card))
}
