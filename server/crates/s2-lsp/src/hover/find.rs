//! What is under the cursor. What the text alone says comes first, so that it answers
//! while a person types; what needs the analysis of the file comes second.

use s2_catalog::RelationKey;
use s2_draft::{CallArgument, CalledName, JinjaTag, TagKind, scan_jinja};
use s2_functions::find_function;
use s2_graph::ColumnId;
use s2_lineage::{BaseColumn, Block, BlockOutput, SymbolKind};
use s2_outline::{TokenKind, blank_jinja, find_sign_at, gather_call_colours};
use s2_project::{NodeId, NodeKind};
use s2_sourcemap::TextSpan;
use s2_sql::locate_span;

use crate::analysis::{
    Analysis, CompiledHit, LocatedSymbol, LocatedTarget, RenderIndex,
};
use crate::names::gather_names;
use crate::navigate::split_alias;
use crate::reading::ModelView;
use s2_outline::{NameKind, NameRole};

/// What the text alone says is under the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextSubject {
    Function {
        name: String,
        /// The name, in the text.
        at: TextSpan,
    },
    Type {
        written: String,
    },
    Sign {
        written: String,
    },
    Macro {
        name: String,
        /// The `{{ }}` or `{% %}` it is called in.
        tag: TextSpan,
    },
    Variable {
        name: String,
        default: Option<String>,
    },
    EnvVar {
        name: String,
        default: Option<String>,
    },
    Setting {
        key: String,
    },
    Table(NodeId),
}

pub fn find_text_subject(
    text: &str,
    offset: usize,
    project: Option<&Analysis>,
    reads_tables_by_name: bool,
) -> Option<TextSubject> {
    let scan = scan_jinja(text);
    let tag = scan
        .tags
        .iter()
        .find(|tag| tag.span.start <= offset && offset <= tag.span.end);
    if let Some(tag) = tag {
        return find_in_tag(text, tag, offset, project);
    }
    let blank = blank_jinja(text);
    let colours = gather_call_colours(&blank, &|_| false);
    let colour = colours
        .iter()
        .find(|colour| colour.at.start <= offset && offset <= colour.at.end);
    if let Some(colour) = colour {
        let word = &blank[colour.at.start..colour.at.end];
        return match colour.kind {
            TokenKind::Function => {
                find_function(word)?;
                Some(TextSubject::Function {
                    name: word.to_lowercase(),
                    at: colour.at,
                })
            }
            _ => Some(TextSubject::Type {
                written: read_type_as_written(&blank, colour.at),
            }),
        };
    }
    if let Some(sign) = find_sign_at(&blank, offset) {
        return Some(TextSubject::Sign {
            written: blank[sign.start..sign.end].to_string(),
        });
    }
    if reads_tables_by_name {
        return find_table_by_name(&blank, offset, project?);
    }
    None
}

/// `decimal` and the `(18,2)` that follows it.
fn read_type_as_written(text: &str, word: TextSpan) -> String {
    let rest = &text[word.end..];
    let after_space = rest.trim_start_matches([' ', '\t']);
    if !after_space.starts_with('(') {
        return text[word.start..word.end].to_string();
    }
    let close = after_space.find(')').map_or(after_space.len(), |at| at + 1);
    let end = word.end + (rest.len() - after_space.len()) + close;
    text[word.start..end].to_string()
}

/// `analytics.sat_order` after `from` or `join`, as scratch SQL names its tables.
fn find_table_by_name(
    text: &str,
    offset: usize,
    project: &Analysis,
) -> Option<TextSubject> {
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$' || c == '`';
    let before = &text[..offset];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_name(*c) || *c == '.')
        .last()
        .map_or(offset, |(index, _)| index);
    let end = offset
        + text[offset..]
            .char_indices()
            .find(|(_, c)| !(is_name(*c) || *c == '.'))
            .map_or(text.len() - offset, |(index, _)| index);
    let chain = &text[start..end];
    let introduced = text[..start]
        .split_whitespace()
        .next_back()
        .is_some_and(|word| {
            ["from", "join", "update", "into", "table"]
                .iter()
                .any(|keyword| keyword.eq_ignore_ascii_case(word))
        });
    if chain.is_empty() || !introduced {
        return None;
    }
    let parts: Vec<&str> = chain
        .split('.')
        .map(|part| part.trim_matches('`'))
        .collect();
    let key = match parts.as_slice() {
        [table] => {
            RelationKey::new(&project.project.snapshot.default_database.0, table)
        }
        [database, table] => RelationKey::new(database, table),
        _ => return None,
    };
    let node = project
        .project
        .lineage
        .resolve_column(&BaseColumn {
            relation: key,
            column: String::new(),
        })
        .node;
    project.find_project_node(&node)?;
    Some(TextSubject::Table(node))
}

fn find_in_tag(
    text: &str,
    tag: &JinjaTag,
    offset: usize,
    project: Option<&Analysis>,
) -> Option<TextSubject> {
    if tag.kind == TagKind::Comment {
        return None;
    }
    let on_name = tag
        .calls
        .iter()
        .find(|call| call.at.start <= offset && offset <= call.at.end);
    if let Some(call) = on_name {
        return Some(TextSubject::Macro {
            name: call.name.clone(),
            tag: tag.span,
        });
    }
    let within = tag
        .calls
        .iter()
        .filter(|call| call.call.start <= offset && offset <= call.call.end)
        .min_by_key(|call| call.call.len());
    if let Some(call) = within {
        if let Some(subject) = find_in_call(text, call, offset, project) {
            return Some(subject);
        }
        if call.name == "config" {
            return find_config_key(text, call, offset);
        }
    }
    let word = read_word_at(text, offset)?;
    matches!(word, "this" | "target").then(|| TextSubject::Macro {
        name: word.to_string(),
        tag: tag.span,
    })
}

fn find_in_call(
    text: &str,
    call: &CalledName,
    offset: usize,
    project: Option<&Analysis>,
) -> Option<TextSubject> {
    let (position, value) = call.arguments.iter().enumerate().find_map(
        |(index, argument)| match argument {
            CallArgument::Text { value, at }
                if at.start <= offset && offset <= at.end =>
            {
                Some((index, value.as_str()))
            }
            _ => None,
        },
    )?;
    let written = |index: usize| {
        call.arguments.get(index).map(|argument| match argument {
            CallArgument::Text { value, at } => {
                let quote = text[..at.start].chars().next_back().unwrap_or('\'');
                format!("{quote}{value}{quote}")
            }
            CallArgument::Other { at } => text[at.start..at.end].to_string(),
        })
    };
    match call.name.as_str() {
        "var" if position == 0 => Some(TextSubject::Variable {
            name: value.to_string(),
            default: written(1),
        }),
        "env_var" if position == 0 => Some(TextSubject::EnvVar {
            name: value.to_string(),
            default: written(1),
        }),
        "ref" => {
            let last = call.arguments.len() - 1;
            let project = project?;
            let node = (position == last)
                .then(|| project.find_node_named(value))
                .flatten()
                .filter(|node| !is_source(project, node))?;
            Some(TextSubject::Table(node))
        }
        "source" => {
            let project = project?;
            let (
                Some(CallArgument::Text { value: source, .. }),
                Some(CallArgument::Text { value: table, .. }),
            ) = (call.arguments.first(), call.arguments.get(1))
            else {
                return None;
            };
            project.find_source(source, table).map(TextSubject::Table)
        }
        _ => {
            let project = project?;
            let node = match value.split_once('.') {
                Some((source, table)) => project.find_source(source, table),
                None => project
                    .find_node_named(value)
                    .filter(|node| !is_source(project, node)),
            }?;
            Some(TextSubject::Table(node))
        }
    }
}

fn is_source(project: &Analysis, node: &NodeId) -> bool {
    project
        .find_project_node(node)
        .is_some_and(|found| found.kind == NodeKind::Source)
}

/// A name followed by `=` inside the parentheses of `config( )`.
fn find_config_key(
    text: &str,
    call: &CalledName,
    offset: usize,
) -> Option<TextSubject> {
    let inside = &text[call.call.start..call.call.end];
    let bytes = inside.as_bytes();
    let mut index = inside.find('(')? + 1;
    let mut previous = b'(';
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\'' | b'"' => {
                index = inside[index + 1..]
                    .find(byte as char)
                    .map_or(bytes.len(), |end| index + 1 + end + 1);
                previous = byte;
                continue;
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let end = inside[index..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map_or(bytes.len(), |end| index + end);
                let after = inside[end..].trim_start();
                let is_key = matches!(previous, b'(' | b',')
                    && after.starts_with('=')
                    && !after.starts_with("==");
                let at = TextSpan::new(call.call.start + index, call.call.start + end);
                if is_key && at.start <= offset && offset <= at.end {
                    return Some(TextSubject::Setting {
                        key: inside[index..end].to_string(),
                    });
                }
                previous = b'a';
                index = end;
                continue;
            }
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => previous = byte,
        }
        index += 1;
    }
    None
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
    let preceded_by_dot = text[..start].ends_with('.');
    (!word.is_empty() && !preceded_by_dot).then_some(word)
}

/// What the analysis of the file says is under the cursor.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlSubject {
    Star(TextSpan),
    /// A select item; `read` is the use of a name that led to it.
    Item {
        item: TextSpan,
        read: Option<LocatedSymbol>,
    },
    StarColumn(LocatedSymbol),
    ModelColumn {
        column: ColumnId,
        read: LocatedSymbol,
    },
    Cte(TextSpan),
    Alias {
        at: TextSpan,
        written: String,
    },
    Table(NodeId),
}

/// `offset` is in the text on screen; `None` inside what changed since the analysis.
pub fn find_sql_subject(view: &ModelView, offset: usize) -> Option<SqlSubject> {
    let render = view.render()?;
    let analysed = view.change.back(offset)?;
    let at = render
        .compiled_hits(analysed)
        .into_iter()
        .find_map(|hit| match hit {
            CompiledHit::Exact(compiled) => Some(compiled),
            CompiledHit::MacroOutput(_) => None,
        })?;
    if let Some(star) = find_star_at(view, render, at) {
        return Some(SqlSubject::Star(star));
    }
    match render.symbol_at(at) {
        Some(symbol) => find_subject_of_symbol(render, symbol),
        None => find_defined_name(view, render, at),
    }
}

/// The `*` of a select, when the analysis found it a star of the query.
fn find_star_at(view: &ModelView, render: &RenderIndex, at: usize) -> Option<TextSpan> {
    let compiled = render.compiled.as_str();
    let bytes = compiled.as_bytes();
    let on_star = bytes.get(at) == Some(&b'*');
    let after_star = at > 0 && bytes.get(at - 1) == Some(&b'*');
    if !(on_star || after_star) {
        return None;
    }
    let lineage = view
        .analysis
        .query_lineage(&view.file.node, render.variant)?;
    lineage.shape.blocks.iter().find_map(|block| {
        let Block::Select(select) = block else {
            return None;
        };
        select.outputs.iter().find_map(|output| {
            let BlockOutput::Star { at: star, .. } = output else {
                return None;
            };
            let star = locate_span(&render.compiled, *star)?;
            let holds = star.start <= at && at <= star.end;
            let ends_in_star = compiled[star.start..star.end].trim_end().ends_with('*');
            (holds && ends_in_star).then_some(star)
        })
    })
}

fn find_subject_of_symbol(
    render: &RenderIndex,
    symbol: &LocatedSymbol,
) -> Option<SqlSubject> {
    let first = symbol.targets.first()?;
    match (symbol.kind, first) {
        (SymbolKind::Column | SymbolKind::ColumnAlias, target) => match target {
            LocatedTarget::Column(column) => {
                match find_item_only_reading(render, symbol) {
                    Some(item) => Some(SqlSubject::Item {
                        item,
                        read: Some(symbol.clone()),
                    }),
                    None => Some(SqlSubject::ModelColumn {
                        column: column.clone(),
                        read: symbol.clone(),
                    }),
                }
            }
            LocatedTarget::Definition(item) if render.is_star(*item) => {
                Some(SqlSubject::StarColumn(symbol.clone()))
            }
            LocatedTarget::Definition(item) => Some(SqlSubject::Item {
                item: *item,
                read: Some(symbol.clone()),
            }),
            LocatedTarget::Node(node) => Some(SqlSubject::Table(node.clone())),
        },
        (SymbolKind::Cte, LocatedTarget::Definition(definition)) => {
            Some(SqlSubject::Cte(*definition))
        }
        (SymbolKind::Relation, LocatedTarget::Node(node)) => {
            Some(SqlSubject::Table(node.clone()))
        }
        (SymbolKind::TableAlias, LocatedTarget::Definition(definition)) => {
            Some(find_what_alias_names(render, *definition, &symbol.name))
        }
        _ => None,
    }
}

/// The select item that is nothing but the column the symbol names (`h.customer_bk`,
/// `customer_bk as bk`): the card is then the one of this file's column.
fn find_item_only_reading(
    render: &RenderIndex,
    symbol: &LocatedSymbol,
) -> Option<TextSpan> {
    let item = render.item_holding(symbol.at)?;
    let (expression, _) = split_alias(render.compiled.slice(item).trim());
    let is_name = expression
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '`');
    let last = expression.rsplit('.').next()?.trim_matches('`');
    (is_name && last.eq_ignore_ascii_case(&symbol.name)).then_some(item)
}

/// A table alias used by name leads to a CTE, to a table read by its own name, or to
/// a name given with `as`.
fn find_what_alias_names(
    render: &RenderIndex,
    definition: TextSpan,
    written: &str,
) -> SqlSubject {
    let reads_cte = render.symbols.iter().any(|symbol| {
        symbol.kind == SymbolKind::Cte
            && symbol.targets == [LocatedTarget::Definition(definition)]
    });
    if reads_cte {
        return SqlSubject::Cte(definition);
    }
    let own_table = render
        .symbols
        .iter()
        .find(|symbol| symbol.kind == SymbolKind::Relation && symbol.at == definition);
    match own_table.and_then(|symbol| symbol.targets.first()) {
        Some(LocatedTarget::Node(node)) => SqlSubject::Table(node.clone()),
        _ => SqlSubject::Alias {
            at: definition,
            written: written.to_string(),
        },
    }
}

/// Where a CTE, an alias or a column alias is defined: not a use of any name.
fn find_defined_name(
    view: &ModelView,
    render: &RenderIndex,
    at: usize,
) -> Option<SqlSubject> {
    let names = gather_names(view.analysis, render);
    let defined = names
        .iter()
        .filter(|name| name.role == NameRole::Defined)
        .filter(|name| name.at.start <= at && at <= name.at.end)
        .min_by_key(|name| name.at.len())?;
    match defined.kind {
        NameKind::Cte => Some(SqlSubject::Cte(defined.at)),
        NameKind::TableAlias => Some(SqlSubject::Alias {
            at: defined.at,
            written: render.compiled.slice(defined.at).to_string(),
        }),
        NameKind::ColumnAlias | NameKind::Column => match &defined.thing {
            crate::names::Thing::Defined(item) => Some(SqlSubject::Item {
                item: *item,
                read: None,
            }),
            _ => None,
        },
        NameKind::Relation => None,
    }
}
