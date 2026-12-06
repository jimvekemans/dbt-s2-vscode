//! Folds from the words, brackets and Jinja tags of a template, never from a parse,
//! so a half-typed text folds like a finished one up to its first unclosed bracket.

use s2_draft::{BlockRole, Closing, JinjaTag, TagKind};

use crate::lexer::{Lexeme, LexemeKind, lex_template, pair_brackets};
use crate::{Fold, FoldKind};

/// Words that start a clause; a clause folds when it hides at least two lines.
const CLAUSE_WORDS: &[&str] = &[
    "select", "from", "where", "group", "having", "order", "qualify", "window", "limit",
];

/// Words that end a clause without starting one.
const SET_WORDS: &[&str] = &["union", "intersect", "except", "minus"];

/// Brackets and `case … end` over several lines, clauses, Jinja blocks and their
/// `elif`/`else` parts, Jinja tags over several lines, comments, and each statement of
/// a file with more than one. One fold per first line, the largest.
pub fn gather_folds(template: &str) -> Vec<Fold> {
    let (lexemes, tags) = lex_template(template);
    let lines = Lines::new(template);
    let partners = pair_brackets(&lexemes);
    let depths = measure_depths(&lexemes, &partners);
    let mut folds = Vec::new();
    folds.extend(fold_brackets(&lexemes, &partners, &lines));
    folds.extend(fold_cases(template, &lexemes, &depths, &lines));
    folds.extend(
        ClauseFolder::new(template, &lines)
            .fold_all(&lexemes, &tags, &depths, &partners),
    );
    folds.extend(fold_blocks(&tags, &lines));
    folds.extend(fold_tags(template, &tags, &lines));
    folds.extend(fold_comments(template, &lexemes, &lines));
    folds.extend(fold_statements(&lexemes, &lines));
    folds.sort_by_key(|fold| (fold.first_line, std::cmp::Reverse(fold.last_line)));
    folds.dedup_by_key(|fold| fold.first_line);
    folds
}

struct Lines {
    starts: Vec<usize>,
}

impl Lines {
    fn new(text: &str) -> Lines {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        Lines { starts }
    }

    fn line_of(&self, offset: usize) -> u32 {
        (self.starts.partition_point(|&start| start <= offset) - 1) as u32
    }

    /// The line of the last character of a span.
    fn last_line_of(&self, lexeme: &Lexeme) -> u32 {
        self.line_of(lexeme.at.end.saturating_sub(1).max(lexeme.at.start))
    }

    fn column_of(&self, offset: usize) -> usize {
        offset - self.starts[self.line_of(offset) as usize]
    }

    fn start_of(&self, line: u32) -> usize {
        self.starts[line as usize]
    }
}

fn code_fold(first_line: u32, last_line: u32) -> Option<Fold> {
    (last_line > first_line).then_some(Fold {
        first_line,
        last_line,
        kind: FoldKind::Code,
    })
}

/// How many brackets are open before each lexeme.
fn measure_depths(lexemes: &[Lexeme], partners: &[Option<usize>]) -> Vec<usize> {
    let mut open: Vec<usize> = Vec::new();
    let mut depths = Vec::with_capacity(lexemes.len());
    for (index, lexeme) in lexemes.iter().enumerate() {
        depths.push(open.len());
        match (lexeme.kind, partners[index]) {
            (LexemeKind::Open(_), _) => open.push(index),
            (LexemeKind::Close(_), Some(opener)) => {
                if let Some(found) = open.iter().rposition(|&opened| opened == opener) {
                    open.truncate(found);
                }
            }
            _ => {}
        }
    }
    depths
}

/// From the line of the opener to the line before the closer.
fn fold_brackets(
    lexemes: &[Lexeme],
    partners: &[Option<usize>],
    lines: &Lines,
) -> Vec<Fold> {
    lexemes
        .iter()
        .zip(partners)
        .filter(|(lexeme, _)| matches!(lexeme.kind, LexemeKind::Open(_)))
        .filter_map(|(lexeme, partner)| {
            let close = lexemes[(*partner)?].at.start;
            code_fold(
                lines.line_of(lexeme.at.start),
                lines.line_of(close).checked_sub(1)?,
            )
        })
        .collect()
}

fn fold_cases(
    template: &str,
    lexemes: &[Lexeme],
    depths: &[usize],
    lines: &Lines,
) -> Vec<Fold> {
    let mut folds = Vec::new();
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (lexeme, &depth) in lexemes.iter().zip(depths) {
        if lexeme.is_word(template, "case") {
            open.push((lexeme.at.start, depth));
        } else if lexeme.is_word(template, "end")
            && open.last().is_some_and(|(_, opened)| *opened == depth)
        {
            let (start, _) = open.pop().unwrap_or_default();
            let end_line = lines.line_of(lexeme.at.start);
            folds.extend(
                end_line
                    .checked_sub(1)
                    .and_then(|last| code_fold(lines.line_of(start), last)),
            );
        }
    }
    folds
}

struct OpenClause {
    first_line: u32,
    last_line: u32,
    keyword_column: usize,
    /// How many Jinja blocks were open where the clause starts.
    block_level: usize,
    /// The last line before a Jinja block that opened inside the clause and is still
    /// open: a clause word inside that block ends the clause there.
    before_nested_block: Option<u32>,
}

struct ClauseFolder<'f> {
    template: &'f str,
    lines: &'f Lines,
    /// By bracket depth.
    open: Vec<Option<OpenClause>>,
    block_level: usize,
    folds: Vec<Fold>,
}

impl<'f> ClauseFolder<'f> {
    fn new(template: &'f str, lines: &'f Lines) -> ClauseFolder<'f> {
        ClauseFolder {
            template,
            lines,
            open: Vec::new(),
            block_level: 0,
            folds: Vec::new(),
        }
    }

    fn fold_all(
        mut self,
        lexemes: &[Lexeme],
        tags: &[JinjaTag],
        depths: &[usize],
        partners: &[Option<usize>],
    ) -> Vec<Fold> {
        let mut tags = tags.iter().peekable();
        for (index, lexeme) in lexemes.iter().enumerate() {
            let depth = depths[index];
            match lexeme.kind {
                LexemeKind::Jinja(kind) => {
                    while tags
                        .peek()
                        .is_some_and(|tag| tag.span.start < lexeme.at.start)
                    {
                        tags.next();
                    }
                    let tag =
                        tags.peek().filter(|tag| tag.span.start == lexeme.at.start);
                    match (kind, tag) {
                        (TagKind::Statement, Some(tag)) => self.read_block_tag(tag),
                        (TagKind::Expression, _) => self.extend_open(lexeme),
                        (TagKind::Comment, _) => self.extend_open_by_comment(lexeme),
                        (TagKind::Statement, None) => {}
                    }
                }
                LexemeKind::LineComment | LexemeKind::BlockComment => {
                    self.extend_open_by_comment(lexeme)
                }
                LexemeKind::Semicolon => self.close_from(0),
                LexemeKind::Close(_) if let Some(opener) = partners[index] => {
                    self.close_from(depths[opener] + 1);
                    self.extend_open(lexeme);
                }
                LexemeKind::Word if self.starts_clause(lexemes, index) => {
                    self.close_at(depth);
                    self.open_clause(lexeme, depth);
                }
                LexemeKind::Word
                    if SET_WORDS
                        .iter()
                        .any(|word| lexeme.is_word(self.template, word)) =>
                {
                    self.close_at(depth);
                }
                _ => self.extend_open(lexeme),
            }
        }
        self.close_from(0);
        self.folds
    }

    fn starts_clause(&self, lexemes: &[Lexeme], index: usize) -> bool {
        let lexeme = &lexemes[index];
        let Some(word) = CLAUSE_WORDS
            .iter()
            .find(|word| lexeme.is_word(self.template, word))
        else {
            return false;
        };
        let next_is_by = lexemes
            .get(index + 1)
            .is_some_and(|next| next.is_word(self.template, "by"));
        let after_distinct =
            index > 0 && lexemes[index - 1].is_word(self.template, "distinct");
        match *word {
            "group" | "order" => next_is_by,
            "from" => !after_distinct,
            _ => true,
        }
    }

    fn open_clause(&mut self, lexeme: &Lexeme, depth: usize) {
        if self.open.len() <= depth {
            self.open.resize_with(depth + 1, || None);
        }
        let line = self.lines.line_of(lexeme.at.start);
        self.open[depth] = Some(OpenClause {
            first_line: line,
            last_line: line,
            keyword_column: self.lines.column_of(lexeme.at.start),
            block_level: self.block_level,
            before_nested_block: None,
        });
    }

    fn extend_open(&mut self, lexeme: &Lexeme) {
        let line = self.lines.last_line_of(lexeme);
        for clause in self.open.iter_mut().flatten() {
            clause.last_line = clause.last_line.max(line);
        }
    }

    /// A comment belongs to a clause when it is indented under the clause's word.
    fn extend_open_by_comment(&mut self, lexeme: &Lexeme) {
        let column = self.lines.column_of(lexeme.at.start);
        let line = self.lines.last_line_of(lexeme);
        for clause in self.open.iter_mut().flatten() {
            if column > clause.keyword_column {
                clause.last_line = clause.last_line.max(line);
            }
        }
    }

    fn read_block_tag(&mut self, tag: &JinjaTag) {
        if tag.closing == Closing::Unclosed {
            return;
        }
        let parts_block = matches!(tag.block_word.as_deref(), Some("elif" | "else"));
        match tag.block_role {
            BlockRole::Opens => {
                let level = self.block_level;
                for clause in self.open.iter_mut().flatten() {
                    if clause.block_level == level
                        && clause.before_nested_block.is_none()
                    {
                        clause.before_nested_block = Some(clause.last_line);
                    }
                }
                self.block_level += 1;
            }
            BlockRole::Closes => {
                self.close_inside_block();
                self.block_level = self.block_level.saturating_sub(1);
                let level = self.block_level;
                for clause in self.open.iter_mut().flatten() {
                    if clause.block_level == level {
                        clause.before_nested_block = None;
                    }
                }
            }
            BlockRole::None if parts_block => self.close_inside_block(),
            BlockRole::None => {}
        }
    }

    /// The clauses that started in the block part that ends here.
    fn close_inside_block(&mut self) {
        let level = self.block_level;
        for depth in 0..self.open.len() {
            if self.open[depth]
                .as_ref()
                .is_some_and(|clause| clause.block_level >= level && level > 0)
            {
                self.close_at(depth);
            }
        }
    }

    fn close_from(&mut self, depth: usize) {
        for at in depth..self.open.len() {
            self.close_at(at);
        }
    }

    fn close_at(&mut self, depth: usize) {
        let Some(clause) = self.open.get_mut(depth).and_then(Option::take) else {
            return;
        };
        let last_line = match (
            self.block_level > clause.block_level,
            clause.before_nested_block,
        ) {
            (true, Some(before)) => before,
            _ => clause.last_line,
        };
        if last_line >= clause.first_line + 2 {
            self.folds.extend(code_fold(clause.first_line, last_line));
        }
    }
}

/// Each block to the line before its end; `elif` and `else` end one part and start
/// the next. Blocks that are not closed fold nothing.
fn fold_blocks(tags: &[JinjaTag], lines: &Lines) -> Vec<Fold> {
    let mut folds = Vec::new();
    let mut open: Vec<(&str, u32)> = Vec::new();
    for tag in tags.iter().filter(|tag| tag.closing == Closing::Closed) {
        let line = lines.line_of(tag.span.start);
        let word = tag.block_word.as_deref().unwrap_or_default();
        match tag.block_role {
            BlockRole::Opens => open.push((word, line)),
            BlockRole::Closes => {
                let opened = word.strip_prefix("end").unwrap_or_default();
                let Some(found) = open.iter().rposition(|(block, _)| *block == opened)
                else {
                    continue;
                };
                let (_, part_start) = open[found];
                open.truncate(found);
                folds.extend(
                    line.checked_sub(1)
                        .and_then(|last| code_fold(part_start, last)),
                );
            }
            BlockRole::None => {
                let splits = match word {
                    "elif" => open.last().is_some_and(|(block, _)| *block == "if"),
                    "else" => open
                        .last()
                        .is_some_and(|(block, _)| matches!(*block, "if" | "for")),
                    _ => false,
                };
                if let (true, Some((_, part_start))) = (splits, open.last_mut()) {
                    folds.extend(
                        line.checked_sub(1)
                            .and_then(|last| code_fold(*part_start, last)),
                    );
                    *part_start = line;
                }
            }
        }
    }
    folds
}

/// A closed tag over several lines; a last line holding only its closing brackets and
/// delimiter stays visible.
fn fold_tags(template: &str, tags: &[JinjaTag], lines: &Lines) -> Vec<Fold> {
    tags.iter()
        .filter(|tag| tag.closing == Closing::Closed)
        .filter_map(|tag| {
            let first_line = lines.line_of(tag.span.start);
            let mut last_line = lines.line_of(tag.span.end - 1);
            let last_line_start = lines
                .start_of(last_line)
                .clamp(tag.inner.start, tag.inner.end);
            let last_line_text = &template[last_line_start..tag.inner.end];
            if last_line_text
                .trim()
                .chars()
                .all(|character| matches!(character, ')' | ']' | '}'))
            {
                last_line = last_line.saturating_sub(1);
            }
            let mut fold = code_fold(first_line, last_line)?;
            if tag.kind == TagKind::Comment {
                fold.kind = FoldKind::Comment;
            }
            Some(fold)
        })
        .collect()
}

/// Runs of at least two lines that hold one line comment each, and block comments
/// over several lines.
fn fold_comments(template: &str, lexemes: &[Lexeme], lines: &Lines) -> Vec<Fold> {
    let comment_fold = |first_line, last_line| Fold {
        first_line,
        last_line,
        kind: FoldKind::Comment,
    };
    let mut folds = Vec::new();
    let mut run: Option<(u32, u32)> = None;
    for (index, lexeme) in lexemes.iter().enumerate() {
        let line = lines.line_of(lexeme.at.start);
        let last_line = lines.last_line_of(lexeme);
        let alone = index
            .checked_sub(1)
            .is_none_or(|before| lines.last_line_of(&lexemes[before]) < line)
            && lexemes
                .get(index + 1)
                .is_none_or(|after| lines.line_of(after.at.start) > last_line);
        let line_comment = lexeme.is_comment() && line == last_line && alone;
        match (line_comment, run) {
            (true, Some((first, last))) if last + 1 == line => {
                run = Some((first, line))
            }
            (true, _) => {
                folds.extend(
                    run.filter(|(first, last)| last > first)
                        .map(|(first, last)| comment_fold(first, last)),
                );
                run = Some((line, line));
            }
            (false, _) => {
                folds.extend(
                    run.take()
                        .filter(|(first, last)| last > first)
                        .map(|(first, last)| comment_fold(first, last)),
                );
            }
        }
        if lexeme.kind == LexemeKind::BlockComment && last_line > line {
            let closing_alone =
                template[lines.start_of(last_line)..lexeme.at.end].trim() == "*/";
            let last = last_line - u32::from(closing_alone);
            if last > line {
                folds.push(comment_fold(line, last));
            }
        }
    }
    folds.extend(
        run.filter(|(first, last)| last > first)
            .map(|(first, last)| comment_fold(first, last)),
    );
    folds
}

/// Each statement over several lines, when there is more than one.
fn fold_statements(lexemes: &[Lexeme], lines: &Lines) -> Vec<Fold> {
    let mut statements: Vec<(u32, u32)> = Vec::new();
    let mut current: Option<(u32, u32)> = None;
    for lexeme in lexemes.iter().filter(|lexeme| !lexeme.is_comment()) {
        if lexeme.kind == LexemeKind::Semicolon {
            statements.extend(current.take());
            continue;
        }
        let last = lines.last_line_of(lexeme);
        current = match current {
            Some((first, _)) => Some((first, last)),
            None => Some((lines.line_of(lexeme.at.start), last)),
        };
    }
    statements.extend(current);
    if statements.len() < 2 {
        return Vec::new();
    }
    statements
        .into_iter()
        .filter_map(|(first, last)| code_fold(first, last))
        .collect()
}
