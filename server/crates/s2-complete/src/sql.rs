//! Lists for a cursor in SQL: what the clause it is in can be continued with.

use s2_catalog::{Completeness, RelationKey};
use s2_lineage::{
    BaseColumn, InputOrigin, LineageContext, Reading, Transform, VisibleColumn,
    VisibleInput, gather_visible_names,
};
use s2_sql::sqlparser::keywords::Keyword;
use s2_sql::sqlparser::tokenizer::Token;
use s2_sql::{
    Clause, MarkedParse, OpenParenthesis, Slot, TextSpan, gather_following_keywords_at,
    parse_with_cursor_marker,
};

use crate::words::{self, KEYWORD_FORMS, KeywordRole, OPENS_NEXT_LIST};
use crate::world::{FileKind, ModelKind, same_relation};
use crate::{
    Candidate, CandidateKind, CompletionList, InsertFormat, NextList, ParseStep,
    SelectItemPlace, SqlCursor, Subject, World, Writing,
};

/// Reads the statement around `offset` of `sql`.
pub fn locate_sql_cursor(sql: &str, offset: usize, world: &World) -> SqlCursor {
    let parse = parse_with_cursor_marker(sql, offset);
    let context = LineageContext {
        schemas: world.schemas,
        default_database: world.default_database.clone(),
        model: world.edited_relation().cloned(),
        injected_models: world.injected_models,
    };
    let visible = gather_visible_names(&parse, &context);
    let Some(place) = parse.place() else {
        let inert = match parse {
            MarkedParse::NothingHere(inert) => Some(inert),
            _ => None,
        };
        return SqlCursor {
            typed: TextSpan::new(offset, offset),
            visible,
            keywords: Vec::new(),
            call: None,
            item: SelectItemPlace::Elsewhere,
            cte: None,
            read: Vec::new(),
            open_parenthesis: OpenParenthesis::Other,
            parse: ParseStep::NothingHere,
            inert,
        };
    };
    let step = match &parse {
        MarkedParse::Parsed(_) => ParseStep::Parsed,
        MarkedParse::ParsedAfterCut(_) => ParseStep::ParsedAfterCut,
        MarkedParse::Unreadable(_) => ParseStep::Unreadable,
        MarkedParse::NothingHere(_) => ParseStep::NothingHere,
    };
    let keywords = match (place.slot, place.qualifier.is_empty()) {
        (Slot::NewName, _) | (_, false) => Vec::new(),
        _ => gather_following_keywords_at(place),
    };
    SqlCursor {
        typed: place.typed,
        keywords,
        call: place.call.clone(),
        item: locate_item_place(&place.before),
        cte: place.cte.clone(),
        read: gather_read_names(&place.tokens),
        open_parenthesis: place.open_parenthesis,
        parse: step,
        visible,
        inert: None,
    }
}

/// The word after each `from` and `join`.
fn gather_read_names(tokens: &[Token]) -> Vec<String> {
    let mut read: Vec<String> = Vec::new();
    for pair in tokens.windows(2) {
        let reads = matches!(&pair[0], Token::Word(word)
            if matches!(word.keyword, Keyword::FROM | Keyword::JOIN | Keyword::STRAIGHT_JOIN));
        if let (true, Token::Word(name)) = (reads, &pair[1]) {
            let name = name.value.to_lowercase();
            if !read.contains(&name) {
                read.push(name);
            }
        }
    }
    read
}

fn locate_item_place(before: &str) -> SelectItemPlace {
    let last_word = before
        .trim_end()
        .rsplit(|character: char| !(character.is_alphanumeric() || character == '_'))
        .next()
        .unwrap_or_default();
    match last_word.eq_ignore_ascii_case("select") {
        true => SelectItemPlace::FirstItem,
        false => SelectItemPlace::Elsewhere,
    }
}

pub(crate) fn gather_sql_candidates(
    cursor: &SqlCursor,
    world: &World,
) -> CompletionList {
    let visible = &cursor.visible;
    if cursor.inert.is_some() || visible.reading == Reading::Nothing {
        return CompletionList::empty(words::NOTHING_IN_TEXT);
    }
    let list = List { cursor, world };
    if !visible.qualifier.is_empty() {
        return list.gather_qualified_columns();
    }
    match visible.slot {
        Slot::NewName => CompletionList::empty(words::NEW_NAME),
        Slot::Continuation => {
            let in_window = visible.clause == Clause::Window;
            CompletionList::of(
                list.gather_keywords(|role| role != KeywordRole::Window || in_window),
                || words::NOTHING_FOLLOWS.to_string(),
            )
        }
        Slot::Name => list.gather_names(),
    }
}

struct List<'c, 'w> {
    cursor: &'c SqlCursor,
    world: &'c World<'w>,
}

impl List<'_, '_> {
    fn item(
        &self,
        label: impl Into<String>,
        grey: impl Into<String>,
        insert: impl Into<String>,
        kind: CandidateKind,
        subject: Subject,
    ) -> Candidate {
        let label = label.into();
        let filter = match &subject {
            Subject::Column { column, .. } => column.name.clone(),
            _ => label.clone(),
        };
        let insert = insert.into();
        let next = match OPENS_NEXT_LIST.contains(&insert.as_str()) {
            true => NextList::Opens,
            false => NextList::Stays,
        };
        Candidate {
            label,
            grey: grey.into(),
            format: InsertFormat::of(kind, &insert),
            insert,
            replaces: self.cursor.typed,
            filter,
            rank: 0,
            kind,
            next,
            subject,
        }
    }

    fn gather_names(&self) -> CompletionList {
        let visible = &self.cursor.visible;
        let reason = || match visible.reading {
            Reading::NotFound | Reading::Scanned => words::NOT_UNDERSTOOD.to_string(),
            _ => words::NOTHING_FOLLOWS.to_string(),
        };
        let starts_expression =
            |role: KeywordRole| role == KeywordRole::StartsExpression;
        let items = match visible.clause {
            Clause::From => {
                let mut items = self.gather_relations();
                if self.cursor.open_parenthesis == OpenParenthesis::QueryOrTables {
                    items.extend(self.gather_query_starts());
                }
                items
            }
            Clause::QueryStart => self.gather_keywords(|_| true),
            Clause::CteList => return CompletionList::empty(words::NEW_NAME),
            Clause::Limit => return CompletionList::empty(words::NUMBER_HERE),
            Clause::JoinCondition => {
                let mut items = self.gather_join_conditions();
                items.extend(self.gather_join_columns());
                items
            }
            Clause::SelectList => {
                let mut items = Vec::new();
                if self.cursor.item == SelectItemPlace::FirstItem {
                    items.extend(self.gather_all_columns());
                }
                items.extend(self.gather_columns());
                if self.cursor.item == SelectItemPlace::FirstItem
                    && !visible.inputs.is_empty()
                {
                    items.push(self.item(
                        "*",
                        words::EVERY_COLUMN,
                        "*",
                        CandidateKind::Suggestion,
                        Subject::Written(Writing::EveryColumn),
                    ));
                }
                items.extend(self.gather_inputs());
                items.extend(self.gather_functions());
                items.extend(self.gather_keywords(starts_expression));
                items
            }
            Clause::Where | Clause::Having => {
                let mut items = self.gather_columns();
                if visible.clause == Clause::Having {
                    items.extend(self.gather_aliases(AliasChoice::Every));
                }
                items.extend(self.gather_inputs());
                items.extend(self.gather_functions());
                items.extend(self.gather_keywords(starts_expression));
                items
            }
            Clause::GroupBy => {
                let mut items: Vec<Candidate> =
                    self.gather_not_aggregated().into_iter().collect();
                items.extend(self.gather_columns());
                items.extend(self.gather_aliases(AliasChoice::NotAggregated));
                items.extend(
                    self.gather_keywords(|role| role == KeywordRole::GroupsAll),
                );
                items
            }
            Clause::OrderBy => {
                let mut items = self.gather_aliases(AliasChoice::Every);
                items.extend(self.gather_columns());
                items
            }
            Clause::Window => self.gather_columns(),
        };
        CompletionList::of(items, reason)
    }

    /// `select` and `with`, for a subquery in the parenthesis just opened.
    fn gather_query_starts(&self) -> Vec<Candidate> {
        ["select", "with"]
            .into_iter()
            .map(|word| {
                self.item(
                    word,
                    "keyword",
                    word,
                    CandidateKind::Keyword,
                    Subject::Keyword {
                        word: word.to_string(),
                    },
                )
            })
            .collect()
    }

    /// CTEs above; then models; then sources. Inside a CTE, the models and source
    /// tables named like it go first.
    fn gather_relations(&self) -> Vec<Candidate> {
        let world = self.world;
        let visible = &self.cursor.visible;
        // Not read yet, in the order they are defined; then read, nearest first.
        let is_read = |name: &str| self.cursor.read.contains(&name.to_lowercase());
        let unread = visible.ctes.iter().rev().filter(|cte| !is_read(&cte.name));
        let read = visible.ctes.iter().filter(|cte| is_read(&cte.name));
        let ctes = unread.chain(read).map(|cte| {
            self.item(
                &cte.name,
                describe_cte(cte.columns.len(), cte.completeness),
                &cte.name,
                CandidateKind::Cte,
                Subject::Cte {
                    name: cte.name.clone(),
                    columns: cte.columns.clone(),
                },
            )
        });
        let mut models: Vec<_> = world
            .list_models()
            .filter(|model| Some(model.name.as_str()) != world.edited_model())
            .map(|model| (world.usage.count_readers(&model.relation), model))
            .collect();
        models.sort_by(|(left_uses, left), (right_uses, right)| {
            right_uses
                .cmp(left_uses)
                .then_with(|| left.name.cmp(&right.name))
        });
        let models: Vec<(&str, Candidate)> = models
            .into_iter()
            .map(|(_, model)| {
                let insert = match world.file {
                    FileKind::Scratch => write_relation(&model.relation),
                    _ => format!("{{{{ ref('{}') }}}}", model.name),
                };
                let item = self.item(
                    &model.name,
                    describe_model_kind(model.kind),
                    insert,
                    CandidateKind::Model,
                    Subject::Model {
                        name: model.name.clone(),
                    },
                );
                (model.name.as_str(), item)
            })
            .collect();
        let mut sources: Vec<_> = world
            .sources
            .iter()
            .map(|source| (world.usage.count_readers(&source.relation), source))
            .collect();
        sources.sort_by(|(left_uses, left), (right_uses, right)| {
            right_uses.cmp(left_uses).then_with(|| {
                (&left.source, &left.table).cmp(&(&right.source, &right.table))
            })
        });
        let sources: Vec<(&str, Candidate)> = sources
            .into_iter()
            .map(|(_, source)| {
                let insert = match world.file {
                    FileKind::Scratch => write_relation(&source.relation),
                    _ => format!(
                        "{{{{ source('{}', '{}') }}}}",
                        source.source, source.table
                    ),
                };
                let item = self.item(
                    format!("{}.{}", source.source, source.table),
                    "source",
                    insert,
                    CandidateKind::Source,
                    Subject::Source {
                        source: source.source.clone(),
                        table: source.table.clone(),
                    },
                );
                (source.table.as_str(), item)
            })
            .collect();

        let likeness = |name: &str| match &self.cursor.cte {
            Some(cte) => compare_names(cte, name),
            None => Likeness::Unlike,
        };
        let mut items = Vec::new();
        for level in [Likeness::Same, Likeness::SharedWords] {
            for (name, item) in models.iter().chain(&sources) {
                if likeness(name) == level {
                    items.push(item.clone());
                }
            }
        }
        items.extend(ctes);
        for (name, item) in models.into_iter().chain(sources) {
            if likeness(name) == Likeness::Unlike {
                items.push(item);
            }
        }
        items
    }

    fn gather_qualified_columns(&self) -> CompletionList {
        let visible = &self.cursor.visible;
        let written = visible.qualifier.join(".");
        let Some(input) = &visible.qualified else {
            return CompletionList::empty(words::describe_unknown_qualifier(&written));
        };
        let items = self
            .gather_known_columns(input)
            .into_iter()
            .map(|(column, grey)| {
                let grey = match (&column.data_type, input.columns.contains(&column)) {
                    (Some(data_type), true) => data_type.clone(),
                    (None, true) => input.name.clone(),
                    (_, false) => grey,
                };
                self.column_item(write_name(&column.name), grey, input, &column)
            })
            .collect();
        CompletionList::of(items, || words::describe_unknown_columns(&input.name))
    }

    fn column_item(
        &self,
        label: String,
        grey: String,
        input: &VisibleInput,
        column: &VisibleColumn,
    ) -> Candidate {
        self.item(
            label.clone(),
            grey,
            label,
            CandidateKind::Column,
            Subject::Column {
                input: input.name.clone(),
                origin: input.origin.clone(),
                column: column.clone(),
            },
        )
    }

    /// Input by input in the order of the FROM: bare when one input has the name, with
    /// its input when more do; then the inputs of the selects around, always with
    /// their input.
    fn gather_columns(&self) -> Vec<Candidate> {
        let visible = &self.cursor.visible;
        let mut items = Vec::new();
        for input in &visible.inputs {
            for (column, grey) in self.gather_known_columns(input) {
                let label = self.write_column(input, &column, Qualify::WhenAmbiguous);
                items.push(self.column_item(label, grey, input, &column));
            }
        }
        for input in &visible.outer_inputs {
            for (column, grey) in self.gather_known_columns(input) {
                let label = self.write_column(input, &column, Qualify::Always);
                items.push(self.column_item(label, grey, input, &column));
            }
        }
        items
    }

    /// The columns of an input with their grey text. When not all are known: the
    /// declared ones, then those the project's models read, most read first.
    fn gather_known_columns(
        &self,
        input: &VisibleInput,
    ) -> Vec<(VisibleColumn, String)> {
        let mut columns: Vec<(VisibleColumn, String)> = input
            .columns
            .iter()
            .map(|column| (column.clone(), describe_column(input, column)))
            .collect();
        if !is_partly_known(input) {
            return columns;
        }
        let relations = match (&input.unknown_from[..], &input.origin) {
            ([], InputOrigin::Relation(key)) => vec![key.clone()],
            (keys, _) => keys.to_vec(),
        };
        let Some(first) = relations.first() else {
            return columns;
        };
        for (name, models) in self.world.usage.gather_columns_read(&relations) {
            let declared = input
                .columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(&name));
            if declared {
                continue;
            }
            let column = VisibleColumn {
                name: name.clone(),
                data_type: None,
                transform: Transform::Copied,
                from: vec![BaseColumn {
                    relation: first.clone(),
                    column: name,
                }],
            };
            let grey = format!("{} · {}", input.name, words::describe_readers(models));
            columns.push((column, grey));
        }
        columns
    }

    fn write_column(
        &self,
        input: &VisibleInput,
        column: &VisibleColumn,
        qualify: Qualify,
    ) -> String {
        let holders = self
            .cursor
            .visible
            .inputs
            .iter()
            .filter(|other| {
                std::ptr::eq(*other, input)
                    || other
                        .columns
                        .iter()
                        .any(|known| known.name.eq_ignore_ascii_case(&column.name))
            })
            .count();
        match (qualify, holders > 1) {
            (Qualify::Always, _) | (Qualify::WhenAmbiguous, true) => {
                format!("{}.{}", write_name(&input.name), write_name(&column.name))
            }
            (Qualify::WhenAmbiguous, false) => write_name(&column.name),
        }
    }

    /// `a, b, c | all 3 columns of x` for each input whose columns are all known.
    fn gather_all_columns(&self) -> Vec<Candidate> {
        let inputs = &self.cursor.visible.inputs;
        inputs
            .iter()
            .filter(|input| {
                input.completeness == Completeness::Closed && !input.columns.is_empty()
            })
            .map(|input| {
                let written: Vec<String> = input
                    .columns
                    .iter()
                    .map(|column| {
                        self.write_column(input, column, Qualify::WhenAmbiguous)
                    })
                    .collect();
                let label = written.join(", ");
                self.item(
                    label.clone(),
                    words::describe_all_columns(input.columns.len(), &input.name),
                    label,
                    CandidateKind::Suggestion,
                    Subject::Written(Writing::AllColumnsOf {
                        input: input.name.clone(),
                    }),
                )
            })
            .collect()
    }

    fn gather_inputs(&self) -> Vec<Candidate> {
        self.cursor
            .visible
            .inputs
            .iter()
            .filter(|input| !input.name.is_empty())
            .map(|input| {
                let (grey, subject) = self.describe_input(input);
                self.item(
                    write_name(&input.name),
                    grey,
                    write_name(&input.name),
                    CandidateKind::Input,
                    subject,
                )
            })
            .collect()
    }

    fn describe_input(&self, input: &VisibleInput) -> (String, Subject) {
        let input_subject = || Subject::Input {
            name: input.name.clone(),
            origin: input.origin.clone(),
        };
        let count = || match is_partly_known(input) {
            false => words::count_columns(input.columns.len()),
            true => words::NOT_ALL_KNOWN.to_string(),
        };
        match &input.origin {
            InputOrigin::Cte(name) => (
                describe_cte(input.columns.len(), input.completeness),
                Subject::Cte {
                    name: name.clone(),
                    columns: input.columns.clone(),
                },
            ),
            InputOrigin::Relation(key) => match (
                self.world.find_model_of(key),
                self.world.find_source_of(key),
            ) {
                (Some(model), _) => (
                    format!("{} · {}", describe_model_kind(model.kind), count()),
                    Subject::Model {
                        name: model.name.clone(),
                    },
                ),
                (None, Some(source)) => (
                    format!("source · {}", count()),
                    Subject::Source {
                        source: source.source.clone(),
                        table: source.table.clone(),
                    },
                ),
                (None, None) => (format!("table · {}", count()), input_subject()),
            },
            InputOrigin::Derived | InputOrigin::Opaque => {
                (format!("subquery · {}", count()), input_subject())
            }
        }
    }

    /// Most called in the project first, then by name.
    fn gather_functions(&self) -> Vec<Candidate> {
        let catalogue = self.world.functions;
        let mut names: Vec<(usize, &str)> = catalogue
            .list_functions()
            .into_iter()
            .map(|name| (self.world.usage.count_function_calls(name), name))
            .collect();
        names.sort_by(|(left_calls, left), (right_calls, right)| {
            right_calls.cmp(left_calls).then_with(|| left.cmp(right))
        });
        names
            .into_iter()
            .map(|(_, name)| {
                self.item(
                    name,
                    catalogue.describe_kind(name),
                    catalogue.prepare_snippet(name),
                    CandidateKind::Function,
                    Subject::Function {
                        name: name.to_string(),
                    },
                )
            })
            .collect()
    }

    /// The accepted words, in the order of the keyword forms.
    fn gather_keywords(&self, offer: impl Fn(KeywordRole) -> bool) -> Vec<Candidate> {
        KEYWORD_FORMS
            .iter()
            .filter(|form| {
                offer(form.role) && self.cursor.keywords.contains(&form.gate)
            })
            .map(|form| {
                self.item(
                    form.label,
                    "keyword",
                    form.insert,
                    CandidateKind::Keyword,
                    Subject::Keyword {
                        word: form.label.to_string(),
                    },
                )
            })
            .collect()
    }

    fn gather_aliases(&self, choice: AliasChoice) -> Vec<Candidate> {
        let visible = &self.cursor.visible;
        let is_column = |name: &str| {
            visible.inputs.iter().any(|input| {
                input
                    .columns
                    .iter()
                    .any(|column| column.name.eq_ignore_ascii_case(name))
            })
        };
        let mut seen: Vec<&str> = Vec::new();
        let mut items = Vec::new();
        for alias in &visible.aliases {
            let aggregated =
                matches!(alias.transform, Transform::Aggregated | Transform::Windowed);
            let offered = match choice {
                AliasChoice::Every => !is_column(&alias.name),
                AliasChoice::NotAggregated => !aggregated && !is_column(&alias.name),
            };
            if offered && !seen.contains(&alias.name.as_str()) {
                seen.push(&alias.name);
                items.push(self.item(
                    write_name(&alias.name),
                    "select item",
                    write_name(&alias.name),
                    CandidateKind::Column,
                    Subject::SelectAlias {
                        name: alias.name.clone(),
                    },
                ));
            }
        }
        items
    }

    /// `a, b | every column that is not aggregated` when the select aggregates.
    fn gather_not_aggregated(&self) -> Option<Candidate> {
        let aliases = &self.cursor.visible.aliases;
        let is_aggregated = |transform: Transform| {
            matches!(transform, Transform::Aggregated | Transform::Windowed)
        };
        if !aliases.iter().any(|alias| is_aggregated(alias.transform)) {
            return None;
        }
        let mut names: Vec<String> = Vec::new();
        for alias in aliases
            .iter()
            .filter(|alias| !is_aggregated(alias.transform))
        {
            let name = write_name(&alias.name);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        (!names.is_empty()).then(|| {
            let label = names.join(", ");
            self.item(
                label.clone(),
                words::NOT_AGGREGATED,
                label,
                CandidateKind::Suggestion,
                Subject::Written(Writing::NotAggregated),
            )
        })
    }

    /// The columns of the joined input, then of the others; always with their input.
    fn gather_join_columns(&self) -> Vec<Candidate> {
        let visible = &self.cursor.visible;
        let joined = visible.join.as_ref().map(|join| join.joined);
        let order = joined
            .into_iter()
            .chain((0..visible.inputs.len()).filter(|&index| Some(index) != joined));
        let mut items = Vec::new();
        for index in order {
            let input = &visible.inputs[index];
            for (column, grey) in self.gather_known_columns(input) {
                let label = self.write_column(input, &column, Qualify::Always);
                items.push(self.column_item(label, grey, input, &column));
            }
        }
        items
    }

    /// The conditions other models use between the joined input and an earlier one;
    /// without any, the key columns both have.
    fn gather_join_conditions(&self) -> Vec<Candidate> {
        let visible = &self.cursor.visible;
        let Some(join) = &visible.join else {
            return Vec::new();
        };
        let joined = &visible.inputs[join.joined];
        let usage = self.world.usage;
        let except = self.world.edited_model();
        let mut found: Vec<(usize, String)> = Vec::new();
        for &earlier_index in &join.earlier {
            let earlier = &visible.inputs[earlier_index];
            for (first, second) in gather_relation_pairs(joined, earlier) {
                for (left, right) in usage.gather_joins_between(&first, &second) {
                    let (Some(left_column), Some(right_column)) =
                        (find_copy(joined, &left), find_copy(earlier, &right))
                    else {
                        continue;
                    };
                    let label = format!(
                        "{}.{} = {}.{}",
                        write_name(&joined.name),
                        write_name(&left_column.name),
                        write_name(&earlier.name),
                        write_name(&right_column.name)
                    );
                    let models = usage.count_joins(&left, &right, except);
                    if models > 0 && !found.iter().any(|(_, known)| *known == label) {
                        found.push((models, label));
                    }
                }
            }
        }
        found.sort_by(|(left_models, left), (right_models, right)| {
            right_models.cmp(left_models).then_with(|| left.cmp(right))
        });
        if !found.is_empty() {
            return found
                .into_iter()
                .map(|(models, label)| {
                    self.item(
                        label.clone(),
                        words::describe_join_use(models),
                        label,
                        CandidateKind::Suggestion,
                        Subject::Written(Writing::JoinCondition),
                    )
                })
                .collect();
        }
        let mut same = Vec::new();
        for &earlier_index in &join.earlier {
            let earlier = &visible.inputs[earlier_index];
            for column in &joined.columns {
                let Some(other) = earlier
                    .columns
                    .iter()
                    .find(|other| other.name.eq_ignore_ascii_case(&column.name))
                else {
                    continue;
                };
                if self.is_key_column(column) || self.is_key_column(other) {
                    let label = format!(
                        "{}.{} = {}.{}",
                        write_name(&joined.name),
                        write_name(&column.name),
                        write_name(&earlier.name),
                        write_name(&other.name)
                    );
                    same.push(self.item(
                        label.clone(),
                        words::SAME_KEY_COLUMN,
                        label,
                        CandidateKind::Suggestion,
                        Subject::Written(Writing::SameKeyColumns),
                    ));
                }
            }
        }
        same
    }

    fn is_key_column(&self, column: &VisibleColumn) -> bool {
        let name = column.name.to_lowercase();
        if words::KEY_COLUMN_ENDINGS
            .iter()
            .any(|ending| name.ends_with(ending))
        {
            return true;
        }
        column.from.iter().any(|base| {
            self.world
                .find_model_of(&base.relation)
                .is_some_and(|model| {
                    model
                        .key_columns
                        .iter()
                        .any(|key| key.eq_ignore_ascii_case(&base.column))
                })
        })
    }
}

/// How a table's name compares with the name of the CTE being written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Likeness {
    Same,
    /// The words of one, split at `_`, contain the other's words in a row.
    SharedWords,
    Unlike,
}

fn compare_names(cte: &str, name: &str) -> Likeness {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase()
            .split('_')
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (cte, name) = (words(cte), words(name));
    let contains = |outer: &[String], inner: &[String]| {
        !inner.is_empty() && outer.windows(inner.len()).any(|window| window == inner)
    };
    match (cte == name, contains(&cte, &name) || contains(&name, &cte)) {
        (true, _) => Likeness::Same,
        (false, true) => Likeness::SharedWords,
        (false, false) => Likeness::Unlike,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Qualify {
    WhenAmbiguous,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AliasChoice {
    Every,
    NotAggregated,
}

/// The relations behind the columns of each input, paired.
fn gather_relation_pairs(
    first: &VisibleInput,
    second: &VisibleInput,
) -> Vec<(RelationKey, RelationKey)> {
    let relations = |input: &VisibleInput| {
        let mut found: Vec<RelationKey> = Vec::new();
        for column in &input.columns {
            if let Some(base) = copied_base(column)
                && !found
                    .iter()
                    .any(|known| same_relation(known, &base.relation))
            {
                found.push(base.relation.clone());
            }
        }
        found
    };
    let seconds = relations(second);
    relations(first)
        .into_iter()
        .flat_map(|left| {
            seconds
                .iter()
                .map(move |right| (left.clone(), right.clone()))
        })
        .collect()
}

fn copied_base(column: &VisibleColumn) -> Option<&BaseColumn> {
    match (column.transform, column.from.as_slice()) {
        (Transform::Copied | Transform::Renamed, [only]) => Some(only),
        _ => None,
    }
}

fn find_copy<'i>(
    input: &'i VisibleInput,
    base: &BaseColumn,
) -> Option<&'i VisibleColumn> {
    input.columns.iter().find(|column| {
        copied_base(column).is_some_and(|copied| {
            same_relation(&copied.relation, &base.relation)
                && copied.column.eq_ignore_ascii_case(&base.column)
        })
    })
}

fn describe_cte(columns: usize, completeness: Completeness) -> String {
    match (completeness, columns) {
        (Completeness::Closed, 1..) => {
            format!("CTE · {}", words::count_columns(columns))
        }
        _ => format!("CTE · {}", words::NOT_ALL_KNOWN),
    }
}

pub(crate) fn describe_model_kind(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::Model => "model",
        ModelKind::Seed => "seed",
        ModelKind::Snapshot => "snapshot",
    }
}

/// An input may have columns beyond the ones listed; a relation without any column
/// is one nobody described.
fn is_partly_known(input: &VisibleInput) -> bool {
    input.completeness == Completeness::Open || input.columns.is_empty()
}

/// `type · input`, or the input alone when the type is not known.
fn describe_column(input: &VisibleInput, column: &VisibleColumn) -> String {
    match &column.data_type {
        Some(data_type) => format!("{data_type} · {}", input.name),
        None => input.name.clone(),
    }
}

/// Words SingleStore reserves: a column of that name needs backticks.
const RESERVED: &[&str] = &[
    "add",
    "all",
    "alter",
    "and",
    "as",
    "asc",
    "between",
    "by",
    "case",
    "check",
    "column",
    "create",
    "cross",
    "current_date",
    "current_time",
    "current_timestamp",
    "database",
    "default",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "end",
    "exists",
    "false",
    "for",
    "from",
    "full",
    "group",
    "having",
    "if",
    "in",
    "index",
    "inner",
    "insert",
    "interval",
    "into",
    "is",
    "join",
    "key",
    "keys",
    "left",
    "like",
    "limit",
    "match",
    "natural",
    "not",
    "null",
    "on",
    "or",
    "order",
    "outer",
    "partition",
    "primary",
    "range",
    "rank",
    "references",
    "right",
    "row",
    "rows",
    "select",
    "set",
    "table",
    "then",
    "to",
    "true",
    "union",
    "unique",
    "update",
    "use",
    "using",
    "values",
    "when",
    "where",
    "with",
];

/// A name as it must be written: in backticks when it is not a plain word.
pub(crate) fn write_name(name: &str) -> String {
    let plain = name
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '$'
        });
    match plain && !RESERVED.contains(&name.to_lowercase().as_str()) {
        true => name.to_string(),
        false => format!("`{}`", name.replace('`', "``")),
    }
}

fn write_relation(key: &RelationKey) -> String {
    format!("{}.{}", write_name(&key.database), write_name(&key.table))
}
