//! The skeleton of a prefix: what the parser needs to decide the next keyword. Every
//! construct still open at the cursor keeps its clause words; finished parts become
//! the smallest stubs that keep the clauses in order; the innermost unfinished element
//! is kept whole, its finished parenthesised parts shrunk.

use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::{Location, Span, Token, TokenWithSpan};

const STUB_NAME: &str = "s2_stub";

/// What the cursor is in, for counting where the skeleton changes the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CursorContext {
    CteList,
    SelectList,
    From,
    Condition,
    GroupOrOrderBy,
    OtherClause,
    QueryStart,
    FunctionOrList,
    KeywordParens,
    Case,
}

pub struct Skeleton {
    pub tokens: Vec<TokenWithSpan>,
    pub context: CursorContext,
}

/// `tokens` are the significant tokens of one statement up to the cursor.
pub fn prepare_skeleton(tokens: &[TokenWithSpan]) -> Skeleton {
    let root = build_tree(tokens);
    let mut builder = Builder {
        out: Vec::new(),
        context: CursorContext::QueryStart,
    };
    builder.emit_query(&root);
    let mut column = 1;
    let tokens = builder
        .out
        .into_iter()
        .map(|token| {
            let width = token.to_string().chars().count() as u64;
            let span =
                Span::new(Location::new(1, column), Location::new(1, column + width));
            column += width + 1;
            TokenWithSpan::new(token, span)
        })
        .collect();
    Skeleton {
        tokens,
        context: builder.context,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Paren,
    Case,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closed {
    Yes,
    No,
}

#[derive(Debug)]
enum Node {
    Leaf(Token),
    Group(Group),
}

#[derive(Debug)]
struct Group {
    kind: GroupKind,
    /// The leaf just before the group, e.g. a function name or `in`.
    after: Option<Token>,
    children: Vec<Node>,
    closed: Closed,
}

fn keyword_of(token: &Token) -> Keyword {
    match token {
        Token::Word(word) if word.quote_style.is_none() => word.keyword,
        _ => Keyword::NoKeyword,
    }
}

fn leaf_keyword(node: Option<&Node>) -> Keyword {
    match node {
        Some(Node::Leaf(token)) => keyword_of(token),
        _ => Keyword::NoKeyword,
    }
}

fn build_tree(tokens: &[TokenWithSpan]) -> Vec<Node> {
    let mut stack: Vec<Group> = Vec::new();
    let mut root: Vec<Node> = Vec::new();
    for token in tokens {
        let token = &token.token;
        let open_kind = match (token, keyword_of(token)) {
            (Token::LParen, _) => Some(GroupKind::Paren),
            (_, Keyword::CASE) => Some(GroupKind::Case),
            _ => None,
        };
        if let Some(kind) = open_kind {
            let siblings = stack.last().map_or(&root, |group| &group.children);
            let after = match siblings.last() {
                Some(Node::Leaf(previous)) => Some(previous.clone()),
                _ => None,
            };
            stack.push(Group {
                kind,
                after,
                children: Vec::new(),
                closed: Closed::No,
            });
            continue;
        }
        let closes = match (token, stack.last().map(|group| group.kind)) {
            (Token::RParen, _) => {
                stack.iter().any(|group| group.kind == GroupKind::Paren)
            }
            (_, Some(GroupKind::Case)) => keyword_of(token) == Keyword::END,
            _ => false,
        };
        if closes {
            while let Some(mut group) = stack.pop() {
                let done = match token {
                    Token::RParen => group.kind == GroupKind::Paren,
                    _ => true,
                };
                group.closed = Closed::Yes;
                let parent = match stack.last_mut() {
                    Some(parent) => &mut parent.children,
                    None => &mut root,
                };
                parent.push(Node::Group(group));
                if done {
                    break;
                }
            }
            continue;
        }
        let siblings = match stack.last_mut() {
            Some(group) => &mut group.children,
            None => &mut root,
        };
        siblings.push(Node::Leaf(token.clone()));
    }
    while let Some(group) = stack.pop() {
        let parent = match stack.last_mut() {
            Some(parent) => &mut parent.children,
            None => &mut root,
        };
        parent.push(Node::Group(group));
    }
    root
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClauseKind {
    CteList,
    SelectList,
    From,
    Condition,
    List,
    SetOperation,
    Other,
}

struct Clause {
    kind: ClauseKind,
    start: usize,
    head: usize,
}

const SELECT_MODIFIERS: &[Keyword] = &[
    Keyword::DISTINCT,
    Keyword::ALL,
    Keyword::DISTINCTROW,
    Keyword::HIGH_PRIORITY,
    Keyword::STRAIGHT_JOIN,
    Keyword::SQL_CALC_FOUND_ROWS,
    Keyword::SQL_NO_CACHE,
    Keyword::SQL_BIG_RESULT,
    Keyword::SQL_SMALL_RESULT,
    Keyword::SQL_BUFFER_RESULT,
];

const JOIN_WORDS: &[Keyword] = &[
    Keyword::JOIN,
    Keyword::INNER,
    Keyword::LEFT,
    Keyword::RIGHT,
    Keyword::FULL,
    Keyword::OUTER,
    Keyword::CROSS,
    Keyword::NATURAL,
    Keyword::STRAIGHT_JOIN,
    Keyword::SEMI,
    Keyword::ANTI,
];

/// Where clauses of a query level start: the clause keyword and how many head words.
fn find_clauses(nodes: &[Node]) -> Vec<Clause> {
    let mut clauses = Vec::new();
    let mut position = 0;
    while position < nodes.len() {
        let keyword = leaf_keyword(nodes.get(position));
        let next = leaf_keyword(nodes.get(position + 1));
        let previous =
            leaf_keyword(position.checked_sub(1).and_then(|at| nodes.get(at)));
        let before_previous =
            leaf_keyword(position.checked_sub(2).and_then(|at| nodes.get(at)));
        let found = match keyword {
            Keyword::WITH if position == 0 => Some((
                ClauseKind::CteList,
                1 + usize::from(next == Keyword::RECURSIVE),
            )),
            Keyword::SELECT => {
                let modifiers = nodes[position + 1..]
                    .iter()
                    .take_while(|node| {
                        SELECT_MODIFIERS.contains(&leaf_keyword(Some(node)))
                    })
                    .count();
                Some((ClauseKind::SelectList, 1 + modifiers))
            }
            // Not `is [not] distinct from`.
            Keyword::FROM
                if !(previous == Keyword::DISTINCT
                    && matches!(before_previous, Keyword::IS | Keyword::NOT)) =>
            {
                Some((ClauseKind::From, 1))
            }
            Keyword::WHERE | Keyword::HAVING | Keyword::QUALIFY => {
                Some((ClauseKind::Condition, 1))
            }
            Keyword::GROUP | Keyword::ORDER if next == Keyword::BY => {
                Some((ClauseKind::List, 2))
            }
            Keyword::UNION | Keyword::EXCEPT | Keyword::INTERSECT | Keyword::MINUS => {
                Some((
                    ClauseKind::SetOperation,
                    1 + usize::from(matches!(next, Keyword::ALL | Keyword::DISTINCT)),
                ))
            }
            Keyword::LIMIT
            | Keyword::OFFSET
            | Keyword::WINDOW
            | Keyword::OPTION
            | Keyword::FOR
            | Keyword::INTO
            | Keyword::LOCK => Some((ClauseKind::Other, 1)),
            _ => None,
        };
        match found {
            Some((kind, head)) => {
                clauses.push(Clause {
                    kind,
                    start: position,
                    head,
                });
                position += head;
            }
            None => position += 1,
        }
    }
    clauses
}

fn is_comma(node: &Node) -> bool {
    matches!(node, Node::Leaf(Token::Comma))
}

/// The start of the last comma-separated element, and whether one came before it.
fn split_last_element(nodes: &[Node]) -> (usize, bool) {
    match nodes.iter().rposition(is_comma) {
        Some(comma) => (comma + 1, true),
        None => (0, false),
    }
}

/// The start of the last AND/OR part (the `and` of a `between` does not split), and the
/// operator before it.
fn split_last_conjunct(nodes: &[Node]) -> (usize, Option<Token>) {
    let mut between = false;
    let mut split = (0, None);
    for (position, node) in nodes.iter().enumerate() {
        match leaf_keyword(Some(node)) {
            Keyword::BETWEEN => between = true,
            Keyword::AND if between => between = false,
            Keyword::AND | Keyword::OR => {
                if let Node::Leaf(token) = node {
                    split = (position + 1, Some(token.clone()));
                }
            }
            _ => {}
        }
    }
    split
}

fn find_join_start(nodes: &[Node]) -> Option<usize> {
    let is_join_word = |node: Option<&Node>| JOIN_WORDS.contains(&leaf_keyword(node));
    (0..nodes.len()).rev().find(|&position| {
        is_join_word(nodes.get(position))
            && !is_join_word(position.checked_sub(1).and_then(|at| nodes.get(at)))
    })
}

struct Builder {
    out: Vec<Token>,
    context: CursorContext,
}

impl Builder {
    fn push_word(&mut self, word: &str) {
        self.out.push(Token::make_word(word, None));
    }

    fn push_number(&mut self) {
        self.out.push(Token::Number("1".into(), false));
    }

    fn push_subquery_stub(&mut self) {
        self.out.push(Token::LParen);
        self.push_word("select");
        self.push_number();
        self.out.push(Token::RParen);
    }

    fn emit_query(&mut self, nodes: &[Node]) {
        self.context = CursorContext::QueryStart;
        let clauses = find_clauses(nodes);
        let branch_start = clauses
            .iter()
            .rposition(|clause| clause.kind == ClauseKind::SetOperation);
        let Some(last) = clauses.last() else {
            self.emit_element(nodes);
            return;
        };
        if let Some(at) = branch_start {
            let operation = &clauses[at];
            self.push_word("select");
            self.push_number();
            self.emit_leaves(&nodes[operation.start..operation.start + operation.head]);
        }
        let branch = &clauses[branch_start.map_or(0, |at| at + 1)..];
        let content_end = |index: usize| match clauses.get(index + 1) {
            Some(next) => next.start,
            None => nodes.len(),
        };
        let first_index = branch_start.map_or(0, |at| at + 1);
        // Tokens before the first clause of the branch, e.g. a parenthesised branch.
        let lead_end = branch.first().map_or(nodes.len(), |clause| clause.start);
        let lead_start =
            branch_start.map_or(0, |at| clauses[at].start + clauses[at].head);
        if lead_start < lead_end {
            match branch.is_empty() {
                true => {
                    self.emit_element(&nodes[lead_start..lead_end]);
                    return;
                }
                false => self.emit_shrunk(&nodes[lead_start..lead_end]),
            }
        }
        for (offset, clause) in branch.iter().enumerate() {
            let index = first_index + offset;
            let head = &nodes[clause.start..clause.start + clause.head];
            let content = &nodes[clause.start + clause.head..content_end(index)];
            match std::ptr::eq(clause, last) {
                true => self.emit_current_clause(clause.kind, head, content),
                false => self.emit_finished_clause(clause.kind, head, content),
            }
        }
    }

    fn emit_finished_clause(
        &mut self,
        kind: ClauseKind,
        head: &[Node],
        content: &[Node],
    ) {
        match kind {
            ClauseKind::CteList | ClauseKind::SetOperation => {}
            ClauseKind::SelectList => {
                self.push_word("select");
                self.push_number();
            }
            ClauseKind::From => {
                self.push_word("from");
                self.push_word(STUB_NAME);
            }
            ClauseKind::Condition | ClauseKind::List => {
                self.emit_leaves(head);
                self.push_number();
            }
            ClauseKind::Other => {
                self.emit_leaves(head);
                self.emit_shrunk(content);
            }
        }
    }

    fn emit_current_clause(
        &mut self,
        kind: ClauseKind,
        head: &[Node],
        content: &[Node],
    ) {
        self.emit_leaves(head);
        match kind {
            ClauseKind::CteList => {
                self.context = CursorContext::CteList;
                let (start, finished) = split_last_element(content);
                if finished {
                    self.push_word(STUB_NAME);
                    self.push_word("as");
                    self.push_subquery_stub();
                    self.out.push(Token::Comma);
                }
                self.emit_element(&content[start..]);
            }
            ClauseKind::SelectList | ClauseKind::List => {
                self.context = match kind {
                    ClauseKind::SelectList => CursorContext::SelectList,
                    _ => CursorContext::GroupOrOrderBy,
                };
                self.emit_list_element(content);
            }
            ClauseKind::Condition => {
                self.context = CursorContext::Condition;
                self.emit_conjunct(content);
            }
            ClauseKind::From => {
                self.context = CursorContext::From;
                self.emit_from(content);
            }
            ClauseKind::SetOperation => {
                self.context = CursorContext::QueryStart;
                self.emit_element(content);
            }
            ClauseKind::Other => {
                self.context = CursorContext::OtherClause;
                self.emit_element(content);
            }
        }
    }

    fn emit_list_element(&mut self, nodes: &[Node]) {
        let (start, finished) = split_last_element(nodes);
        if finished {
            self.push_number();
            self.out.push(Token::Comma);
        }
        self.emit_element(&nodes[start..]);
    }

    fn emit_conjunct(&mut self, nodes: &[Node]) {
        let (start, operator) = split_last_conjunct(nodes);
        if let Some(operator) = operator {
            self.push_number();
            self.out.push(operator);
        }
        self.emit_element(&nodes[start..]);
    }

    fn emit_from(&mut self, nodes: &[Node]) {
        let comma = nodes.iter().rposition(is_comma);
        let join = find_join_start(nodes)
            .filter(|&join| comma.is_none_or(|comma| join > comma));
        let segment = match (join, comma) {
            (Some(join), _) => {
                self.push_word(STUB_NAME);
                &nodes[join..]
            }
            (None, Some(comma)) => {
                self.push_word(STUB_NAME);
                self.out.push(Token::Comma);
                &nodes[comma + 1..]
            }
            (None, None) => nodes,
        };
        match segment
            .iter()
            .rposition(|node| leaf_keyword(Some(node)) == Keyword::ON)
        {
            Some(on) => {
                self.emit_shrunk(&segment[..=on]);
                self.context = CursorContext::Condition;
                self.emit_conjunct(&segment[on + 1..]);
            }
            None => self.emit_element(segment),
        }
    }

    /// Kept whole: finished groups shrunk, an open last group continued inside.
    fn emit_element(&mut self, nodes: &[Node]) {
        let (open, finished) = match nodes.last() {
            Some(Node::Group(group)) if group.closed == Closed::No => {
                (Some(group), &nodes[..nodes.len() - 1])
            }
            _ => (None, nodes),
        };
        self.emit_shrunk(finished);
        if let Some(group) = open {
            self.emit_open_group(group);
        }
    }

    fn emit_open_group(&mut self, group: &Group) {
        match group.kind {
            GroupKind::Case => {
                self.push_word("case");
                self.emit_case(&group.children);
            }
            GroupKind::Paren => {
                self.out.push(Token::LParen);
                if starts_query(&group.children) {
                    self.emit_query(&group.children);
                } else if takes_list(group) {
                    self.context = CursorContext::FunctionOrList;
                    let (start, finished) = split_last_element(&group.children);
                    if finished {
                        self.push_number();
                        self.out.push(Token::Comma);
                    }
                    self.emit_conjunct(&group.children[start..]);
                } else {
                    self.context = CursorContext::KeywordParens;
                    self.emit_element(&group.children);
                }
            }
        }
    }

    /// `case [operand] when … then … else …`: the part the cursor is in, after stubs.
    fn emit_case(&mut self, nodes: &[Node]) {
        self.context = CursorContext::Case;
        let is_part = |node: &Node| {
            matches!(
                leaf_keyword(Some(node)),
                Keyword::WHEN | Keyword::THEN | Keyword::ELSE
            )
        };
        let has_operand = nodes.first().is_some_and(|node| !is_part(node));
        let Some(part) = nodes.iter().rposition(is_part) else {
            self.emit_conjunct(nodes);
            return;
        };
        if has_operand {
            self.push_number();
        }
        let whens = nodes[..part]
            .iter()
            .filter(|node| leaf_keyword(Some(node)) == Keyword::WHEN)
            .count();
        // A finished pair stays as a stub: `case when` alone reads differently.
        let (pairs, open_when) = match leaf_keyword(nodes.get(part)) {
            Keyword::WHEN => (usize::from(whens > 0), false),
            Keyword::THEN => (usize::from(whens > 1), true),
            _ => (1, false),
        };
        for _ in 0..pairs {
            self.push_word("when");
            self.push_number();
            self.push_word("then");
            self.push_number();
        }
        if open_when {
            self.push_word("when");
            self.push_number();
        }
        self.emit_leaves(&nodes[part..=part]);
        self.emit_conjunct(&nodes[part + 1..]);
    }

    fn emit_leaves(&mut self, nodes: &[Node]) {
        self.emit_shrunk(nodes);
    }

    fn emit_shrunk(&mut self, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Leaf(token) => self.out.push(token.clone()),
                Node::Group(group) if group.closed == Closed::No => {
                    self.emit_open_group(group)
                }
                Node::Group(group) => self.emit_closed_group(group),
            }
        }
    }

    fn emit_closed_group(&mut self, group: &Group) {
        match group.kind {
            GroupKind::Case => {
                self.push_word("case");
                self.push_word("when");
                self.push_number();
                self.push_word("then");
                self.push_number();
                self.push_word("end");
            }
            GroupKind::Paren if starts_query(&group.children) => {
                self.push_subquery_stub()
            }
            GroupKind::Paren => {
                self.out.push(Token::LParen);
                match takes_list(group) {
                    true => {
                        let end = group
                            .children
                            .iter()
                            .position(is_comma)
                            .unwrap_or(group.children.len());
                        self.emit_shrunk(&group.children[..end]);
                    }
                    false => self.emit_shrunk(&group.children),
                }
                self.out.push(Token::RParen);
            }
        }
    }
}

fn starts_query(children: &[Node]) -> bool {
    matches!(
        leaf_keyword(children.first()),
        Keyword::SELECT | Keyword::WITH
    )
}

/// Parentheses whose words are syntax: their elements are not alike.
const KEYWORD_PARENS: &[Keyword] = &[
    Keyword::OVER,
    Keyword::CAST,
    Keyword::TRY_CAST,
    Keyword::CONVERT,
    Keyword::EXTRACT,
    Keyword::TRIM,
    Keyword::SUBSTRING,
    Keyword::SUBSTR,
    Keyword::POSITION,
    Keyword::OVERLAY,
    Keyword::USING,
    Keyword::WITHIN,
    Keyword::FILTER,
    Keyword::AGAINST,
    Keyword::MATCH,
    Keyword::INTERVAL,
    Keyword::AS,
];

/// A function call, an IN list or a tuple: its elements are alike.
fn takes_list(group: &Group) -> bool {
    let after = group.after.as_ref().map_or(Keyword::NoKeyword, keyword_of);
    !KEYWORD_PARENS.contains(&after)
}

#[cfg(test)]
mod tests {
    use s2_sql::sqlparser::dialect::SingleStoreDialect;
    use s2_sql::sqlparser::tokenizer::Tokenizer;

    use super::*;

    fn skeleton_of(prefix: &str) -> (String, CursorContext) {
        let tokens: Vec<TokenWithSpan> = Tokenizer::new(&SingleStoreDialect {}, prefix)
            .tokenize_with_location()
            .unwrap()
            .into_iter()
            .filter(|token| !matches!(token.token, Token::Whitespace(_)))
            .collect();
        let skeleton = prepare_skeleton(&tokens);
        let text: Vec<String> = skeleton
            .tokens
            .iter()
            .map(|token| token.token.to_string())
            .collect();
        (text.join(" "), skeleton.context)
    }

    #[test]
    fn finished_ctes_and_items_become_stubs() {
        let (text, context) = skeleton_of(
            "with a as (select 1), b as (select 2) select x, y, coalesce(z, 1) + w",
        );
        assert_eq!(text, "select 1 , coalesce ( z ) + w");
        assert_eq!(context, CursorContext::SelectList);
    }

    #[test]
    fn finished_clauses_keep_their_order() {
        let (text, _) = skeleton_of(
            "select a, b from t join u on t.k = u.k where a = 1 and b in (1, 2, 3) group by a, b order by a",
        );
        assert_eq!(text, "select 1 from s2_stub where 1 group by 1 order by a");
    }

    #[test]
    fn between_stays_whole() {
        let (text, context) =
            skeleton_of("select a from t where b = 1 and c between 1 and");
        assert_eq!(text, "select 1 from s2_stub where 1 and c between 1 and");
        assert_eq!(context, CursorContext::Condition);
    }

    #[test]
    fn an_open_case_keeps_its_part() {
        let (text, context) =
            skeleton_of("select case when a = 1 then 'x' when b > 2 and c then");
        assert_eq!(text, "select case when 1 then 1 when 1 then");
        assert_eq!(context, CursorContext::Case);
    }

    #[test]
    fn the_current_join_is_kept() {
        let (text, _) = skeleton_of(
            "select 1 from a join b on a.k = b.k left join c as x on x.k = a.k and x.j",
        );
        assert_eq!(
            text,
            "select 1 from s2_stub left join c as x on 1 and x . j"
        );
    }

    #[test]
    fn keyword_parens_and_subqueries() {
        let (text, context) = skeleton_of(
            "select a from t where k in (select k from (select 1) as d where cast(k as",
        );
        assert_eq!(
            text,
            "select 1 from s2_stub where k in ( select 1 from s2_stub where cast ( k as"
        );
        assert_eq!(context, CursorContext::KeywordParens);
    }

    #[test]
    fn a_set_operation_keeps_only_the_last_branch() {
        let (text, _) =
            skeleton_of("select a from t union all select b from u where b");
        assert_eq!(text, "select 1 union all select 1 from s2_stub where b");
    }
}
