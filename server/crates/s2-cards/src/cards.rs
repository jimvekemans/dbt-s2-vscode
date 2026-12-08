//! One function per kind of card.

use crate::builtins::BuiltinKind;
use crate::facts::*;
use crate::markdown::{
    CardText, MAX_CARD_LINES, bullet_list, capitalize, count_of, cut_description,
    escape, escape_sentence, fence_sql, first_line, group_digits, inline_list,
    join_with_and, link, list_columns, plural,
};
use crate::settings::SettingKind;

pub(crate) fn render_column(facts: &ColumnFacts) -> String {
    let made = facts.made.map(made_label).unwrap_or_default();
    let data_type = facts.data_type.as_deref().map(escape).unwrap_or_default();
    let mut card =
        CardText::new(first_line(&facts.name, "", vec![made.into(), data_type]));
    card.add_paragraph(cut_description_lines(facts.description.as_deref()));
    if let Some(expression) = &facts.expression {
        card.add_line(fence_sql(expression));
    }
    if let Some(read_from) = &facts.read_from {
        card.add_line(format!(
            "Read from {}, which takes it from {}",
            link(&read_from.input),
            link(&read_from.column)
        ));
    }
    let mut tail = Vec::new();
    tail.extend(facts.feeds.as_ref().map(describe_feeds));
    if facts.data_type.is_none() {
        tail.push("Type not known offline.".to_string());
    }
    tail.extend(facts.caveats.iter().map(describe_caveat));
    let room = MAX_CARD_LINES.saturating_sub(card.count_lines() + tail.len());
    card.add_paragraph(list_comes_from(&facts.comes_from, room));
    for line in tail {
        card.add_line(line);
    }
    card.finish()
}

fn made_label(made: Made) -> &'static str {
    match made {
        Made::Constant => "constant",
        Made::Copied => "copied",
        Made::Renamed => "renamed",
        Made::Cast => "cast",
        Made::Computed => "computed",
        Made::Aggregated => "aggregated",
        Made::Window => "window",
        Made::SourceColumn => "source column",
        Made::SeedColumn => "seed column",
    }
}

/// Five and how many more; in a full card, a count on the one line left.
fn list_comes_from(columns: &[Linked], room: usize) -> Vec<String> {
    if columns.is_empty() || room == 0 {
        return Vec::new();
    }
    if room == 1 {
        return vec![format!(
            "Comes from {}",
            count_of(columns.len(), "column", "columns")
        )];
    }
    let links: Vec<String> = columns.iter().map(link).collect();
    let mut lines = vec!["Comes from".to_string()];
    lines.extend(bullet_list(&links, room - 1));
    lines
}

fn describe_feeds(feeds: &Feeds) -> String {
    let mut sentence = match feeds.columns {
        0 => "Feeds no columns downstream".to_string(),
        columns => format!(
            "Feeds {} in {}",
            count_of(columns, "column", "columns"),
            count_of(feeds.models, "model", "models")
        ),
    };
    if feeds.row_use_models > 0 {
        sentence.push_str(&format!(
            " · used to filter or join in {}",
            count_of(feeds.row_use_models, "model", "models")
        ));
    }
    sentence
}

fn describe_caveat(caveat: &Caveat) -> String {
    match caveat {
        Caveat::ThroughUnknownColumns => {
            "Partly read from a table whose columns are not all known.".to_string()
        }
        Caveat::Ambiguous(columns) if columns.is_empty() => {
            "May come from more than one table.".to_string()
        }
        Caveat::Ambiguous(columns) => {
            let links: Vec<String> = columns.iter().map(link).collect();
            format!("May come from any of {}.", inline_list(&links))
        }
        Caveat::NotTraced { reason, fix } => {
            let reason =
                escape(&reason.split_whitespace().collect::<Vec<_>>().join(" "));
            format!("Not traced: {reason}. To fix: {fix}.")
        }
    }
}

fn cut_description_lines(description: Option<&str>) -> Vec<String> {
    description.and_then(cut_description).into_iter().collect()
}

pub(crate) fn render_unknown_name(facts: &UnknownNameFacts) -> String {
    format!("{}\n", escape_sentence(&facts.sentence))
}

pub(crate) fn render_star(facts: &StarFacts) -> String {
    let inputs = name_inputs(&facts.inputs);
    let of = match inputs.is_empty() {
        true => String::new(),
        false => format!(" of {inputs}"),
    };
    let several = facts.inputs.len() > 1;
    let (fact, body) = match &facts.columns {
        StarColumns::Known(columns) if !columns.is_empty() => (
            format!("{}{of}", count_of(columns.len(), "column", "columns")),
            vec![list_names(columns)],
        ),
        StarColumns::NotDeclared { declare_in } => (
            format!("every column{of}"),
            vec![
                match several {
                    false => "Its columns are not declared",
                    true => "Not every input declares its columns",
                }
                .to_string()
                    + ", so the columns of this model are not known either.",
                format!(
                    "Declare them in {}, or go live to read them from the warehouse.",
                    link(declare_in)
                ),
            ],
        ),
        StarColumns::Known(_) | StarColumns::NotKnown => (
            format!("every column{of}"),
            vec![
                match several {
                    false => "Its columns are not known",
                    true => "The columns of some inputs are not known",
                }
                .to_string()
                    + ", so the columns of this model are not known either.",
            ],
        ),
    };
    let mut card = CardText::new(first_line("*", "", vec![fact]));
    card.add_paragraph(body);
    card.finish()
}

/// Up to three inputs by name, more by count.
fn name_inputs(inputs: &[Linked]) -> String {
    match inputs.len() {
        0..=3 => join_with_and(&inputs.iter().map(link).collect::<Vec<_>>()),
        count => count_of(count, "input", "inputs"),
    }
}

fn list_names(names: &[String]) -> String {
    let escaped: Vec<String> = names.iter().map(|name| escape(name)).collect();
    list_columns(&escaped)
}

fn count_names(names: Option<&Vec<String>>) -> String {
    match names {
        Some(names) if !names.is_empty() => count_of(names.len(), "column", "columns"),
        _ => String::new(),
    }
}

fn list_known_names(names: Option<&Vec<String>>) -> Vec<String> {
    match names {
        Some(names) if !names.is_empty() => vec![list_names(names)],
        _ => Vec::new(),
    }
}

pub(crate) fn render_cte(facts: &CteFacts) -> String {
    let count = count_names(facts.columns.as_ref());
    let mut card =
        CardText::new(first_line(&facts.name, "", vec!["CTE".into(), count]));
    card.add_paragraph(list_known_names(facts.columns.as_ref()));
    let mut parts = Vec::new();
    if !facts.reads.is_empty() {
        let reads: Vec<String> = facts.reads.iter().map(link).collect();
        parts.push(format!("Reads {}", inline_list(&reads)));
    }
    parts.push(describe_cte_readers(&facts.read_by));
    card.add_line(capitalize(&parts.join(" · ")));
    card.finish()
}

fn describe_cte_readers(readers: &[CteReader]) -> String {
    let ctes: Vec<String> = readers
        .iter()
        .filter_map(|reader| match reader {
            CteReader::Cte(cte) => Some(link(cte)),
            CteReader::FinalSelect => None,
        })
        .collect();
    let final_select = readers.contains(&CteReader::FinalSelect);
    match (ctes.is_empty(), final_select) {
        (true, false) => "not read in this file".to_string(),
        (true, true) => "read by the final select".to_string(),
        (false, false) => format!("read by {}", inline_list(&ctes)),
        (false, true) => format!("read by {} and the final select", inline_list(&ctes)),
    }
}

pub(crate) fn render_alias(facts: &AliasFacts) -> String {
    let (facts_line, body) = match &facts.stands_for {
        AliasTarget::Table(table) => (
            vec![
                format!("stands for {}", link(&table.name)),
                describe_built(table.built, table.database.as_deref()),
            ],
            describe_table_columns(&table.columns),
        ),
        AliasTarget::Cte { cte, columns } => (
            vec![format!("stands for {}", link(cte)), "CTE".to_string()],
            list_known_names(columns.as_ref()),
        ),
        AliasTarget::Subquery { columns } => (
            vec![
                "stands for a subquery".to_string(),
                count_names(columns.as_ref()),
            ],
            list_known_names(columns.as_ref()),
        ),
    };
    let mut card = CardText::new(first_line(&facts.name, "", facts_line));
    card.add_paragraph(body);
    card.finish()
}

/// What it is and where: `table in analytics`.
fn describe_built(built: Built, database: Option<&str>) -> String {
    let noun = match built {
        Built::Model => return "model".into(),
        Built::Table => "table",
        Built::View => "view",
        Built::Incremental => "incremental table",
        Built::Reference => "reference table",
        Built::Seed => "seed table",
        Built::Snapshot => "snapshot table",
        Built::Source => "source table",
        Built::Ephemeral => {
            return "ephemeral model, a CTE in each model that reads it".into();
        }
    };
    match database {
        Some(database) => format!("{noun} in {}", escape(database)),
        None => noun.to_string(),
    }
}

fn describe_table_columns(columns: &TableColumns) -> Vec<String> {
    match columns {
        TableColumns::Known(columns) if !columns.is_empty() => {
            let entries: Vec<String> = columns
                .iter()
                .map(|column| match &column.data_type {
                    Some(data_type) => {
                        format!("{} {}", escape(&column.name), escape(data_type))
                    }
                    None => escape(&column.name),
                })
                .collect();
            vec![list_columns(&entries)]
        }
        TableColumns::NotDeclared { declare_in } => vec![format!(
            "Declare its columns in {}, or go live to read them from the warehouse.",
            link(declare_in)
        )],
        TableColumns::Known(_) | TableColumns::NotKnown => Vec::new(),
    }
}

pub(crate) fn render_table(facts: &TableFacts) -> String {
    let count = match &facts.columns {
        TableColumns::Known(columns) if !columns.is_empty() => {
            count_of(columns.len(), "column", "columns")
        }
        TableColumns::NotDeclared { .. } => "columns not declared".to_string(),
        TableColumns::Known(_) | TableColumns::NotKnown => String::new(),
    };
    let built = describe_built(facts.built, facts.database.as_deref());
    let mut card = CardText::new(first_line(&facts.name.text, "", vec![built, count]));
    card.add_paragraph(cut_description_lines(facts.description.as_deref()));
    card.add_paragraph(describe_table_columns(&facts.columns));
    let mut footer = Vec::new();
    footer.extend(describe_keys(&facts.keys));
    footer.extend(facts.warehouse.as_ref().map(describe_warehouse));
    footer.extend(describe_readers(facts.read_by, facts.defined_in.as_ref()));
    card.add_paragraph(footer);
    card.finish()
}

fn describe_keys(keys: &TableKeys) -> Option<String> {
    let named = |label: &str, columns: &[String]| {
        (!columns.is_empty()).then(|| {
            let columns: Vec<String> =
                columns.iter().map(|column| escape(column)).collect();
            format!("{label} {}", columns.join(", "))
        })
    };
    let parts: Vec<String> = [
        named("shard key", &keys.shard_key),
        named("sort key", &keys.sort_key),
        named("primary key", &keys.primary_key),
        keys.rebuild.and_then(describe_rebuild),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| capitalize(&parts.join(" · ")))
}

fn describe_rebuild(rebuild: Rebuild) -> Option<String> {
    match (rebuild.strategy, rebuild.chunks) {
        (RefreshStrategy::Swap, 0 | 1) => {
            Some("rebuilt beside it, then swapped in".into())
        }
        (RefreshStrategy::Swap, chunks) => {
            Some(format!("rebuilt in {chunks} chunks, then swapped in"))
        }
        (RefreshStrategy::InPlace, 0 | 1) => None,
        (RefreshStrategy::InPlace, chunks) => {
            Some(format!("rebuilt in {chunks} chunks, in place"))
        }
    }
}

fn describe_warehouse(reading: &WarehouseReading) -> String {
    let rows = usize::try_from(reading.rows).unwrap_or(usize::MAX);
    format!(
        "In the warehouse: about {} {} · read {}",
        group_digits(reading.rows),
        plural(rows, "row", "rows"),
        escape(&reading.read_when)
    )
}

fn describe_readers(
    read_by: Option<usize>,
    defined_in: Option<&Linked>,
) -> Option<String> {
    let readers = read_by.map(|count| match count {
        0 => "Not read by any model".to_string(),
        count => format!("Read by {}", count_of(count, "model", "models")),
    });
    let parts: Vec<String> = readers.into_iter().chain(defined_in.map(link)).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(crate) fn render_function(facts: &FunctionFacts) -> String {
    let parameters = match &facts.parameters {
        Parameters::Named(names) => names
            .iter()
            .map(|name| escape(name))
            .collect::<Vec<_>>()
            .join(", "),
        Parameters::Measured { count: 1, .. } => "value".to_string(),
        Parameters::Measured { count, .. } => (1..=*count)
            .map(|index| format!("value {index}"))
            .collect::<Vec<_>>()
            .join(", "),
    };
    let (over, kind) = match facts.kind {
        FunctionKind::Scalar => ("", "function"),
        FunctionKind::Aggregate => ("", "aggregate function"),
        FunctionKind::Window => (" over (…)", "window function"),
    };
    let signature = format!("({parameters}){over}");
    let mut card =
        CardText::new(first_line(&facts.name, &signature, vec![kind.into()]));
    let mut body = Vec::new();
    body.extend(facts.about.as_ref().map(|about| match about {
        FunctionAbout::Description(text) | FunctionAbout::Refused(text) => {
            text.trim().to_string()
        }
    }));
    if let Parameters::Measured { count, engine } = &facts.parameters {
        let count = match count {
            0 => "no arguments".to_string(),
            count => count_of(*count, "argument", "arguments"),
        };
        body.push(format!("Takes {count} (measured on {}).", escape(engine)));
    }
    body.extend(facts.returns.as_ref().map(|returns| match returns {
        Returns::Here(data_type) => format!("Here it returns {}.", escape(data_type)),
        Returns::Always(data_type) => format!("Returns {}.", escape(data_type)),
    }));
    card.add_paragraph(body);
    card.add_paragraph(facts.docs.iter().map(link).collect());
    card.finish()
}

pub(crate) fn render_type(facts: &TypeFacts) -> String {
    let (family, sentence) = describe_type(facts.shape);
    let mut card = CardText::new(first_line(&facts.written, "", vec![family.into()]));
    card.add_line(sentence);
    card.finish()
}

fn describe_type(shape: TypeShape) -> (&'static str, String) {
    match shape {
        TypeShape::Decimal {
            digits,
            after_point,
        } => (
            "exact number",
            match after_point {
                0 => format!("{} in all, none after the point.", digit_count(digits)),
                after => format!(
                    "{} in all, {after} of them after the point.",
                    digit_count(digits)
                ),
            },
        ),
        TypeShape::Integer { size, sign } => {
            let (low, high) = integer_range(size, sign);
            ("whole number", format!("From {low} to {high}."))
        }
        TypeShape::Float => (
            "approximate number",
            "Stored in 4 bytes, in binary: a decimal such as 0.1 is not exact.".into(),
        ),
        TypeShape::Double => (
            "approximate number",
            "Stored in 8 bytes, in binary: a decimal such as 0.1 is not exact.".into(),
        ),
        TypeShape::DateTime { fraction_digits } => {
            let precision = match fraction_digits {
                0 => "To the second".to_string(),
                6 => "To the microsecond".to_string(),
                digits => format!("To {digits} digits after the second"),
            };
            (
                "date and time",
                format!("{precision}. No time zone: the value is stored as written."),
            )
        }
        TypeShape::Date => ("date", "A day, without a time of day.".into()),
        TypeShape::Char { length } => (
            "text of a fixed length",
            format!(
                "Always {}; shorter values are padded with spaces.",
                count_of(length as usize, "character", "characters")
            ),
        ),
        TypeShape::Varchar { length } => (
            "text",
            format!(
                "At most {}.",
                count_of(length as usize, "character", "characters")
            ),
        ),
        TypeShape::Json => (
            "JSON value",
            "Read its keys with `::key`, `::$key` or `::%key`.".into(),
        ),
    }
}

fn digit_count(digits: u32) -> String {
    count_of(digits as usize, "digit", "digits")
}

fn integer_range(size: IntegerSize, sign: Sign) -> (i128, i128) {
    let bits = match size {
        IntegerSize::TinyInt => 8,
        IntegerSize::SmallInt => 16,
        IntegerSize::MediumInt => 24,
        IntegerSize::Int => 32,
        IntegerSize::BigInt => 64,
    };
    match sign {
        Sign::Signed => (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1),
        Sign::Unsigned => (0, (1i128 << bits) - 1),
    }
}

pub(crate) fn render_word(facts: &WordFacts) -> String {
    let what = facts.word.what.to_string();
    let mut card = CardText::new(first_line(&facts.written, "", vec![what]));
    card.add_paragraph(
        facts
            .word
            .body
            .iter()
            .map(|line| line.to_string())
            .collect(),
    );
    card.add_paragraph(facts.docs.iter().map(link).collect());
    card.finish()
}

pub(crate) fn render_macro(facts: &MacroFacts) -> String {
    match facts {
        MacroFacts::Defined(defined) => render_defined_macro(defined),
        MacroFacts::Builtin(builtin) => {
            let call = builtin
                .parameters
                .map(|parameters| format!("({})", parameters.join(", ")))
                .unwrap_or_default();
            let kind = match builtin.kind {
                BuiltinKind::Macro => "macro",
                BuiltinKind::Variable => "variable",
            };
            let mut card = CardText::new(first_line(
                builtin.name,
                &call,
                vec![kind.into(), "dbt".into()],
            ));
            card.add_paragraph(
                builtin.says.iter().map(|line| line.to_string()).collect(),
            );
            card.finish()
        }
    }
}

fn render_defined_macro(facts: &DefinedMacro) -> String {
    let call = facts
        .parameters
        .as_ref()
        .map(|names| {
            let names: Vec<String> = names.iter().map(|name| escape(name)).collect();
            format!("({})", names.join(", "))
        })
        .unwrap_or_default();
    let origin = match &facts.origin {
        MacroOrigin::Project { file } => link(file),
        MacroOrigin::Dbt => "dbt".to_string(),
        MacroOrigin::Adapter => "dbt (SingleStore)".to_string(),
        MacroOrigin::Package { name } => format!("package {}", escape(name)),
    };
    let mut card =
        CardText::new(first_line(&facts.name, &call, vec!["macro".into(), origin]));
    card.add_paragraph(cut_description_lines(facts.description.as_deref()));
    match &facts.rendered {
        Some(Rendered::Text(rendered)) => {
            card.add_line("Renders to".to_string());
            card.add_line(fence_sql(rendered));
        }
        Some(Rendered::NotShown { variable }) => {
            let read = match variable {
                Some(name) => {
                    format!("the environment variable `{}`", name.replace('`', ""))
                }
                None => "the environment".to_string(),
            };
            card.add_line(format!(
                "What it renders to is not shown: {read} is read here or earlier in this file."
            ));
        }
        None => {}
    }
    card.finish()
}

pub(crate) fn render_variable(facts: &VariableFacts) -> String {
    let (state, body) = match &facts.state {
        VariableState::Set { value, set_in } => {
            (escape(value), format!("Set in {}", link(set_in)))
        }
        VariableState::Defaulted {
            default,
            project_file,
        } => (
            format!("not set, so {}", escape(default)),
            format!(
                "The default of this call is used. Set it for every model under `vars:` in {}.",
                link(project_file)
            ),
        ),
        VariableState::Missing => {
            let name = facts.name.replace(['`', '\''], "");
            (
                "not set".to_string(),
                format!(
                    "dbt stops with an error when it compiles this, unless the call gives a default: `var('{name}', 'a value')`."
                ),
            )
        }
    };
    let facts_line = vec!["project variable".to_string(), state];
    let mut card = CardText::new(first_line(&facts.name, "", facts_line));
    card.add_line(body);
    card.finish()
}

pub(crate) fn render_env_var(facts: &EnvVarFacts) -> String {
    let (state, body) = match &facts.state {
        EnvVarState::Set => ("set".to_string(), None),
        EnvVarState::Defaulted { default } => (
            format!("not set, so {}", escape(default)),
            Some("The default of this call is used."),
        ),
        EnvVarState::Missing => (
            "not set".to_string(),
            Some(
                "dbt stops with an error when it compiles this, unless the call gives a default.",
            ),
        ),
    };
    let facts_line = vec!["environment variable".to_string(), state];
    let mut card = CardText::new(first_line(&facts.name, "", facts_line));
    card.add_paragraph(body.into_iter().map(str::to_string).collect());
    card.finish()
}

pub(crate) fn render_setting(facts: &SettingFacts) -> String {
    let kind = match facts.setting.kind {
        SettingKind::Table => "table setting · SingleStore",
        SettingKind::Rebuild => "rebuild setting · this dbt",
        SettingKind::Dbt => "setting · dbt",
    };
    let mut card = CardText::new(first_line(facts.setting.key, "", vec![kind.into()]));
    let value = facts.value.as_ref().map(|here| match here {
        Here::Value(value) => format!("Here: {}", escape(value)),
        Here::Written(text) => format!("Here, as written: {}", escape(text)),
        Here::Withheld => {
            "Here: not shown. This file reads the environment, and the value may come from it."
                .to_string()
        }
    });
    let here = match (value, &facts.link) {
        (Some(value), Some(more)) => Some(format!("{value} · see {}", link(more))),
        (Some(value), None) => Some(value),
        (None, Some(more)) => Some(format!("See {}", link(more))),
        (None, None) => None,
    };
    card.add_paragraph(
        std::iter::once(facts.setting.says.to_string())
            .chain(here)
            .collect(),
    );
    card.finish()
}

/// The most characters of a value written in the file that a card shows.
const MOST_VALUE_CHARS: usize = 60;

/// Inline code, on one line, cut; a fence longer than any run of backticks inside.
fn code_span(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = match one_line.char_indices().nth(MOST_VALUE_CHARS) {
        Some((at, _)) => format!("{} …", &one_line[..at]),
        None => one_line,
    };
    let longest = shown.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = match shown.starts_with('`') || shown.ends_with('`') {
        true => " ",
        false => "",
    };
    format!("{fence}{pad}{shown}{pad}{fence}")
}

pub(crate) fn render_declared(facts: &DeclaredFacts) -> String {
    let routine = escape(&facts.routine);
    let what = match facts.kind {
        DeclaredKind::Parameter => format!("parameter of {routine}"),
        DeclaredKind::Variable => format!("variable in {routine}"),
        DeclaredKind::LoopVariable => format!("loop variable in {routine}"),
    };
    let data_type = facts.data_type.as_deref().map(escape).unwrap_or_default();
    let mut card = CardText::new(first_line(&facts.name, "", vec![what, data_type]));
    if let Some(value) = &facts.value {
        card.add_line(match facts.kind {
            DeclaredKind::Parameter => {
                format!("Without a value in the call it is {}", code_span(value))
            }
            DeclaredKind::Variable => format!("Starts as {}", code_span(value)),
            DeclaredKind::LoopVariable => {
                format!("Takes each value of {}", code_span(value))
            }
        });
    }
    card.add_line(format!("Declared on {}", link(&facts.declared)));
    card.finish()
}

pub(crate) fn render_routine(facts: &RoutineFacts) -> String {
    let parameters: Vec<String> =
        facts.parameters.iter().map(|text| escape(text)).collect();
    let call = format!("({})", parameters.join(", "));
    let kind = match facts.is_function {
        true => "function",
        false => "procedure",
    };
    let home = match facts.homes.as_slice() {
        [only] => link(only),
        homes => count_of(homes.len(), "file", "files"),
    };
    let mut card =
        CardText::new(first_line(&facts.name, &call, vec![kind.to_string(), home]));
    if let Some(returns) = &facts.returns {
        card.add_line(format!("Returns {}.", escape(returns)));
    }
    if facts.homes.len() > 1 {
        let links: Vec<String> = facts.homes.iter().map(link).collect();
        let mut lines = vec!["Created in".to_string()];
        lines.extend(bullet_list(&links, MAX_CARD_LINES - 1));
        card.add_paragraph(lines);
    }
    card.finish()
}
