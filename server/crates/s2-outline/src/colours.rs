//! What each name is, in VS Code's standard semantic token kinds.

use std::collections::{BTreeMap, HashSet};

use s2_draft::{CallArgument, JinjaTag, TagKind, scan_jinja};
use s2_sql::{SqlText, TextSpan};

use crate::lexer::{Bracket, Lexeme, LexemeKind, lex_sql, pair_brackets};
use crate::{Colour, Marks, NameKind, NameRole, TokenKind};

/// The legend the server advertises, in the order of [`TokenKind`].
pub const TOKEN_KINDS: &[&str] = &[
    "class",
    "property",
    "function",
    "macro",
    "variable",
    "parameter",
    "type",
];

/// The legend's modifiers, bit `n` for entry `n`.
pub const TOKEN_MARKS: &[&str] = &["declaration", "defaultLibrary"];

/// Variables dbt gives every template.
const CONTEXT_VARIABLES: &[&str] = &[
    "this",
    "target",
    "model",
    "adapter",
    "api",
    "modules",
    "exceptions",
    "graph",
    "flags",
    "execute",
    "invocation_id",
    "run_started_at",
    "project_name",
    "builtins",
    "loop",
    "context",
    "selected_resources",
];

/// Words of Jinja expressions that are no names.
const JINJA_WORDS: &[&str] = &[
    "and",
    "or",
    "not",
    "in",
    "is",
    "if",
    "else",
    "elif",
    "true",
    "false",
    "none",
    "True",
    "False",
    "None",
    "recursive",
    "as",
    "import",
    "from",
    "with",
    "without",
    "ignore",
    "missing",
];

/// Words that come before `(` without calling anything.
const NO_CALLS: &[&str] = &[
    "in",
    "values",
    "value",
    "over",
    "as",
    "on",
    "using",
    "exists",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "outer",
    "cross",
    "natural",
    "lateral",
    "straight_join",
    "union",
    "intersect",
    "except",
    "minus",
    "all",
    "any",
    "some",
    "distinct",
    "from",
    "where",
    "select",
    "and",
    "or",
    "not",
    "xor",
    "when",
    "then",
    "else",
    "case",
    "by",
    "is",
    "like",
    "rlike",
    "regexp",
    "between",
    "with",
    "into",
    "set",
    "key",
    "index",
    "primary",
    "unique",
    "check",
    "references",
    "partition",
    "partitions",
    "against",
    "filter",
    "within",
    "group",
    "having",
    "limit",
    "return",
    "returns",
    "option",
    "offset",
    "window",
    "foreign",
    "constraint",
    "elseif",
    "do",
];

/// Words after which `name (` is a table and its columns.
const TABLE_INTRODUCERS: &[&str] = &[
    "into",
    "table",
    "view",
    "references",
    "index",
    "key",
    "exists",
    "update",
];

/// Words that may follow the first word of a type after `:>`.
const TYPE_CONTINUATIONS: &[&str] = &[
    "unsigned",
    "signed",
    "precision",
    "varying",
    "zerofill",
    "int",
    "integer",
];

/// Words that end the type of a `cast(… as type)`.
const TYPE_ENDS: &[&str] = &["character", "charset", "collate"];

/// Macro calls, the names inside `ref( )` and `source( )`, parameter names of calls,
/// and Jinja variables where they are set and read. Works on the template alone, so it
/// answers on any text.
pub fn gather_jinja_colours(
    template: &str,
    project_macros: &dyn Fn(&str) -> bool,
) -> Vec<Colour> {
    let tags: Vec<JinjaTag> = scan_jinja(template)
        .tags
        .into_iter()
        .filter(|tag| tag.kind != TagKind::Comment)
        .collect();
    let read_tags: Vec<ReadTag> =
        tags.iter().map(|tag| read_tag(template, tag)).collect();
    let declared: HashSet<&str> = read_tags
        .iter()
        .flat_map(|read| &read.declarations)
        .filter(|colour| colour.kind != TokenKind::Macro)
        .map(|colour| &template[colour.at.start..colour.at.end])
        .collect();
    let context = ExpressionContext {
        template,
        declared: &declared,
        project_macros,
    };
    let mut colours: Vec<Colour> = read_tags
        .iter()
        .flat_map(|read| {
            let mut colours = read.declarations.clone();
            colours.extend(colour_expression(&context, read));
            colours
        })
        .collect();
    colours.extend(tags.iter().flat_map(colour_relation_names));
    colours.sort_by_key(|colour| (colour.at.start, colour.at.end));
    colours
}

/// A tag's inner lexemes, in template offsets, and what its statement word declares.
struct ReadTag {
    lexemes: Vec<Lexeme>,
    declarations: Vec<Colour>,
    /// Lexemes before this one are no expression.
    expression_start: usize,
    /// Lexemes already coloured as declarations.
    declared_at: HashSet<usize>,
}

fn read_tag(template: &str, tag: &JinjaTag) -> ReadTag {
    let inner = &template[tag.inner.start..tag.inner.end];
    let lexemes: Vec<Lexeme> = lex_sql(inner)
        .into_iter()
        .filter(|lexeme| !lexeme.is_comment())
        .map(|lexeme| Lexeme {
            kind: lexeme.kind,
            at: TextSpan::new(
                lexeme.at.start + tag.inner.start,
                lexeme.at.end + tag.inner.start,
            ),
        })
        .collect();
    let mut read = ReadTag {
        lexemes,
        declarations: Vec::new(),
        expression_start: 0,
        declared_at: HashSet::new(),
    };
    if tag.kind == TagKind::Statement {
        read.expression_start = 1;
        match tag.block_word.as_deref() {
            Some("set") => declare_targets(&mut read, template, "="),
            Some("for") => declare_targets(&mut read, template, "in"),
            Some("macro" | "test" | "materialization") => declare_macro(&mut read),
            _ => {}
        }
    }
    read
}

/// The names before `=` of a `set`, or before `in` of a `for`; `ns.x` sets nothing new.
fn declare_targets(read: &mut ReadTag, template: &str, until: &str) {
    let mut index = 1;
    while let Some(lexeme) = read.lexemes.get(index) {
        let word = &template[lexeme.at.start..lexeme.at.end];
        if word == until {
            break;
        }
        let attribute_follows = read
            .lexemes
            .get(index + 1)
            .is_some_and(|next| next.kind == LexemeKind::Dot);
        let after_dot = read.lexemes[index - 1].kind == LexemeKind::Dot;
        if lexeme.kind == LexemeKind::Word && !attribute_follows && !after_dot {
            read.declarations.push(Colour {
                at: lexeme.at,
                kind: TokenKind::Variable,
                marks: Marks::DECLARATION,
            });
            read.declared_at.insert(index);
        }
        index += 1;
    }
    read.expression_start = index;
}

/// `macro name(a, b=1)`: the name, then each parameter before its default.
fn declare_macro(read: &mut ReadTag) {
    let Some(name) = read
        .lexemes
        .get(1)
        .filter(|lexeme| lexeme.kind == LexemeKind::Word)
    else {
        return;
    };
    read.declarations.push(Colour {
        at: name.at,
        kind: TokenKind::Macro,
        marks: Marks::DECLARATION,
    });
    read.declared_at.insert(1);
    let mut depth = 0usize;
    let mut expects_parameter = false;
    for (index, lexeme) in read.lexemes.iter().enumerate().skip(2) {
        match lexeme.kind {
            LexemeKind::Open(_) => {
                depth += 1;
                expects_parameter = depth == 1;
                continue;
            }
            LexemeKind::Close(_) => depth = depth.saturating_sub(1),
            LexemeKind::Comma if depth == 1 => {
                expects_parameter = true;
                continue;
            }
            LexemeKind::Word if expects_parameter => {
                read.declarations.push(Colour {
                    at: lexeme.at,
                    kind: TokenKind::Parameter,
                    marks: Marks::DECLARATION,
                });
                read.declared_at.insert(index);
            }
            _ => {}
        }
        expects_parameter = false;
    }
}

struct ExpressionContext<'c> {
    template: &'c str,
    declared: &'c HashSet<&'c str>,
    project_macros: &'c dyn Fn(&str) -> bool,
}

impl ExpressionContext<'_> {
    fn word(&self, lexeme: &Lexeme) -> &str {
        &self.template[lexeme.at.start..lexeme.at.end]
    }

    fn mark_macro(&self, name: &str) -> Marks {
        match (self.project_macros)(name) {
            true => Marks::NONE,
            false => Marks::DEFAULT_LIBRARY,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Enclosing {
    Call,
    Other,
}

/// Calls, parameter names and variables read in the expression part of a tag.
fn colour_expression(context: &ExpressionContext, read: &ReadTag) -> Vec<Colour> {
    let lexemes = &read.lexemes;
    let colour =
        |at: TextSpan, kind: TokenKind, marks: Marks| Colour { at, kind, marks };
    let mut colours = Vec::new();
    let mut enclosing: Vec<Enclosing> = Vec::new();
    let mut index = read.expression_start;
    while let Some(lexeme) = lexemes.get(index) {
        let previous = index.checked_sub(1).map(|before| &lexemes[before]);
        let next = lexemes.get(index + 1);
        match lexeme.kind {
            LexemeKind::Open(_) => {
                let calls = previous.is_some_and(|before| {
                    matches!(
                        before.kind,
                        LexemeKind::Word | LexemeKind::Close(Bracket::Round)
                    )
                });
                enclosing.push(match calls {
                    true => Enclosing::Call,
                    false => Enclosing::Other,
                });
            }
            LexemeKind::Close(_) => {
                enclosing.pop();
            }
            LexemeKind::Word => {
                let word = context.word(lexeme);
                let after = |kind: LexemeKind| {
                    previous.is_some_and(|before| before.kind == kind)
                };
                let skipped = read.declared_at.contains(&index)
                    || JINJA_WORDS.contains(&word)
                    || after(LexemeKind::Dot)
                    || previous.is_some_and(|before| {
                        context.word(before) == "|" || context.word(before) == "is"
                    });
                if skipped {
                    index += 1;
                    continue;
                }
                let assigns = next.is_some_and(|after| context.word(after) == "=")
                    && lexemes
                        .get(index + 2)
                        .is_none_or(|after| context.word(after) != "=");
                if assigns && enclosing.last() == Some(&Enclosing::Call) {
                    colours.push(colour(lexeme.at, TokenKind::Parameter, Marks::NONE));
                    index += 1;
                    continue;
                }
                let chain_end = find_chain_end(lexemes, index);
                let calls = lexemes.get(chain_end + 1).is_some_and(|after| {
                    after.kind == LexemeKind::Open(Bracket::Round)
                });
                colours.extend(colour_chain(
                    context,
                    &lexemes[index..=chain_end],
                    calls,
                ));
                index = chain_end + 1;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    colours
}

/// The last word of `a.b.c` starting at `start`.
fn find_chain_end(lexemes: &[Lexeme], start: usize) -> usize {
    let mut end = start;
    while lexemes
        .get(end + 1)
        .is_some_and(|dot| dot.kind == LexemeKind::Dot)
        && lexemes
            .get(end + 2)
            .is_some_and(|word| word.kind == LexemeKind::Word)
    {
        end += 2;
    }
    end
}

/// `x`, `x.y`, `f(`, `adapter.dispatch(`: the head is a variable when the template
/// sets it or dbt gives it; a called name is a macro unless it is a method of a
/// variable the template set.
fn colour_chain(
    context: &ExpressionContext,
    chain: &[Lexeme],
    calls: bool,
) -> Vec<Colour> {
    let head = &chain[0];
    let head_word = context.word(head);
    let set_here = context.declared.contains(head_word);
    let given = CONTEXT_VARIABLES.contains(&head_word);
    let variable = Colour {
        at: head.at,
        kind: TokenKind::Variable,
        marks: Marks::NONE,
    };
    let last = &chain[chain.len() - 1];
    let full_name = &context.template[head.at.start..last.at.end];
    let called = Colour {
        at: last.at,
        kind: TokenKind::Macro,
        marks: context.mark_macro(full_name),
    };
    match (calls, chain.len(), set_here, given) {
        (true, 1, false, _) => vec![called],
        (true, _, true, _) | (false, _, true, _) | (false, _, false, true) => {
            vec![variable]
        }
        (true, _, false, true) => vec![variable, called],
        (true, _, false, false) => vec![called],
        (false, _, false, false) => Vec::new(),
    }
}

/// The quoted names inside `ref( )` and `source( )`.
fn colour_relation_names(tag: &JinjaTag) -> Vec<Colour> {
    tag.calls
        .iter()
        .filter(|call| call.name == "ref" || call.name == "source")
        .flat_map(|call| &call.arguments)
        .filter_map(|argument| match argument {
            CallArgument::Text { at, .. } if !at.is_empty() => Some(Colour {
                at: *at,
                kind: TokenKind::Class,
                marks: Marks::NONE,
            }),
            _ => None,
        })
        .collect()
}

/// Function calls and cast types of SQL text, from its words alone, so text that does
/// not parse is coloured too. `builtin` gets the name in lower case. On a template,
/// blank the Jinja first ([`crate::blank_jinja`]).
pub fn gather_call_colours(sql: &str, builtin: &dyn Fn(&str) -> bool) -> Vec<Colour> {
    let lexemes: Vec<Lexeme> = lex_sql(sql)
        .into_iter()
        .filter(|lexeme| !lexeme.is_comment())
        .collect();
    let partners = pair_brackets(&lexemes);
    let words = Words {
        sql,
        lexemes: &lexemes,
        partners: &partners,
    };
    let types = words.find_cast_types();
    let mut colours: Vec<Colour> = types
        .iter()
        .map(|&index| Colour {
            at: lexemes[index].at,
            kind: TokenKind::Type,
            marks: Marks::NONE,
        })
        .collect();
    for (index, lexeme) in lexemes.iter().enumerate() {
        if types.contains(&index) || !words.is_call(index) {
            continue;
        }
        let name = words.text(index).to_lowercase();
        colours.push(Colour {
            at: lexeme.at,
            kind: TokenKind::Function,
            marks: match builtin(&name) {
                true => Marks::DEFAULT_LIBRARY,
                false => Marks::NONE,
            },
        });
    }
    colours.sort_by_key(|colour| colour.at.start);
    colours
}

struct Words<'w> {
    sql: &'w str,
    lexemes: &'w [Lexeme],
    partners: &'w [Option<usize>],
}

impl Words<'_> {
    fn text(&self, index: usize) -> &str {
        let at = self.lexemes[index].at;
        &self.sql[at.start..at.end]
    }

    fn is_word(&self, index: usize, words: &[&str]) -> bool {
        self.lexemes.get(index).is_some_and(|lexeme| {
            lexeme.kind == LexemeKind::Word
                && words
                    .iter()
                    .any(|word| word.eq_ignore_ascii_case(self.text(index)))
        })
    }

    fn is_open_round(&self, index: usize) -> bool {
        self.lexemes
            .get(index)
            .is_some_and(|lexeme| lexeme.kind == LexemeKind::Open(Bracket::Round))
    }

    /// A word right before `(` that is no keyword, no table being created or filled,
    /// and no CTE with its column list.
    fn is_call(&self, index: usize) -> bool {
        if self.lexemes[index].kind != LexemeKind::Word
            || !self.is_open_round(index + 1)
            || self.is_word(index, NO_CALLS)
        {
            return false;
        }
        let mut head = index;
        while head >= 2
            && self.lexemes[head - 1].kind == LexemeKind::Dot
            && self.lexemes[head - 2].kind == LexemeKind::Word
        {
            head -= 2;
        }
        if head >= 1 && self.is_word(head - 1, TABLE_INTRODUCERS) {
            return false;
        }
        let names_columns = self.partners[index + 1].is_some_and(|close| {
            self.is_word(close + 1, &["as"]) && self.is_open_round(close + 2)
        });
        !names_columns
    }

    /// The words of the type in `cast(x as t)`, `convert(x, t)`, `x :> t`, `x !:> t`.
    fn find_cast_types(&self) -> Vec<usize> {
        let mut types = Vec::new();
        for index in 0..self.lexemes.len() {
            if self.lexemes[index].kind == LexemeKind::CastOperator {
                types.extend(self.read_type_after_operator(index + 1));
                continue;
            }
            let Some(close) = self
                .is_open_round(index + 1)
                .then(|| self.partners[index + 1])
                .flatten()
            else {
                continue;
            };
            let inside = self.list_top_level(index + 2, close);
            let start = if self.is_word(index, &["cast", "try_cast"]) {
                inside
                    .iter()
                    .rposition(|&inner| self.is_word(inner, &["as"]))
            } else if self.is_word(index, &["convert"]) {
                inside
                    .iter()
                    .rposition(|&inner| self.lexemes[inner].kind == LexemeKind::Comma)
            } else {
                None
            };
            let Some(start) = start else { continue };
            types.extend(
                inside[start + 1..]
                    .iter()
                    .copied()
                    .take_while(|&inner| !self.is_word(inner, TYPE_ENDS))
                    .filter(|&inner| self.lexemes[inner].kind == LexemeKind::Word),
            );
        }
        types
    }

    /// Lexemes from `start` up to `end` that are not inside a nested bracket.
    fn list_top_level(&self, start: usize, end: usize) -> Vec<usize> {
        let mut found = Vec::new();
        let mut index = start;
        while index < end {
            found.push(index);
            index = match self.lexemes[index].kind {
                LexemeKind::Open(_) => {
                    self.partners[index].map_or(end, |close| close + 1)
                }
                _ => index + 1,
            };
        }
        found
    }

    fn read_type_after_operator(&self, start: usize) -> Vec<usize> {
        if self
            .lexemes
            .get(start)
            .is_none_or(|lexeme| lexeme.kind != LexemeKind::Word)
        {
            return Vec::new();
        }
        let mut types = vec![start];
        let mut index = start + 1;
        if self.is_open_round(index) {
            index = self.partners[index].map_or(self.lexemes.len(), |close| close + 1);
        }
        while self.is_word(index, TYPE_CONTINUATIONS) {
            types.push(index);
            index += 1;
        }
        types
    }
}

/// The colour of a name the server found in the compiled SQL.
pub fn colour_of_name(kind: NameKind, role: NameRole) -> (TokenKind, Marks) {
    let token_kind = match kind {
        NameKind::Relation | NameKind::Cte | NameKind::TableAlias => TokenKind::Class,
        NameKind::Column | NameKind::ColumnAlias => TokenKind::Property,
    };
    let marks = match role {
        NameRole::Defined => Marks::DECLARATION,
        NameRole::Used => Marks::NONE,
    };
    (token_kind, marks)
}

/// LSP's relative encoding, five numbers per piece, columns in UTF-16 units. Of
/// colours that overlap, the one given first wins and the other is left out, so the
/// caller lists the surest first. A colour over several lines becomes one piece per
/// line.
pub fn encode_colours(colours: &[Colour], text: &SqlText) -> Vec<u32> {
    let source = text.as_str();
    let mut taken: BTreeMap<usize, Colour> = BTreeMap::new();
    for colour in colours {
        let at = colour.at;
        let fits = at.start < at.end
            && at.end <= source.len()
            && source.is_char_boundary(at.start)
            && source.is_char_boundary(at.end);
        let overlaps = taken
            .range(..at.end)
            .next_back()
            .is_some_and(|(_, before)| before.at.end > at.start);
        if fits && !overlaps {
            taken.insert(at.start, *colour);
        }
    }
    let mut encoded = Vec::with_capacity(taken.len() * 5);
    let (mut previous_line, mut previous_start) = (0, 0);
    for colour in taken.values() {
        for piece in split_lines(source, colour.at) {
            let position = text.utf16_position(piece.start);
            let length = source[piece.start..piece.end].encode_utf16().count() as u32;
            let delta_start = match position.line == previous_line {
                true => position.character - previous_start,
                false => position.character,
            };
            encoded.extend([
                position.line - previous_line,
                delta_start,
                length,
                colour.kind as u32,
                colour.marks.bits(),
            ]);
            (previous_line, previous_start) = (position.line, position.character);
        }
    }
    encoded
}

/// The non-empty parts of a span on each line, without line breaks.
fn split_lines(source: &str, at: TextSpan) -> Vec<TextSpan> {
    let mut pieces = Vec::new();
    let mut start = at.start;
    while start < at.end {
        let line_end = source[start..at.end]
            .find('\n')
            .map_or(at.end, |found| start + found);
        let end = match source[start..line_end].ends_with('\r') {
            true => line_end - 1,
            false => line_end,
        };
        if end > start {
            pieces.push(TextSpan::new(start, end));
        }
        start = line_end + 1;
    }
    pieces
}
