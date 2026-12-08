//! What a file of procedures, functions and pipelines creates, read from the tokens of
//! each statement. The parser's tree has no places for the parts of a body, and a body
//! that does not parse must still show what is written in it.

use sqlparser::tokenizer::Token;

use crate::{LocatedToken, TextSpan, locate_tokens, split_statements};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineKind {
    Procedure,
    Function,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredRole {
    Parameter,
    Variable,
    /// The `r` of `FOR r IN ... LOOP`.
    LoopVariable,
}

/// A parameter, a variable or a loop variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub name: String,
    /// The name where it is declared.
    pub at: TextSpan,
    /// From the name to the end of what the declaration says.
    pub span: TextSpan,
    pub role: DeclaredRole,
    /// As written, in lower case; `None` for a loop variable.
    pub data_type: Option<String>,
    /// What it starts as; for a loop variable what it takes each value of.
    pub value: Option<String>,
    /// Where the value starts, after its `=`, `:=` or `DEFAULT`.
    pub value_from: Option<usize>,
    /// Where the first `SELECT` or `WITH` of the value is.
    pub query_from: Option<usize>,
    /// Where a place that still belongs to the declaration ends.
    pub reach_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepKind {
    Set {
        target: String,
    },
    Insert {
        table: String,
    },
    Update {
        table: String,
    },
    Delete {
        table: String,
    },
    Query,
    /// `ECHO` of a query.
    SendRows,
    Call {
        name: String,
    },
    If {
        condition: String,
    },
    ElseIf {
        condition: String,
    },
    Else,
    Repeat,
    RepeatWhile {
        condition: String,
    },
    ForEach {
        variable: String,
    },
    Case {
        operand: String,
    },
    When {
        value: String,
    },
    Block {
        label: Option<String>,
    },
    OnError {
        conditions: String,
    },
    Return {
        value: String,
    },
    Leave,
    Next,
    Raise,
    /// Any other statement, by its first word in lower case.
    Other {
        word: String,
    },
}

/// A statement of a body, or a block, a loop or a branch with the statements in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    pub span: TextSpan,
    /// The words of its first line: the whole statement, or up to `THEN` or `LOOP`.
    pub head: TextSpan,
    /// Where a place that still belongs to the step ends.
    pub reach_end: usize,
    /// Where the first `SELECT` or `WITH` of a statement is.
    pub query_from: Option<usize>,
    /// What the step declares for the steps in it: a block's variables, a loop variable.
    pub declared: Vec<Declared>,
    /// From here the declared names are all in scope.
    pub body_from: usize,
    /// Where the words after the first keyword of the head start.
    pub inner_from: usize,
    pub children: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routine {
    pub kind: RoutineKind,
    /// As written, without quotes: `load_orders` or `db.load_orders`.
    pub name: String,
    pub name_at: TextSpan,
    pub span: TextSpan,
    /// Up to where the next statement starts.
    pub reach: TextSpan,
    pub parameters: Vec<Declared>,
    /// In lower case.
    pub returns: Option<String>,
    /// A block, or the statements after `AS RETURN`; none for an external function.
    pub body: Option<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineSource {
    /// `kafka`, `s3`, `fs`, `infile`, ...
    pub kind: String,
    pub location: String,
    pub span: TextSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineOptionKind {
    BatchInterval,
    MaxPartitionsPerBatch,
    MaxRetriesPerBatchPartition,
    MaxOffsetsPerBatchPartition,
    ResourcePool,
    OutOfOrderOptimization,
    Transform,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineOption {
    pub kind: PipelineOptionKind,
    /// The number or name after the words; `on` or `off`; for a transform the
    /// program it runs. Never a credential.
    pub value: String,
    pub span: TextSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Table,
    Procedure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineTarget {
    pub kind: TargetKind,
    pub name: String,
    pub name_at: TextSpan,
    /// From `INTO` to the end of the name.
    pub span: TextSpan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pipeline {
    pub name: String,
    pub name_at: TextSpan,
    pub span: TextSpan,
    pub reach: TextSpan,
    pub source: Option<PipelineSource>,
    pub options: Vec<PipelineOption>,
    pub target: Option<PipelineTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Created {
    Routine(Routine),
    Pipeline(Pipeline),
}

impl Created {
    pub fn span(&self) -> TextSpan {
        match self {
            Created::Routine(routine) => routine.span,
            Created::Pipeline(pipeline) => pipeline.span,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutineFile {
    /// In the order of the file.
    pub created: Vec<Created>,
}

impl RoutineFile {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty()
    }

    pub fn routines(&self) -> impl Iterator<Item = &Routine> {
        self.created.iter().filter_map(|created| match created {
            Created::Routine(routine) => Some(routine),
            Created::Pipeline(_) => None,
        })
    }

    pub fn pipelines(&self) -> impl Iterator<Item = &Pipeline> {
        self.created.iter().filter_map(|created| match created {
            Created::Pipeline(pipeline) => Some(pipeline),
            Created::Routine(_) => None,
        })
    }
}

/// Where an offset is in the body of a routine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyPlace<'a> {
    /// The names in scope, the nearest first: a loop variable, the variables of the
    /// innermost block, those of the blocks around it, the parameters.
    pub scope: Vec<&'a Declared>,
    /// The query the place is in: from its `SELECT` or `WITH` to the end of its
    /// statement; none outside a query.
    pub query: Option<TextSpan>,
    /// The statement, the value of a declaration or the head of a compound statement
    /// the place is in, up to where it reaches; none between statements.
    pub statement: Option<TextSpan>,
    /// Whether a name can be written here at all: not where a declaration is named or
    /// typed.
    pub names_allowed: bool,
}

impl Routine {
    /// `None` outside the body.
    pub fn find_place(&self, offset: usize) -> Option<BodyPlace<'_>> {
        let body = self.body.as_ref()?;
        if offset < body.span.start || offset > body.reach_end {
            return None;
        }
        let mut levels: Vec<Vec<&Declared>> = vec![self.parameters.iter().collect()];
        let inside = enter_step(body, offset, &mut levels);
        Some(BodyPlace {
            scope: levels.into_iter().rev().flatten().collect(),
            query: inside.query,
            statement: inside.statement,
            names_allowed: inside.names_allowed,
        })
    }

    /// Every parameter, variable and loop variable of the routine, in the order written.
    pub fn find_declared(&self) -> Vec<&Declared> {
        let mut found: Vec<&Declared> = self.parameters.iter().collect();
        if let Some(body) = &self.body {
            collect_declared(body, &mut found);
        }
        found
    }

    /// The last part of the name as written in `text`, quotes included: `load_orders` of
    /// `db.load_orders`.
    pub fn find_own_name(&self, text: &str) -> TextSpan {
        let written = text.get(self.name_at.start..self.name_at.end).unwrap_or("");
        let mut quoted = false;
        let mut start = 0;
        for (at, character) in written.char_indices() {
            match character {
                '`' => quoted = !quoted,
                '.' if !quoted => start = at + 1,
                _ => {}
            }
        }
        TextSpan::new(self.name_at.start + start, self.name_at.end)
    }

    /// The parameter, variable or loop variable whose name is written at `offset`, where
    /// it is declared.
    pub fn find_declared_at(&self, offset: usize) -> Option<&Declared> {
        let named = |declared: &&Declared| {
            declared.at.start <= offset && offset <= declared.at.end
        };
        self.parameters.iter().find(named).or_else(|| {
            let mut found = Vec::new();
            if let Some(body) = &self.body {
                collect_declared(body, &mut found);
            }
            found.into_iter().find(named)
        })
    }
}

fn collect_declared<'a>(step: &'a Step, found: &mut Vec<&'a Declared>) {
    found.extend(&step.declared);
    for child in &step.children {
        collect_declared(child, found);
    }
}

fn is_compound(kind: &StepKind) -> bool {
    !matches!(
        kind,
        StepKind::Set { .. }
            | StepKind::Insert { .. }
            | StepKind::Update { .. }
            | StepKind::Delete { .. }
            | StepKind::Query
            | StepKind::SendRows
            | StepKind::Call { .. }
            | StepKind::Return { .. }
            | StepKind::Leave
            | StepKind::Next
            | StepKind::Raise
            | StepKind::Other { .. }
    )
}

struct Inside {
    query: Option<TextSpan>,
    statement: Option<TextSpan>,
    names_allowed: bool,
}

const BETWEEN_STATEMENTS: Inside = Inside {
    query: None,
    statement: None,
    names_allowed: true,
};

/// What `offset` is in, in a step that holds it; the names in scope there go to `levels`.
fn enter_step<'a>(
    step: &'a Step,
    offset: usize,
    levels: &mut Vec<Vec<&'a Declared>>,
) -> Inside {
    let in_body = offset >= step.body_from;
    let held = match in_body {
        true => None,
        false => step.declared.iter().find(|declared| {
            declared.span.start <= offset && offset <= declared.reach_end
        }),
    };
    let visible: Vec<&Declared> = step
        .declared
        .iter()
        .filter(|declared| {
            in_body || (declared.span.end < offset && Some(*declared) != held)
        })
        .collect();
    if !visible.is_empty() {
        levels.push(visible);
    }
    if !in_body {
        return match held {
            Some(held) => {
                let value_from = held.value_from.filter(|from| *from <= offset);
                Inside {
                    query: held
                        .query_from
                        .filter(|from| *from <= offset)
                        .map(|from| TextSpan::new(from, held.reach_end)),
                    statement: value_from
                        .map(|from| TextSpan::new(from, held.reach_end)),
                    names_allowed: value_from.is_some(),
                }
            }
            None => Inside {
                names_allowed: false,
                ..BETWEEN_STATEMENTS
            },
        };
    }
    let Some(child) = step
        .children
        .iter()
        .find(|child| child.span.start <= offset && offset <= child.reach_end)
    else {
        return BETWEEN_STATEMENTS;
    };
    match is_compound(&child.kind) {
        true if offset < child.body_from => Inside {
            query: None,
            statement: Some(TextSpan::new(
                child.inner_from.min(offset),
                child.head.end.max(offset),
            )),
            names_allowed: true,
        },
        true => enter_step(child, offset, levels),
        false => Inside {
            query: child
                .query_from
                .filter(|from| *from <= offset)
                .map(|from| TextSpan::new(from, child.reach_end)),
            statement: Some(TextSpan::new(child.span.start, child.reach_end)),
            names_allowed: true,
        },
    }
}

/// What can be written at an offset of a pipeline, by the words before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelinePlace {
    /// After the source, before `INTO`: the options and `INTO`. The words written since
    /// the source, in upper case.
    Options { written: Vec<String> },
    /// After the target: the clauses of the format. The words written, in upper case.
    AfterTarget { written: Vec<String> },
    /// Where a column of the target is named: in the list of columns, or after `SET`.
    /// The columns written in that list, in lower case.
    Column { written: Vec<String> },
}

impl Pipeline {
    /// The place at `offset` of the statement in `text`; none inside a text, where a
    /// name of a source or a table is written, or before the source.
    pub fn find_place(&self, text: &str, offset: usize) -> Option<PipelinePlace> {
        let before = text.get(self.span.start..offset)?;
        let located = locate_tokens(before)?;
        let mut significant: Vec<&LocatedToken> = located
            .iter()
            .filter(|located| {
                !matches!(located.token, Token::Whitespace(_) | Token::EOF)
            })
            .collect();
        let typing_a_word = significant.last().is_some_and(|last| {
            matches!(&last.token, Token::Word(word) if word.quote_style.is_none())
                && last.span.end == before.len()
        });
        if typing_a_word {
            significant.pop();
        }
        let tokens: Vec<(Option<String>, &Token)> = significant
            .iter()
            .map(|located| {
                let word = match &located.token {
                    Token::Word(word) if word.quote_style.is_none() => {
                        Some(word.value.to_ascii_uppercase())
                    }
                    _ => None,
                };
                (word, &located.token)
            })
            .collect();
        let is_word = |index: usize, word: &str| {
            tokens.get(index).and_then(|(found, _)| found.as_deref()) == Some(word)
        };
        let load = (0..tokens.len().saturating_sub(1))
            .find(|at| is_word(*at, "LOAD") && is_word(at + 1, "DATA"))?;
        let rest = &tokens[load + 2..];
        let written_words = |tokens: &[(Option<String>, &Token)]| {
            let mut depth = 0usize;
            let mut found = Vec::new();
            for (word, token) in tokens {
                match token {
                    Token::LParen => depth += 1,
                    Token::RParen => depth = depth.saturating_sub(1),
                    _ if depth == 0 => found.extend(word.clone()),
                    _ => {}
                }
            }
            found
        };
        let Some(into) = rest
            .iter()
            .position(|(word, _)| word.as_deref() == Some("INTO"))
        else {
            let has_location = rest.iter().any(|(_, token)| {
                matches!(
                    token,
                    Token::SingleQuotedString(_) | Token::DoubleQuotedString(_)
                )
            });
            return has_location.then(|| PipelinePlace::Options {
                written: written_words(rest),
            });
        };
        let after = &rest[into + 1..];
        if !matches!(
            after.first().and_then(|(word, _)| word.as_deref()),
            Some("TABLE" | "PROCEDURE")
        ) {
            return None;
        }
        let mut end = 1;
        while matches!(after.get(end), Some((_, Token::Word(_)))) {
            end += 1;
            if !matches!(after.get(end), Some((_, Token::Period))) {
                break;
            }
            end += 1;
            after.get(end)?;
        }
        if end == 1 {
            return None;
        }
        let tail = &after[end..];
        let mut depth = 0usize;
        let mut in_list = false;
        let mut list_is_open = false;
        let mut item_starts = false;
        let mut names = Vec::new();
        let mut set_at = None;
        for (index, (word, token)) in tail.iter().enumerate() {
            match token {
                Token::LParen => {
                    depth += 1;
                    if depth == 1 && !in_list && set_at.is_none() {
                        in_list = true;
                        list_is_open = true;
                    }
                    item_starts = depth == 1 && list_is_open;
                }
                Token::RParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        list_is_open = false;
                    }
                    item_starts = false;
                }
                Token::Comma => item_starts = depth == 1 && list_is_open,
                Token::Word(found) if item_starts => {
                    names.push(found.value.to_lowercase());
                    item_starts = false;
                }
                _ => {
                    item_starts = false;
                    if depth == 0 && word.as_deref() == Some("SET") {
                        set_at = Some(index);
                    }
                }
            }
        }
        let last = tail.last();
        if depth > 0 {
            let at_name = matches!(last, Some((_, Token::LParen | Token::Comma)));
            return (list_is_open && depth == 1 && at_name)
                .then_some(PipelinePlace::Column { written: names });
        }
        if let Some(set) = set_at {
            let at_name =
                set + 1 == tail.len() || matches!(last, Some((_, Token::Comma)));
            return at_name.then(|| PipelinePlace::Column {
                written: Vec::new(),
            });
        }
        Some(PipelinePlace::AfterTarget {
            written: written_words(tail),
        })
    }
}

/// Reads what the statements of `text` create; a statement that creates something else
/// is left out.
pub fn read_routine_file(text: &str) -> RoutineFile {
    let statements = split_statements(text);
    let mut created = Vec::new();
    for (index, statement) in statements.iter().enumerate() {
        let reach_end = statements
            .get(index + 1)
            .map_or(text.len(), |next| next.span.start);
        if let Some(found) = read_statement(text, statement.span, reach_end) {
            created.push(found);
        }
    }
    RoutineFile { created }
}

pub(crate) struct Tok {
    /// In upper case, for a word that is not quoted.
    pub(crate) word: Option<String>,
    /// A word's own text, without quotes.
    pub(crate) ident: Option<String>,
    pub(crate) token: Token,
    pub(crate) span: TextSpan,
}

/// The significant tokens of the statement at `span`, placed in `text`.
pub(crate) fn read_tokens(text: &str, span: TextSpan) -> Option<Vec<Tok>> {
    let located = locate_tokens(&text[span.start..span.end])?;
    Some(
        located
            .into_iter()
            .filter(|located| {
                !matches!(located.token, Token::Whitespace(_) | Token::EOF)
            })
            .map(|located| {
                let (word, ident) = match &located.token {
                    Token::Word(word) => (
                        word.quote_style
                            .is_none()
                            .then(|| word.value.to_ascii_uppercase()),
                        Some(word.value.clone()),
                    ),
                    _ => (None, None),
                };
                Tok {
                    word,
                    ident,
                    token: located.token,
                    span: TextSpan::new(
                        located.span.start + span.start,
                        located.span.end + span.start,
                    ),
                }
            })
            .collect(),
    )
}

fn read_statement(text: &str, span: TextSpan, reach_end: usize) -> Option<Created> {
    let mut reader = Reader {
        text,
        tokens: read_tokens(text, span)?,
        at: 0,
        reach_end,
    };
    reader.read_created(span)
}

/// The words that start a clause of a pipeline, after the source.
const PIPELINE_CLAUSES: [&str; 12] = [
    "INTO",
    "CONFIG",
    "CREDENTIALS",
    "BATCH_INTERVAL",
    "MAX_PARTITIONS_PER_BATCH",
    "MAX_RETRIES_PER_BATCH_PARTITION",
    "MAX_OFFSETS_PER_BATCH_PARTITION",
    "RESOURCE",
    "ENABLE",
    "DISABLE",
    "WITH",
    "FORMAT",
];

/// A `CONFIG` or `CREDENTIALS` clause of a pipeline: what it holds is never shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretClause {
    /// `CONFIG` or `CREDENTIALS`.
    pub word: &'static str,
    /// From the word to the end of what follows it, written as it should be or not.
    pub span: TextSpan,
}

/// The `CONFIG` and `CREDENTIALS` clauses of the statements of `text` that create or
/// alter a pipeline.
pub fn find_pipeline_secrets(text: &str) -> Vec<SecretClause> {
    let mut found = Vec::new();
    for statement in split_statements(text) {
        let Some(tokens) = read_tokens(text, statement.span) else {
            continue;
        };
        let mut words = tokens.iter().filter_map(|token| token.word.as_deref());
        let is_pipeline = matches!(words.next(), Some("CREATE" | "ALTER"))
            && words.find(|word| !matches!(*word, "OR" | "REPLACE" | "AGGREGATOR"))
                == Some("PIPELINE");
        if !is_pipeline {
            continue;
        }
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            let word = match token.word.as_deref() {
                Some("INTO") => break,
                Some("CONFIG") => "CONFIG",
                Some("CREDENTIALS") => "CREDENTIALS",
                _ => {
                    at += 1;
                    continue;
                }
            };
            let mut end = token.span.end;
            at += 1;
            while let Some(next) = tokens.get(at).filter(|next| {
                next.token != Token::SemiColon
                    && !next
                        .word
                        .as_deref()
                        .is_some_and(|word| PIPELINE_CLAUSES.contains(&word))
            }) {
                end = next.span.end;
                at += 1;
            }
            found.push(SecretClause {
                word,
                span: TextSpan::new(token.span.start, end),
            });
        }
    }
    found
}

struct Reader<'t> {
    text: &'t str,
    tokens: Vec<Tok>,
    at: usize,
    /// Where the statement's place ends when nothing follows it.
    reach_end: usize,
}

const STEP_ENDS: [&str; 6] = ["END", "ELSE", "ELSIF", "ELSEIF", "EXCEPTION", "WHEN"];

impl Reader<'_> {
    fn done(&self) -> bool {
        self.at >= self.tokens.len()
    }

    fn word_at(&self, index: usize) -> Option<&str> {
        self.tokens.get(index)?.word.as_deref()
    }

    fn word(&self) -> Option<&str> {
        self.word_at(self.at)
    }

    fn is(&self, word: &str) -> bool {
        self.word() == Some(word)
    }

    fn token_is(&self, token: &Token) -> bool {
        self.tokens
            .get(self.at)
            .is_some_and(|found| found.token == *token)
    }

    fn start(&self) -> usize {
        self.tokens
            .get(self.at)
            .map_or(self.reach_end, |token| token.span.start)
    }

    fn last_end(&self) -> usize {
        self.at
            .checked_sub(1)
            .and_then(|last| self.tokens.get(last))
            .map_or(0, |token| token.span.end)
    }

    fn written(&self, from: usize, to: usize) -> String {
        self.text
            .get(from..to)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The text of the tokens from `from` up to, not with, `to`.
    fn tokens_written(&self, from: usize, to: usize) -> String {
        match (
            self.tokens.get(from),
            to.checked_sub(1).and_then(|last| self.tokens.get(last)),
        ) {
            (Some(first), Some(last)) if from < to => {
                self.written(first.span.start, last.span.end)
            }
            _ => String::new(),
        }
    }

    fn find_query_from(&self, from: usize, to: usize) -> Option<usize> {
        (from..to.min(self.tokens.len())).find_map(|index| {
            matches!(self.word_at(index), Some("SELECT" | "WITH"))
                .then(|| self.tokens[index].span.start)
        })
    }

    /// A name with dots, from `index`: its text and where it is.
    fn read_name_at(&self, index: usize) -> Option<(String, TextSpan, usize)> {
        let first = self.tokens.get(index)?;
        let mut parts = vec![first.ident.clone()?];
        let mut end = first.span.end;
        let mut next = index + 1;
        while self
            .tokens
            .get(next)
            .is_some_and(|dot| dot.token == Token::Period)
        {
            let Some(part) = self
                .tokens
                .get(next + 1)
                .filter(|part| part.ident.is_some())
            else {
                break;
            };
            parts.push(part.ident.clone()?);
            end = part.span.end;
            next += 2;
        }
        Some((parts.join("."), TextSpan::new(first.span.start, end), next))
    }

    fn read_created(&mut self, span: TextSpan) -> Option<Created> {
        if !self.is("CREATE") {
            return None;
        }
        self.at += 1;
        while matches!(
            self.word(),
            Some("OR" | "REPLACE" | "TEMPORARY" | "EXTERNAL" | "AGGREGATOR")
        ) {
            self.at += 1;
        }
        let kind = match self.word()? {
            "PROCEDURE" => Some(RoutineKind::Procedure),
            "FUNCTION" => Some(RoutineKind::Function),
            "PIPELINE" => None,
            _ => return None,
        };
        self.at += 1;
        if kind.is_none() && self.is("IF") {
            self.at += 3;
        }
        let (name, name_at, next) = self.read_name_at(self.at)?;
        self.at = next;
        let reach = TextSpan::new(span.start, self.reach_end);
        Some(match kind {
            Some(kind) => {
                Created::Routine(self.read_routine(kind, name, name_at, span, reach))
            }
            None => Created::Pipeline(self.read_pipeline(name, name_at, span, reach)),
        })
    }

    fn read_routine(
        &mut self,
        kind: RoutineKind,
        name: String,
        name_at: TextSpan,
        span: TextSpan,
        reach: TextSpan,
    ) -> Routine {
        let parameters = match self.token_is(&Token::LParen) {
            true => self.read_parameters(),
            false => Vec::new(),
        };
        let mut returns = None;
        while !self.done() && !self.is("AS") {
            if self.is("RETURNS") {
                self.at += 1;
                let from = self.at;
                while !self.done()
                    && !matches!(
                        self.word(),
                        Some("AS" | "DETERMINISTIC" | "AUTHORIZE" | "DEFINER")
                    )
                {
                    self.skip_token();
                }
                let written = self.tokens_written(from, self.at);
                returns = Some(write_type(&written));
            } else {
                self.skip_token();
            }
        }
        let body = match self.is("AS") {
            true => {
                self.at += 1;
                self.read_body()
            }
            false => None,
        };
        Routine {
            kind,
            name,
            name_at,
            span,
            reach,
            parameters,
            returns,
            body,
        }
    }

    /// One token, or a whole parenthesis.
    fn skip_token(&mut self) {
        if self.token_is(&Token::LParen) {
            let mut depth = 0usize;
            while !self.done() {
                match self.tokens[self.at].token {
                    Token::LParen => depth += 1,
                    Token::RParen => depth = depth.saturating_sub(1),
                    _ => {}
                }
                self.at += 1;
                if depth == 0 {
                    break;
                }
            }
        } else {
            self.at += 1;
        }
    }

    fn read_parameters(&mut self) -> Vec<Declared> {
        self.at += 1;
        let mut parameters = Vec::new();
        while !self.done() {
            if self.token_is(&Token::RParen) {
                self.at += 1;
                break;
            }
            if self.token_is(&Token::Comma) {
                self.at += 1;
                continue;
            }
            let from = self.at;
            let mut depth = 0usize;
            let mut to = from;
            while let Some(token) = self.tokens.get(to) {
                match token.token {
                    Token::LParen => depth += 1,
                    Token::RParen if depth == 0 => break,
                    Token::RParen => depth -= 1,
                    Token::Comma if depth == 0 => break,
                    _ => {}
                }
                to += 1;
            }
            parameters.push(self.read_declared(from, to, DeclaredRole::Parameter));
            self.at = to;
        }
        parameters
    }

    /// `name type [DEFAULT | = | := value]` in the tokens from `from` up to `to`.
    fn read_declared(&self, from: usize, to: usize, role: DeclaredRole) -> Declared {
        let first = &self.tokens[from];
        let name = first
            .ident
            .clone()
            .unwrap_or_else(|| self.written(first.span.start, first.span.end));
        let mut depth = 0usize;
        let mut split = to;
        for index in from + 1..to {
            match self.tokens[index].token {
                Token::LParen => depth += 1,
                Token::RParen => depth = depth.saturating_sub(1),
                Token::Eq | Token::Assignment if depth == 0 => {
                    split = index;
                    break;
                }
                _ if depth == 0 && self.word_at(index) == Some("DEFAULT") => {
                    split = index;
                    break;
                }
                _ => {}
            }
        }
        let data_type = self.tokens_written(from + 1, split);
        let value = self.tokens_written(split + 1, to);
        let last_end = self.tokens[to.max(from + 1) - 1].span.end;
        Declared {
            name,
            at: first.span,
            span: TextSpan::new(first.span.start, last_end),
            role,
            data_type: (!data_type.is_empty()).then(|| write_type(&data_type)),
            value: (!value.is_empty()).then_some(value),
            value_from: (split < to).then(|| self.tokens[split].span.end),
            query_from: self.find_query_from(split + 1, to),
            reach_end: self
                .tokens
                .get(to)
                .map_or(self.reach_end, |next| next.span.start),
        }
    }

    fn read_body(&mut self) -> Option<Step> {
        if self.is("REMOTE") {
            return None;
        }
        let start = self.start();
        if matches!(self.word(), Some("DECLARE" | "BEGIN"))
            || self.token_is(&Token::ShiftLeft)
        {
            return Some(self.read_step());
        }
        let children = self.read_steps();
        Some(Step {
            kind: StepKind::Block { label: None },
            span: TextSpan::new(start, self.last_end().max(start)),
            head: TextSpan::new(start, start),
            reach_end: self.reach_end,
            query_from: None,
            declared: Vec::new(),
            body_from: start,
            inner_from: start,
            children,
        })
    }

    fn read_label(&mut self) -> Option<String> {
        if !self.token_is(&Token::ShiftLeft) {
            return None;
        }
        self.at += 1;
        let label = self
            .tokens
            .get(self.at)
            .and_then(|token| token.ident.clone());
        while !self.done() && !self.token_is(&Token::ShiftRight) {
            self.at += 1;
        }
        self.at += 1;
        label
    }

    fn read_steps(&mut self) -> Vec<Step> {
        let mut steps = Vec::new();
        loop {
            while self.token_is(&Token::SemiColon) {
                self.at += 1;
            }
            if self.done() || self.word().is_some_and(|word| STEP_ENDS.contains(&word))
            {
                break;
            }
            let before = self.at;
            steps.push(self.read_step());
            if self.at == before {
                self.at += 1;
            }
        }
        steps
    }

    fn read_step(&mut self) -> Step {
        let start = self.start();
        let label = self.read_label();
        let mut step = match self.word() {
            Some("IF") => self.read_if(),
            Some("LOOP" | "WHILE" | "FOR") => self.read_loop(),
            Some("CASE") => self.read_case(),
            Some("BEGIN" | "DECLARE") => self.read_block(label),
            Some("DO")
                if matches!(self.word_at(self.at + 1), Some("BEGIN" | "DECLARE")) =>
            {
                self.at += 1;
                self.read_block(label)
            }
            _ => self.read_simple(),
        };
        step.span.start = start;
        step.head.start = start;
        step
    }

    fn read_block(&mut self, label: Option<String>) -> Step {
        let start = self.start();
        let mut declared = Vec::new();
        if self.is("DECLARE") {
            self.at += 1;
            while !self.done() && !self.is("BEGIN") {
                let from = self.at;
                let mut depth = 0usize;
                let mut to = from;
                while let Some(token) = self.tokens.get(to) {
                    match token.token {
                        Token::LParen => depth += 1,
                        Token::RParen => depth = depth.saturating_sub(1),
                        Token::SemiColon if depth == 0 => break,
                        _ if depth == 0 && token.word.as_deref() == Some("BEGIN") => {
                            break;
                        }
                        _ => {}
                    }
                    to += 1;
                }
                if to > from {
                    declared.push(self.read_declared(from, to, DeclaredRole::Variable));
                }
                self.at = to;
                if self.token_is(&Token::SemiColon) || to == from {
                    self.at += 1;
                }
            }
        }
        let mut body_from = usize::MAX;
        let mut children = Vec::new();
        if self.is("BEGIN") {
            body_from = self.start();
            self.at += 1;
            children = self.read_steps();
            if self.is("EXCEPTION") {
                self.at += 1;
                children.extend(self.read_handlers());
            }
            if self.is("END") {
                self.at += 1;
                let closes_label = label.as_deref().is_some_and(|label| {
                    self.tokens
                        .get(self.at)
                        .and_then(|token| token.ident.as_deref())
                        .is_some_and(|found| found.eq_ignore_ascii_case(label))
                });
                if closes_label {
                    self.at += 1;
                }
            }
        }
        let end = self.last_end().max(start);
        Step {
            kind: StepKind::Block { label },
            span: TextSpan::new(start, end),
            head: TextSpan::new(start, start),
            reach_end: self.start(),
            query_from: None,
            declared,
            body_from,
            inner_from: start,
            children,
        }
    }

    fn read_handlers(&mut self) -> Vec<Step> {
        let mut handlers = Vec::new();
        while self.is("WHEN") {
            let start = self.start();
            self.at += 1;
            let from = self.at;
            let head_end = self.skip_until("THEN");
            let conditions = self.tokens_written(from, self.at);
            let head = TextSpan::new(start, head_end.max(start));
            if self.is("THEN") {
                self.at += 1;
            }
            let body_from = self.last_end();
            let children = self.read_steps();
            handlers.push(Step {
                kind: StepKind::OnError { conditions },
                span: TextSpan::new(start, self.last_end().max(start)),
                head,
                reach_end: self.start(),
                query_from: None,
                declared: Vec::new(),
                body_from,
                inner_from: start,
                children,
            });
        }
        handlers
    }

    /// Up to the word `stop` outside a `CASE` expression, which is left; where the
    /// tokens before it end.
    fn skip_until(&mut self, stop: &str) -> usize {
        let mut cases = 0usize;
        while !self.done() {
            match self.word() {
                Some(word) if word == stop && cases == 0 => break,
                Some("CASE") => cases += 1,
                Some("END") => cases = cases.saturating_sub(1),
                _ => {}
            }
            self.at += 1;
        }
        self.last_end()
    }

    fn read_if(&mut self) -> Step {
        let start = self.start();
        self.at += 1;
        let inner_from = self.start();
        let from = self.at;
        let head_end = self.skip_until("THEN");
        let condition = self.tokens_written(from, self.at);
        let head = TextSpan::new(start, head_end.max(start));
        if self.is("THEN") {
            self.at += 1;
        }
        let body_from = self.last_end();
        let mut children = self.read_steps();
        loop {
            let marker_start = self.start();
            match self.word() {
                Some("ELSIF" | "ELSEIF") => {
                    self.at += 1;
                    let inner_from = self.start();
                    let from = self.at;
                    let end = self.skip_until("THEN");
                    let condition = self.tokens_written(from, self.at);
                    if self.is("THEN") {
                        self.at += 1;
                    }
                    children.push(Step {
                        inner_from,
                        body_from: self.last_end(),
                        ..marker(
                            StepKind::ElseIf { condition },
                            TextSpan::new(marker_start, end.max(marker_start)),
                            self.start(),
                        )
                    });
                    children.extend(self.read_steps());
                }
                Some("ELSE") => {
                    self.at += 1;
                    children.push(marker(
                        StepKind::Else,
                        TextSpan::new(marker_start, self.last_end()),
                        self.start(),
                    ));
                    children.extend(self.read_steps());
                }
                _ => break,
            }
        }
        if self.is("END") && self.word_at(self.at + 1) == Some("IF") {
            self.at += 2;
        }
        Step {
            kind: StepKind::If { condition },
            span: TextSpan::new(start, self.last_end().max(start)),
            head,
            reach_end: self.start(),
            query_from: None,
            declared: Vec::new(),
            body_from,
            inner_from,
            children,
        }
    }

    fn read_loop(&mut self) -> Step {
        let start = self.start();
        let mut variable = None;
        let kind_word = self.word().unwrap_or_default().to_string();
        let from = self.at + 1;
        let head_end = match kind_word.as_str() {
            "LOOP" => {
                self.at += 1;
                self.last_end()
            }
            _ => {
                self.at += 1;
                self.skip_until("LOOP")
            }
        };
        let head = TextSpan::new(start, head_end.max(start));
        let inner_from = self
            .tokens
            .get(from)
            .map_or(head.end, |token| token.span.start);
        let header = self.tokens_written(from, self.at);
        let kind = match kind_word.as_str() {
            "WHILE" => StepKind::RepeatWhile { condition: header },
            "FOR" => {
                let name = self
                    .tokens
                    .get(from)
                    .and_then(|token| token.ident.clone())
                    .unwrap_or_default();
                if let Some(token) = self.tokens.get(from) {
                    let looped = match self.word_at(from + 1) {
                        Some("IN") => self.tokens_written(from + 2, self.at),
                        _ => String::new(),
                    };
                    variable = Some(Declared {
                        name: name.clone(),
                        at: token.span,
                        span: token.span,
                        role: DeclaredRole::LoopVariable,
                        data_type: None,
                        value: (!looped.is_empty()).then_some(looped),
                        value_from: None,
                        query_from: None,
                        reach_end: token.span.end,
                    });
                }
                StepKind::ForEach { variable: name }
            }
            _ => StepKind::Repeat,
        };
        if self.is("LOOP") {
            self.at += 1;
        }
        let body_from = self.last_end();
        let children = self.read_steps();
        if self.is("END") && self.word_at(self.at + 1) == Some("LOOP") {
            self.at += 2;
            let is_label = self.tokens.get(self.at).is_some_and(|token| {
                token.ident.is_some()
                    && self
                        .tokens
                        .get(self.at + 1)
                        .is_none_or(|next| next.token == Token::SemiColon)
            });
            if is_label {
                self.at += 1;
            }
        }
        Step {
            kind,
            span: TextSpan::new(start, self.last_end().max(start)),
            head,
            reach_end: self.start(),
            query_from: None,
            declared: variable.into_iter().collect(),
            body_from,
            inner_from,
            children,
        }
    }

    fn read_case(&mut self) -> Step {
        let start = self.start();
        self.at += 1;
        let inner_from = self.start();
        let from = self.at;
        let head_end = self.skip_until("WHEN");
        let operand = self.tokens_written(from, self.at);
        let head = TextSpan::new(start, head_end.max(start));
        let body_from = self.start();
        let mut children = Vec::new();
        loop {
            let marker_start = self.start();
            match self.word() {
                Some("WHEN") => {
                    self.at += 1;
                    let inner_from = self.start();
                    let from = self.at;
                    let end = self.skip_until("THEN");
                    let value = self.tokens_written(from, self.at);
                    if self.is("THEN") {
                        self.at += 1;
                    }
                    children.push(Step {
                        inner_from,
                        body_from: self.last_end(),
                        ..marker(
                            StepKind::When { value },
                            TextSpan::new(marker_start, end.max(marker_start)),
                            self.start(),
                        )
                    });
                    children.extend(self.read_steps());
                }
                Some("ELSE") => {
                    self.at += 1;
                    children.push(marker(
                        StepKind::Else,
                        TextSpan::new(marker_start, self.last_end()),
                        self.start(),
                    ));
                    children.extend(self.read_steps());
                }
                _ => break,
            }
        }
        if self.is("END") && self.word_at(self.at + 1) == Some("CASE") {
            self.at += 2;
        }
        Step {
            kind: StepKind::Case { operand },
            span: TextSpan::new(start, self.last_end().max(start)),
            head,
            reach_end: self.start(),
            query_from: None,
            declared: Vec::new(),
            body_from,
            inner_from,
            children,
        }
    }

    fn read_simple(&mut self) -> Step {
        let from = self.at;
        let mut depth = 0i32;
        let mut cases = 0usize;
        while let Some(token) = self.tokens.get(self.at) {
            match (&token.token, token.word.as_deref()) {
                (Token::SemiColon, _) if depth <= 0 => break,
                (Token::LParen, _) => depth += 1,
                (Token::RParen, _) => depth -= 1,
                (_, Some("CASE")) => cases += 1,
                (_, Some("END")) if cases > 0 => cases -= 1,
                (_, Some("END")) if depth <= 0 => break,
                (_, Some("ELSE" | "ELSIF" | "ELSEIF" | "EXCEPTION"))
                    if cases == 0 && depth <= 0 =>
                {
                    break;
                }
                _ => {}
            }
            self.at += 1;
        }
        let to = self.at.max(from + 1).min(self.tokens.len());
        self.at = to;
        let span =
            TextSpan::new(self.tokens[from].span.start, self.tokens[to - 1].span.end);
        Step {
            kind: self.classify(from, to),
            span,
            head: span,
            reach_end: self
                .tokens
                .get(to)
                .map_or(self.reach_end, |next| next.span.start),
            query_from: self.find_query_from(from, to),
            declared: Vec::new(),
            body_from: span.start,
            inner_from: span.start,
            children: Vec::new(),
        }
    }

    fn classify(&self, from: usize, to: usize) -> StepKind {
        let name_after = |index: usize| {
            self.read_name_at(index)
                .map(|(name, _, _)| name)
                .unwrap_or_default()
        };
        let first = self.word_at(from).unwrap_or_default();
        match first {
            "ECHO" => match self.word_at(from + 1) {
                Some("SELECT" | "WITH") => StepKind::SendRows,
                _ if self
                    .tokens
                    .get(from + 1)
                    .is_some_and(|t| t.token == Token::LParen) =>
                {
                    StepKind::SendRows
                }
                _ => StepKind::Call {
                    name: name_after(from + 1),
                },
            },
            "CALL" => StepKind::Call {
                name: name_after(from + 1),
            },
            "INSERT" | "REPLACE" => {
                let into =
                    (from..to).find(|index| self.word_at(*index) == Some("INTO"));
                match into {
                    Some(into) => StepKind::Insert {
                        table: name_after(into + 1),
                    },
                    None => other(first),
                }
            }
            "UPDATE" => {
                let skip = usize::from(matches!(
                    self.word_at(from + 1),
                    Some("IGNORE" | "LOW_PRIORITY")
                ));
                StepKind::Update {
                    table: name_after(from + 1 + skip),
                }
            }
            "DELETE" => {
                let source =
                    (from..to).find(|index| self.word_at(*index) == Some("FROM"));
                match source {
                    Some(source) => StepKind::Delete {
                        table: name_after(source + 1),
                    },
                    None => other(first),
                }
            }
            "SELECT" | "WITH" => StepKind::Query,
            "RETURN" => StepKind::Return {
                value: self.tokens_written(from + 1, to),
            },
            "EXIT" => StepKind::Leave,
            "CONTINUE" => StepKind::Next,
            "RAISE" => StepKind::Raise,
            _ => match self.is_assignment(from, to) {
                Some(target) => StepKind::Set { target },
                None => other(first),
            },
        }
    }

    /// `name`, `name.field` or `name[i]`, then `=`, `:=` or `+=` and its kin; the target.
    fn is_assignment(&self, from: usize, to: usize) -> Option<String> {
        self.tokens.get(from)?.ident.as_ref()?;
        let mut index = from + 1;
        loop {
            match self.tokens.get(index).map(|token| &token.token) {
                Some(Token::Period) if self.tokens.get(index + 1)?.ident.is_some() => {
                    index += 2;
                }
                Some(Token::LBracket) => {
                    while self.tokens.get(index)?.token != Token::RBracket {
                        index += 1;
                    }
                    index += 1;
                }
                _ => break,
            }
        }
        let operator = &self.tokens.get(index)?.token;
        let assigns = match operator {
            Token::Eq | Token::Assignment => true,
            Token::Plus | Token::Minus | Token::Mul | Token::Div | Token::Mod => self
                .tokens
                .get(index + 1)
                .is_some_and(|next| next.token == Token::Eq),
            _ => false,
        };
        (assigns && index < to).then(|| self.tokens_written(from, index))
    }

    fn read_pipeline(
        &mut self,
        name: String,
        name_at: TextSpan,
        span: TextSpan,
        reach: TextSpan,
    ) -> Pipeline {
        let mut pipeline = Pipeline {
            name,
            name_at,
            span,
            reach,
            source: None,
            options: Vec::new(),
            target: None,
        };
        let at_load_data = |reader: &Reader| {
            reader.is("LOAD") && reader.word_at(reader.at + 1) == Some("DATA")
        };
        while !self.done() && !at_load_data(self) {
            self.at += 1;
        }
        self.at += 2;
        if self.is("LOCAL") {
            self.at += 1;
        }
        pipeline.source = self.read_source();
        let mut depth = 0usize;
        while let Some(token) = self.tokens.get(self.at) {
            match token.token {
                Token::LParen => depth += 1,
                Token::RParen => depth = depth.saturating_sub(1),
                _ => {}
            }
            if depth > 0 {
                self.at += 1;
                continue;
            }
            match self.word() {
                Some("CONFIG" | "CREDENTIALS") => {
                    self.at += 1;
                    if self.string_at(self.at).is_some() {
                        self.at += 1;
                    }
                }
                Some("INTO") => {
                    if let Some(target) = self.read_target() {
                        pipeline.target = Some(target);
                    }
                }
                _ => match self.read_option() {
                    Some(option) => pipeline.options.push(option),
                    None => self.at += 1,
                },
            }
        }
        pipeline
    }

    fn string_at(&self, index: usize) -> Option<&str> {
        match &self.tokens.get(index)?.token {
            Token::SingleQuotedString(value) | Token::DoubleQuotedString(value) => {
                Some(value)
            }
            _ => None,
        }
    }

    fn read_source(&mut self) -> Option<PipelineSource> {
        let first = self.tokens.get(self.at)?;
        let start = first.span.start;
        let mut kind = first.ident.clone()?.to_lowercase();
        self.at += 1;
        if kind == "link" {
            let linked = self.tokens.get(self.at)?.ident.clone()?;
            kind = format!("link {linked}");
            self.at += 1;
        }
        let location = self.string_at(self.at)?.to_string();
        let end = self.tokens[self.at].span.end;
        self.at += 1;
        Some(PipelineSource {
            kind,
            location,
            span: TextSpan::new(start, end),
        })
    }

    fn read_target(&mut self) -> Option<PipelineTarget> {
        let start = self.start();
        self.at += 1;
        let kind = match self.word() {
            Some("TABLE") => TargetKind::Table,
            Some("PROCEDURE") => TargetKind::Procedure,
            _ => return None,
        };
        self.at += 1;
        let (name, name_at, next) = self.read_name_at(self.at)?;
        self.at = next;
        Some(PipelineTarget {
            kind,
            name,
            name_at,
            span: TextSpan::new(start, name_at.end),
        })
    }

    fn read_option(&mut self) -> Option<PipelineOption> {
        let start = self.start();
        let number =
            |reader: &Reader, index: usize| match &reader.tokens.get(index)?.token {
                Token::Number(value, _) => Some(value.clone()),
                _ => None,
            };
        let numbered = [
            ("BATCH_INTERVAL", PipelineOptionKind::BatchInterval),
            (
                "MAX_PARTITIONS_PER_BATCH",
                PipelineOptionKind::MaxPartitionsPerBatch,
            ),
            (
                "MAX_RETRIES_PER_BATCH_PARTITION",
                PipelineOptionKind::MaxRetriesPerBatchPartition,
            ),
            (
                "MAX_OFFSETS_PER_BATCH_PARTITION",
                PipelineOptionKind::MaxOffsetsPerBatchPartition,
            ),
        ];
        let word = self.word()?;
        if let Some((_, kind)) = numbered.iter().find(|(spelled, _)| *spelled == word) {
            let value = number(self, self.at + 1)?;
            let end = self.tokens[self.at + 1].span.end;
            self.at += 2;
            return Some(PipelineOption {
                kind: *kind,
                value,
                span: TextSpan::new(start, end),
            });
        }
        match (word, self.word_at(self.at + 1)) {
            ("RESOURCE", Some("POOL")) => {
                let pool = self.tokens.get(self.at + 2)?;
                let option = PipelineOption {
                    kind: PipelineOptionKind::ResourcePool,
                    value: pool.ident.clone()?,
                    span: TextSpan::new(start, pool.span.end),
                };
                self.at += 3;
                Some(option)
            }
            ("ENABLE" | "DISABLE", Some("OUT_OF_ORDER")) => {
                let end = self.tokens.get(self.at + 2)?.span.end;
                let on = word == "ENABLE";
                self.at += 3;
                Some(PipelineOption {
                    kind: PipelineOptionKind::OutOfOrderOptimization,
                    value: if on { "on" } else { "off" }.to_string(),
                    span: TextSpan::new(start, end),
                })
            }
            ("WITH", Some("TRANSFORM")) => {
                self.at += 2;
                let open = self.at;
                let mut program = String::new();
                let mut strings = 0;
                while let Some(token) = self.tokens.get(self.at) {
                    if let Some(text) = self.string_at(self.at) {
                        strings += 1;
                        if strings == 2 {
                            program = text.to_string();
                        }
                    }
                    self.at += 1;
                    if token.token == Token::RParen {
                        break;
                    }
                }
                (self.at > open).then(|| PipelineOption {
                    kind: PipelineOptionKind::Transform,
                    value: program,
                    span: TextSpan::new(start, self.last_end()),
                })
            }
            _ => None,
        }
    }
}

fn other(word: &str) -> StepKind {
    StepKind::Other {
        word: word.to_lowercase(),
    }
}

fn marker(kind: StepKind, head: TextSpan, reach_end: usize) -> Step {
    Step {
        kind,
        span: head,
        head,
        reach_end,
        query_from: None,
        declared: Vec::new(),
        body_from: head.start,
        inner_from: head.start,
        children: Vec::new(),
    }
}

/// A type as the catalogue spells it: lower case, unless it holds a quoted value.
fn write_type(written: &str) -> String {
    match written.contains(['\'', '"']) {
        true => written.to_string(),
        false => written.to_lowercase(),
    }
}
