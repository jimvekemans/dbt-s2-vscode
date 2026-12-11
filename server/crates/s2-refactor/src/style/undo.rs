//! The tree proof of a structure step: the compiled SQL after the step, with what the
//! step says it introduced undone on its tree, must be the tree of the SQL before it.
//! It sees what the columns proof does not: a lost `where`, `distinct` or `limit`, a
//! join of another kind or on another condition.

use std::ops::ControlFlow;

use s2_project::CompiledRender;
use s2_sql::sqlparser::ast::{
    Expr, Ident, ObjectName, ObjectNamePart, Query, SelectItem,
    SelectItemQualifiedWildcardKind, SetExpr, Setting, Statement, TableAlias,
    TableFactor, VisitMut, VisitorMut,
};
use s2_sql::{SqlText, TextSpan, locate_span, parse_statements};

use super::StyleRule;
use super::house::read_in_house_form;

/// What a step writes that was not in the query before, as the step says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Introduced {
    /// The CTE `name as (select * from <relation>)`, and every read of `name`.
    Import { name: String, entry: ImportFor },
    /// Reads of `name`, an import the model already has, where the relation was read.
    ReadThrough { name: String },
    /// The CTE `name`, made of the subquery that had `name` as its alias.
    SubqueryCte { name: String, alias: AliasWord },
    /// The CTE `name` around the last select, and `select * from name`.
    FinalWrap { name: String },
    /// The CTE `old` named `new`, with every read of it.
    FinalRename { old: String, new: String },
    /// `qualifier.` written at `at` of the text before the step.
    Qualifier { at: usize, qualifier: String },
    /// An import CTE `name` that the file wrote and the step made an entry of the call:
    /// put back on the tree before the step as the entry's reads have it.
    HandImport { name: String, alias: HandAlias },
}

impl Introduced {
    /// Whether both introduce the same thing: two imports of one name are one import,
    /// whatever each is written for.
    pub(crate) fn is_same_as(&self, other: &Introduced) -> bool {
        match (self, other) {
            (
                Introduced::Import { name: a, .. },
                Introduced::Import { name: b, .. },
            ) => a == b,
            _ => self == other,
        }
    }
}

/// What an import is written for, to say it when the import does not prove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImportFor {
    /// The `ref` or `source`, as the model writes it.
    pub input: String,
    pub left: LeftAs,
}

/// What stays as it was when the import does not prove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LeftAs {
    /// A `ref` or `source` that the body reads.
    Read,
    /// An import CTE that the file wrote.
    Cte { name: String },
}

/// Whether the reads of a hand-written import that moved keep its name as an alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandAlias {
    Added,
    Kept,
}

/// Whether an alias was written after `as`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AliasWord {
    As,
    Bare,
}

/// What a step says it undoes, as the reason of a step that does not hold names it.
pub(crate) fn describe_undone(rule: StyleRule) -> &'static str {
    match rule {
        StyleRule::QualifyColumns => "the added qualifiers are taken off",
        _ => "the new CTEs are put back",
    }
}

/// How the SQL of the render after the step, undone, compares with the SQL before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Undone {
    Same,
    Differs,
    /// A text does not parse.
    Unreadable,
    /// The CTE that writes the import is no `select * from` its relation.
    NoImport(ImportFor),
}

/// Whether the SQL of the render after the step, undone, is the SQL before it.
pub(crate) fn compare_once_undone(
    rule: StyleRule,
    introduced: &[Introduced],
    before: &CompiledRender,
    after: &CompiledRender,
) -> Undone {
    let (Some(mut old), Some(mut new)) = (
        read_in_house_form(rule, &before.sql),
        read_in_house_form(rule, &after.sql),
    ) else {
        return Undone::Unreadable;
    };
    let undone = undo_qualifiers(introduced, after, &mut new)
        .and_then(|()| undo_trees(introduced, &mut old, &mut new));
    match undone {
        Err(NotUndone::NoImport(entry)) => Undone::NoImport(entry),
        Err(NotUndone::Other) => Undone::Differs,
        Ok(()) if old == new => Undone::Same,
        Ok(()) => Undone::Differs,
    }
}

/// A step's claim that does not fit the SQL after it.
enum NotUndone {
    /// The CTE that the step wrote for an input is no `select * from` it.
    NoImport(ImportFor),
    Other,
}

/// Why a CTE of the statements was not taken as an import.
enum NotTaken {
    NoCte,
    NotAnImport,
}

impl From<NotTaken> for NotUndone {
    fn from(_: NotTaken) -> NotUndone {
        NotUndone::Other
    }
}

fn undo_trees(
    introduced: &[Introduced],
    old: &mut [Statement],
    new: &mut [Statement],
) -> Result<(), NotUndone> {
    for item in introduced {
        match item {
            Introduced::Import { name, entry } => {
                let relation =
                    take_import(new, name, Keep::Drop).map_err(|why| match why {
                        NotTaken::NotAnImport => NotUndone::NoImport(entry.clone()),
                        NotTaken::NoCte => NotUndone::Other,
                    })?;
                rename_reads(new, name, &relation);
            }
            Introduced::ReadThrough { name } => {
                let relation = take_import(new, name, Keep::Keep)?;
                rename_reads(new, name, &relation);
                rename_reads(old, name, &relation);
            }
            Introduced::SubqueryCte { name, alias } => {
                put_back_subquery(new, name, *alias)?
            }
            Introduced::FinalWrap { name } => unwrap_final(new, name)?,
            Introduced::FinalRename { old: was, new: now } => rename_cte(new, now, was),
            Introduced::HandImport { name, alias } => {
                let relation = take_import(old, name, Keep::Drop)?;
                read_relation_as(old, name, &relation, *alias);
            }
            Introduced::Qualifier { .. } => {}
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    Keep,
    Drop,
}

fn queries(statements: &mut [Statement]) -> impl Iterator<Item = &mut Query> {
    statements
        .iter_mut()
        .filter_map(|statement| match statement {
            Statement::Query(query) => Some(query.as_mut()),
            _ => None,
        })
}

fn is_name(ident: &Ident, name: &str) -> bool {
    ident.quote_style.is_none() && ident.value.eq_ignore_ascii_case(name)
}

fn single_name(object: &ObjectName) -> Option<&Ident> {
    match object.0.as_slice() {
        [ObjectNamePart::Identifier(ident)] => Some(ident),
        _ => None,
    }
}

/// The relation the CTE `name` of the statements reads, when it is `select * from
/// <relation>` and nothing else; the CTE goes unless it is kept.
fn take_import(
    statements: &mut [Statement],
    name: &str,
    keep: Keep,
) -> Result<ObjectName, NotTaken> {
    for query in queries(statements) {
        let Some(with) = &mut query.with else {
            continue;
        };
        let Some(index) = with
            .cte_tables
            .iter()
            .position(|cte| is_name(&cte.alias.name, name))
        else {
            continue;
        };
        let relation = read_star_from(&with.cte_tables[index].query)
            .ok_or(NotTaken::NotAnImport)?;
        if keep == Keep::Drop {
            with.cte_tables.remove(index);
            if with.cte_tables.is_empty() {
                query.with = None;
            }
        }
        return Ok(relation);
    }
    Err(NotTaken::NoCte)
}

/// `select * from <relation>` as a whole query: the relation. The option
/// `with (materialize = off)` after `select` is no difference.
fn read_star_from(query: &Query) -> Option<ObjectName> {
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let [from] = select.from.as_slice() else {
        return None;
    };
    let TableFactor::Table {
        name, alias: None, ..
    } = &from.relation
    else {
        return None;
    };
    let mut kept_out = query.clone();
    if let SetExpr::Select(select) = kept_out.body.as_mut()
        && is_materialize_off(&select.with_hints)
    {
        select.with_hints.clear();
    }
    let shape = format!("select * from {name}");
    let expected = parse_one_query(&shape)?;
    (expected == kept_out).then(|| name.clone())
}

/// `with (materialize = off)`, and no other option.
fn is_materialize_off(hints: &[Setting]) -> bool {
    matches!(
        hints,
        [Setting { key, value: Expr::Identifier(value) }]
            if is_name(key, "materialize") && is_name(value, "off")
    )
}

fn parse_one_query(sql: &str) -> Option<Query> {
    let parsed = parse_statements(sql);
    match parsed.statements.into_iter().next()?.statement {
        Statement::Query(query) if parsed.problems.is_empty() => Some(*query),
        _ => None,
    }
}

/// Every read of the table `name` reads `relation` instead, its alias kept.
fn rename_reads(statements: &mut [Statement], name: &str, relation: &ObjectName) {
    struct Reads<'a> {
        name: &'a str,
        relation: &'a ObjectName,
    }
    impl VisitorMut for Reads<'_> {
        type Break = ();
        fn pre_visit_table_factor(
            &mut self,
            factor: &mut TableFactor,
        ) -> ControlFlow<()> {
            if let TableFactor::Table { name, .. } = factor
                && single_name(name).is_some_and(|ident| is_name(ident, self.name))
            {
                *name = self.relation.clone();
            }
            ControlFlow::Continue(())
        }
    }
    for statement in statements {
        let _ = statement.visit(&mut Reads { name, relation });
    }
}

/// Every read of the table `name` reads `relation`; a read without an alias of its own
/// gets `name` as its alias when the step wrote it so.
fn read_relation_as(
    statements: &mut [Statement],
    name: &str,
    relation: &ObjectName,
    alias: HandAlias,
) {
    struct Reads<'a> {
        name: &'a str,
        relation: &'a ObjectName,
        alias: HandAlias,
    }
    impl VisitorMut for Reads<'_> {
        type Break = ();
        fn pre_visit_table_factor(
            &mut self,
            factor: &mut TableFactor,
        ) -> ControlFlow<()> {
            let TableFactor::Table { name, alias, .. } = factor else {
                return ControlFlow::Continue(());
            };
            let Some(ident) =
                single_name(name).filter(|ident| is_name(ident, self.name))
            else {
                return ControlFlow::Continue(());
            };
            let ident = ident.clone();
            *name = self.relation.clone();
            if self.alias == HandAlias::Added && alias.is_none() {
                *alias = Some(TableAlias {
                    explicit: true,
                    name: ident,
                    columns: Vec::new(),
                    at: None,
                });
            }
            ControlFlow::Continue(())
        }
    }
    for statement in statements {
        let _ = statement.visit(&mut Reads {
            name,
            relation,
            alias,
        });
    }
}

/// The CTE `name` is the derived table it was, where the one read of it stands.
fn put_back_subquery(
    statements: &mut [Statement],
    name: &str,
    alias: AliasWord,
) -> Result<(), NotUndone> {
    for statement in statements.iter_mut() {
        let Statement::Query(query) = statement else {
            continue;
        };
        let Some(with) = &mut query.with else {
            continue;
        };
        let Some(index) = with
            .cte_tables
            .iter()
            .position(|cte| is_name(&cte.alias.name, name))
        else {
            continue;
        };
        let cte = with.cte_tables.remove(index);
        if with.cte_tables.is_empty() {
            query.with = None;
        }
        let mut derived = Derived {
            name,
            query: Some(cte.query),
            alias,
        };
        let _ = statement.visit(&mut derived);
        return match derived.query {
            None => Ok(()),
            Some(_) => Err(NotUndone::Other),
        };
    }
    Err(NotUndone::Other)
}

/// Puts the query back in the place of the first plain read of `name`.
struct Derived<'a> {
    name: &'a str,
    query: Option<Box<Query>>,
    alias: AliasWord,
}

impl VisitorMut for Derived<'_> {
    type Break = ();

    fn pre_visit_table_factor(&mut self, factor: &mut TableFactor) -> ControlFlow<()> {
        let TableFactor::Table {
            name, alias: None, ..
        } = factor
        else {
            return ControlFlow::Continue(());
        };
        let Some(ident) = single_name(name).filter(|ident| is_name(ident, self.name))
        else {
            return ControlFlow::Continue(());
        };
        let ident = ident.clone();
        if let Some(subquery) = self.query.take() {
            *factor = TableFactor::Derived {
                lateral: false,
                subquery,
                alias: Some(TableAlias {
                    explicit: self.alias == AliasWord::As,
                    name: ident,
                    columns: Vec::new(),
                    at: None,
                }),
                sample: None,
            };
        }
        ControlFlow::Continue(())
    }
}

/// `with …, name as (<query>) select * from name` is `with … <query>` again.
fn unwrap_final(statements: &mut [Statement], name: &str) -> Result<(), NotUndone> {
    let query = statements
        .iter_mut()
        .rev()
        .find_map(|statement| match statement {
            Statement::Query(query) => Some(query),
            _ => None,
        })
        .ok_or(NotUndone::Other)?;
    let mut with = query.with.clone().ok_or(NotUndone::Other)?;
    let last = with.cte_tables.pop().ok_or(NotUndone::Other)?;
    let mut expected =
        parse_one_query(&format!("select * from {name}")).ok_or(NotUndone::Other)?;
    expected.with = query.with.clone();
    if !is_name(&last.alias.name, name) || **query != expected {
        return Err(NotUndone::Other);
    }
    let mut inner = *last.query;
    if inner.with.is_some() {
        return Err(NotUndone::Other);
    }
    inner.with = (!with.cte_tables.is_empty()).then_some(with);
    **query = inner;
    Ok(())
}

/// The CTE `now` and every read and qualifier of it are named `was` again.
fn rename_cte(statements: &mut [Statement], now: &str, was: &str) {
    struct Rename<'a> {
        now: &'a str,
        was: &'a str,
    }
    impl Rename<'_> {
        fn rename(&self, ident: &mut Ident) {
            if is_name(ident, self.now) {
                *ident = Ident::new(self.was);
            }
        }
    }
    impl VisitorMut for Rename<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<()> {
            if let Some(with) = &mut query.with {
                for cte in &mut with.cte_tables {
                    self.rename(&mut cte.alias.name);
                }
            }
            if let SetExpr::Select(select) = query.body.as_mut() {
                for item in &mut select.projection {
                    if let SelectItem::QualifiedWildcard(
                        SelectItemQualifiedWildcardKind::ObjectName(object),
                        _,
                    ) = item
                        && let [ObjectNamePart::Identifier(ident)] =
                            object.0.as_mut_slice()
                    {
                        self.rename(ident);
                    }
                }
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_table_factor(
            &mut self,
            factor: &mut TableFactor,
        ) -> ControlFlow<()> {
            if let TableFactor::Table { name, .. } = factor
                && let [ObjectNamePart::Identifier(ident)] = name.0.as_mut_slice()
            {
                self.rename(ident);
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
            if let Expr::CompoundIdentifier(parts) = expr
                && parts.len() >= 2
            {
                self.rename(&mut parts[0]);
            }
            ControlFlow::Continue(())
        }
    }
    for statement in statements {
        let _ = statement.visit(&mut Rename { now, was });
    }
}

/// The qualifiers the step wrote are taken off the columns they stand before, found
/// where the step wrote them: in the text after it, then in the compiled SQL.
fn undo_qualifiers(
    introduced: &[Introduced],
    after: &CompiledRender,
    statements: &mut [Statement],
) -> Result<(), NotUndone> {
    let mut written: Vec<(usize, &str)> = introduced
        .iter()
        .filter_map(|item| match item {
            Introduced::Qualifier { at, qualifier } => Some((*at, qualifier.as_str())),
            _ => None,
        })
        .collect();
    if written.is_empty() {
        return Ok(());
    }
    written.sort();
    written.dedup();
    let map = after.source_map.as_ref().ok_or(NotUndone::Other)?;
    let mut targets: Vec<Target> = Vec::new();
    let mut shift = 0;
    for (at, qualifier) in written {
        let start = at + shift;
        let copies =
            map.locate_in_compiled(TextSpan::new(start, start + qualifier.len()));
        if copies.is_empty() {
            return Err(NotUndone::Other);
        }
        targets.extend(copies.into_iter().map(|copy| Target {
            at: copy.start,
            qualifier,
            taken_off: false,
        }));
        shift += qualifier.len() + 1;
    }
    let mut taking = TakeOff {
        text: SqlText::new(&after.sql),
        targets,
    };
    for statement in statements {
        let _ = statement.visit(&mut taking);
    }
    match taking.targets.iter().all(|target| target.taken_off) {
        true => Ok(()),
        false => Err(NotUndone::Other),
    }
}

struct Target<'a> {
    /// Where the qualifier starts in the compiled SQL.
    at: usize,
    qualifier: &'a str,
    taken_off: bool,
}

struct TakeOff<'a> {
    text: SqlText,
    targets: Vec<Target<'a>>,
}

impl VisitorMut for TakeOff<'_> {
    type Break = ();

    fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
        let Expr::CompoundIdentifier(parts) = expr else {
            return ControlFlow::Continue(());
        };
        let [qualifier, column] = parts.as_slice() else {
            return ControlFlow::Continue(());
        };
        let Some(at) = locate_span(&self.text, qualifier.span).map(|span| span.start)
        else {
            return ControlFlow::Continue(());
        };
        let target = self.targets.iter_mut().find(|target| {
            target.at == at && !target.taken_off && qualifier.value == target.qualifier
        });
        if let Some(target) = target {
            target.taken_off = true;
            *expr = Expr::Identifier(column.clone());
        }
        ControlFlow::Continue(())
    }
}
