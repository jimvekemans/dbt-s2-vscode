//! The facts of what needs no analysis of the file: a function, a type, a SingleStore
//! sign, a macro, a variable and a setting.

use std::collections::BTreeSet;
use std::path::Path;

use s2_cards::{
    DefinedMacro, EnvVarFacts, EnvVarState, FunctionAbout, FunctionFacts, FunctionKind,
    Here, IntegerSize, Linked, MacroFacts, MacroOrigin, Parameters, Rendered, Returns,
    SettingFacts, Sign, TypeFacts, TypeShape, VariableFacts, VariableState, WordFacts,
    find_builtin, find_setting, find_word,
};
use s2_draft::{JinjaTag, scan_jinja};
use s2_functions::{Availability, find_docs_link, find_function};
use s2_project::{Materialization, NodeId, Storage, TableKind};
use s2_types::{SqlType, read_column_type};

use crate::analysis::Analysis;
use crate::hover::link::link_file;
use crate::hover::typing::parse_expression;
use crate::hover::written::{EnvironmentSetting, find_environment_setting};
use crate::paths::uri_from_path;
use crate::protocol::command;

/// `here` is what the analysis proves for the call under the cursor.
pub fn describe_function(name: &str, here: Option<SqlType>) -> Option<FunctionFacts> {
    let function = find_function(name)?;
    let kind = match function.kind {
        s2_functions::FunctionKind::Aggregate
        | s2_functions::FunctionKind::AggregateOrWindow => FunctionKind::Aggregate,
        s2_functions::FunctionKind::Window => FunctionKind::Window,
        s2_functions::FunctionKind::Function
        | s2_functions::FunctionKind::SpecialForm => FunctionKind::Scalar,
    };
    let has_words = function.sentence.is_some() || !function.parameters.is_empty();
    let counts = function.usual_counts();
    let (parameters, counted) = match (has_words, counts) {
        (true, _) => (Parameters::Named(function.parameters.clone()), None),
        (false, [only]) => (
            Parameters::Measured {
                count: *only,
                engine: s2_functions::measured_on().to_string(),
            },
            None,
        ),
        (false, _) => (
            Parameters::Named(generate_names(counts.first().copied().unwrap_or(0))),
            Some(s2_functions::describe_counts(function))
                .filter(|text| !text.is_empty()),
        ),
    };
    let about = match (s2_functions::describe_refusal(function), &function.sentence) {
        (Some(refusal), _) => Some(FunctionAbout::Refused(refusal)),
        (None, Some(sentence)) => Some(FunctionAbout::Description(sentence.clone())),
        (None, None) => counted.map(FunctionAbout::Description),
    };
    let returns = match (find_fixed_result(function), here) {
        (Some(fixed), _) => Some(Returns::Always(fixed)),
        (None, Some(here)) => Some(Returns::Here(here.to_string())),
        (None, None) => None,
    };
    let docs = function.docs.first().filter(|_| has_words).map(|page| {
        Linked::new(format!("SingleStore: {}", page.label), page.url.clone())
    });
    Some(FunctionFacts {
        name: function.name.clone(),
        kind,
        parameters,
        about,
        returns,
        docs,
    })
}

fn generate_names(count: usize) -> Vec<String> {
    match count {
        0 => Vec::new(),
        1 => vec!["value".to_string()],
        count => (1..=count).map(|index| format!("value {index}")).collect(),
    }
}

/// What every call returns: a function without arguments that has one measured type.
fn find_fixed_result(function: &s2_functions::Function) -> Option<String> {
    if function.usual_counts() != [0] || function.availability != Availability::Anywhere
    {
        return None;
    }
    let call = match function.kind {
        s2_functions::FunctionKind::Window => format!("{}() over ()", function.name),
        _ => format!("{}()", function.name),
    };
    let expression = parse_expression(&call)?;
    match s2_types::infer_expression_type(&expression, &NoColumns) {
        s2_types::TypeAnswer::Known(found) => Some(found.to_string()),
        s2_types::TypeAnswer::NotKnown(_) => None,
    }
}

struct NoColumns;

impl s2_types::ColumnTypes for NoColumns {
    fn find_column_type(
        &self,
        _name: &[s2_sql::sqlparser::ast::Ident],
    ) -> Option<SqlType> {
        None
    }
}

/// `written` is the type as typed: `DECIMAL(18, 2)`. Types the card has no words for
/// have no card.
pub fn describe_written_type(written: &str) -> Option<TypeFacts> {
    let sql_type = read_column_type(written);
    let shape = match &sql_type {
        SqlType::Decimal { precision, scale } => TypeShape::Decimal {
            digits: *precision,
            after_point: *scale,
        },
        SqlType::Integer { size, sign } => TypeShape::Integer {
            size: match size {
                s2_types::IntegerSize::Tiny => IntegerSize::TinyInt,
                s2_types::IntegerSize::Small => IntegerSize::SmallInt,
                s2_types::IntegerSize::Int => IntegerSize::Int,
                s2_types::IntegerSize::Big => IntegerSize::BigInt,
            },
            sign: match sign {
                s2_types::Sign::Signed => Sign::Signed,
                s2_types::Sign::Unsigned => Sign::Unsigned,
            },
        },
        SqlType::Float => TypeShape::Float,
        SqlType::Double => TypeShape::Double,
        SqlType::DateTime(fraction) => TypeShape::DateTime {
            fraction_digits: match fraction {
                s2_types::Fraction::Seconds => 0,
                s2_types::Fraction::Microseconds => 6,
            },
        },
        SqlType::Date => TypeShape::Date,
        SqlType::Char(length) => TypeShape::Char { length: *length },
        SqlType::VarChar(length) => TypeShape::Varchar { length: *length },
        SqlType::Json => TypeShape::Json,
        _ => return None,
    };
    Some(TypeFacts {
        written: sql_type.to_string(),
        shape,
    })
}

/// A sign or word such as `:>`, as written.
pub fn describe_sign(written: &str) -> Option<WordFacts> {
    let word = find_word(written)?;
    let docs = word.docs_label.and_then(find_docs_link).map(|page| {
        Linked::new(format!("SingleStore: {}", page.label), page.url.clone())
    });
    Some(WordFacts {
        written: written.to_string(),
        word,
        docs,
    })
}

/// A macro of dbt, of the project, of a package or of the fork. `rendered` is what the
/// call under the cursor renders to here.
pub fn describe_macro(
    analysis: Option<&Analysis>,
    name: &str,
    rendered: Option<Rendered>,
) -> Option<MacroFacts> {
    if let Some(builtin) = find_builtin(name) {
        return Some(MacroFacts::Builtin(builtin));
    }
    let analysis = analysis?;
    let facts = match analysis.find_macro_definition(name) {
        Some((path, line)) => describe_written_macro(analysis, name, path, line)?,
        None if analysis.has_engine_macro(name) => DefinedMacro {
            name: name.to_string(),
            parameters: analysis
                .completion()
                .macros
                .iter()
                .find(|info| info.name == name)
                .map(|info| info.parameters.clone()),
            origin: MacroOrigin::Adapter,
            description: None,
            rendered: None,
        },
        None => return None,
    };
    Some(MacroFacts::Defined(DefinedMacro { rendered, ..facts }))
}

fn describe_written_macro(
    analysis: &Analysis,
    name: &str,
    path: &Path,
    line: u32,
) -> Option<DefinedMacro> {
    let text = std::fs::read_to_string(path).ok()?;
    let relative = analysis.relative_path(path)?;
    let (parameters, description) = read_macro(&text, name, line);
    let first = relative.components().next()?.as_os_str().to_string_lossy();
    let origin = match relative.components().nth(1) {
        Some(package) if is_package_folder(analysis, &first) => MacroOrigin::Package {
            name: package.as_os_str().to_string_lossy().to_string(),
        },
        _ => MacroOrigin::Project {
            file: link_file(analysis, &relative, line),
        },
    };
    Some(DefinedMacro {
        name: name.to_string(),
        parameters: Some(parameters),
        origin,
        description,
        rendered: None,
    })
}

fn is_package_folder(analysis: &Analysis, first: &str) -> bool {
    first == "dbt_packages"
        || first == "dbt_modules"
        || analysis
            .project_folders()
            .is_some_and(|folders| folders.packages.starts_with(first))
}

/// The parameters of `{% macro name(…) %}` as written, and the comment right above it.
/// `line` is where the project found the definition: the one there is read when the
/// file defines the name more than once.
pub fn read_macro(text: &str, name: &str, line: u32) -> (Vec<String>, Option<String>) {
    let scan = scan_jinja(text);
    let named: Vec<&JinjaTag> = scan
        .tags
        .iter()
        .filter(|tag| {
            let inner = &text[tag.inner.start..tag.inner.end];
            tag.block_word.as_deref() == Some("macro")
                && read_macro_name(inner).eq_ignore_ascii_case(name)
        })
        .collect();
    let tag = named
        .iter()
        .find(|tag| text[..tag.span.start].matches('\n').count() == line as usize)
        .or(named.first())
        .copied();
    let Some(tag) = tag else {
        return (Vec::new(), None);
    };
    let inner = &text[tag.inner.start..tag.inner.end];
    let parameters = match (inner.find('('), inner.rfind(')')) {
        (Some(open), Some(close)) if open < close => {
            split_parameters(&inner[open + 1..close])
        }
        _ => Vec::new(),
    };
    (parameters, read_comment_above(text, tag.span.start))
}

/// `get_columns` of `macro get_columns(a)`.
fn read_macro_name(inner: &str) -> &str {
    let written = inner
        .trim_start()
        .strip_prefix("macro")
        .unwrap_or_default()
        .trim_start();
    let end = written
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(written.len());
    &written[..end]
}

fn split_parameters(text: &str) -> Vec<String> {
    let mut parameters = Vec::new();
    let mut depth = 0;
    let mut current = String::new();
    for character in text.chars() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parameters.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    parameters.push(current);
    parameters
        .iter()
        .map(|parameter| parameter.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|parameter| !parameter.is_empty())
        .collect()
}

/// The text of a `{# … #}` that ends right before `before`, with only space between.
fn read_comment_above(text: &str, before: usize) -> Option<String> {
    let above = text[..before].trim_end();
    let inner = above.strip_suffix("#}")?;
    let start = inner.rfind("{#")?;
    let comment = inner[start + 2..]
        .trim_matches(|c: char| c == '-' || c.is_whitespace())
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");
    (!comment.is_empty()).then_some(comment)
}

pub struct ProjectVars<'a> {
    pub root: &'a Path,
    /// `--vars`, as the client gave it.
    pub given: Option<&'a str>,
    pub project_name: &'a str,
}

pub fn describe_variable(
    vars: &ProjectVars,
    name: &str,
    default: Option<String>,
) -> VariableFacts {
    let state = match (find_given_var(vars, name), find_project_var(vars, name)) {
        (Some(value), _) => VariableState::Set {
            value,
            set_in: Linked::plain("--vars"),
        },
        (None, Some((value, line))) => VariableState::Set {
            value,
            set_in: link_root_file(vars.root, "dbt_project.yml", line),
        },
        (None, None) => match default {
            Some(default) => VariableState::Defaulted {
                default,
                project_file: link_root_file(vars.root, "dbt_project.yml", 0),
            },
            None => VariableState::Missing,
        },
    };
    VariableFacts {
        name: name.to_string(),
        state,
    }
}

fn link_root_file(root: &Path, relative: &str, line: u32) -> Linked {
    Linked::new(
        relative,
        format!("{}#L{}", uri_from_path(&root.join(relative)), line + 1),
    )
}

/// `--vars` is YAML: `{first_day: '2020-01-01'}`.
fn find_given_var(vars: &ProjectVars, name: &str) -> Option<String> {
    let given = vars.given?;
    let parsed: dbt_yaml::Value = dbt_yaml::from_str(given).ok()?;
    let value = parsed.get(name)?;
    Some(match value {
        dbt_yaml::Value::String(text, _) => format!("'{text}'"),
        dbt_yaml::Value::Number(number, _) => number.to_string(),
        dbt_yaml::Value::Bool(flag, _) => flag.to_string(),
        _ => "…".to_string(),
    })
}

/// The value as written under `vars:` in `dbt_project.yml`, and its 0-based line. A
/// variable of the project's own name (`vars: {my_project: {x: 1}}`) wins over a
/// global one, as in dbt.
fn find_project_var(vars: &ProjectVars, name: &str) -> Option<(String, u32)> {
    read_project_vars(vars.root, vars.project_name)
        .into_iter()
        .find(|(known, _, _)| known == name)
        .map(|(_, value, line)| (value, line))
}

/// The variables of the project as `dbt_project.yml` writes them, for a list.
pub fn gather_project_variables(
    root: &Path,
    project_name: &str,
) -> Vec<s2_complete::ProjectVariable> {
    let mut seen = BTreeSet::new();
    read_project_vars(root, project_name)
        .into_iter()
        .filter(|(name, _, _)| seen.insert(name.clone()))
        .map(|(name, value, _)| s2_complete::ProjectVariable { name, value })
        .collect()
}

/// `(name, value as written, 0-based line)`, the project's own first.
fn read_project_vars(root: &Path, project_name: &str) -> Vec<(String, String, u32)> {
    let Ok(text) = std::fs::read_to_string(root.join("dbt_project.yml")) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let Some(header) = lines.iter().position(|line| line.trim_end() == "vars:") else {
        return Vec::new();
    };
    let block: Vec<(usize, &str)> = lines[header + 1..]
        .iter()
        .enumerate()
        .take_while(|(_, line)| line.trim().is_empty() || line.starts_with(' '))
        .map(|(index, line)| (header + 1 + index, *line))
        .filter(|(_, line)| {
            !line.trim().is_empty() && !line.trim_start().starts_with('#')
        })
        .collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let Some(top) = block.first().map(|(_, line)| indent(line)) else {
        return Vec::new();
    };
    let read = |line: &str| -> Option<(String, String)> {
        let (key, value) = line.trim_start().split_once(':')?;
        let value = value.split(" #").next().unwrap_or(value).trim();
        Some((
            key.trim().trim_matches(['\'', '"']).to_string(),
            value.to_string(),
        ))
    };
    let mut found = Vec::new();
    let project = block.iter().position(|(_, line)| {
        indent(line) == top && read(line).is_some_and(|(key, _)| key == project_name)
    });
    if let Some(position) = project {
        for (at, line) in block[position + 1..]
            .iter()
            .take_while(|(_, line)| indent(line) > top)
        {
            if let Some((key, value)) = read(line) {
                found.push((key, value, *at as u32));
            }
        }
    }
    for (at, line) in block.iter().filter(|(_, line)| indent(line) == top) {
        if let Some((key, value)) = read(line)
            && !value.is_empty()
        {
            found.push((key, value, *at as u32));
        }
    }
    found
}

pub fn describe_env_var(
    placeholders: &BTreeSet<String>,
    name: &str,
    default: Option<String>,
) -> EnvVarFacts {
    let really_set = !placeholders.contains(name) && std::env::var_os(name).is_some();
    let state = match (really_set, default) {
        (true, _) => EnvVarState::Set,
        (false, Some(default)) => EnvVarState::Defaulted { default },
        (false, None) => EnvVarState::Missing,
    };
    EnvVarFacts {
        name: name.to_string(),
        state,
    }
}

/// `node` is the model the key is written for; without one only the words are given.
pub fn describe_setting(
    analysis: Option<&Analysis>,
    key: &str,
    node: Option<&NodeId>,
) -> Option<SettingFacts> {
    let setting = find_setting(key)?;
    let found = analysis.zip(node).and_then(|(analysis, node)| {
        Some((analysis, analysis.find_project_node(node)?))
    });
    let value = found.and_then(|(analysis, found)| {
        let read = read_setting(&found.config, key);
        match find_environment_setting(analysis, found, key) {
            Some(EnvironmentSetting::Written(text)) => Some(Here::Written(text)),
            Some(EnvironmentSetting::Unknown) => read.map(|_| Here::FromEnvironment),
            None => read.map(Here::Value),
        }
    });
    let link = found.and_then(|(analysis, found)| {
        let is_chunks = key == "chunks" && found.config.chunks.is_some();
        let plan = analysis
            .chunk_plan(&found.id)
            .filter(|plan| !plan.lens.is_empty());
        let uri = analysis.file_uri(found.file_path.as_ref()?);
        (is_chunks && plan.is_some())
            .then(|| Linked::new("Show Chunk Plan", write_chunk_plan_command(&uri)))
    });
    Some(SettingFacts {
        setting,
        value,
        link,
    })
}

/// The one command a card may run, with the model's file as its argument.
fn write_chunk_plan_command(uri: &str) -> String {
    let argument = serde_json::to_string(&[uri]).unwrap_or_default();
    let mut encoded = String::new();
    for byte in argument.bytes() {
        match byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            true => encoded.push(byte as char),
            false => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    format!("command:{}?{encoded}", command::SHOW_CHUNK_PLAN)
}

fn read_setting(config: &s2_project::NodeConfig, key: &str) -> Option<String> {
    let list = |names: &[String]| (!names.is_empty()).then(|| names.join(", "));
    match key {
        "materialized" => match config.materialization {
            Materialization::Table => Some("table".to_string()),
            Materialization::View => Some("view".to_string()),
            Materialization::Incremental => Some("incremental".to_string()),
            Materialization::Ephemeral => Some("ephemeral".to_string()),
            Materialization::Seed | Materialization::Other => None,
        },
        "shard_key" => list(&config.shard_key),
        "sort_key" => list(&config.sort_key),
        "primary_key" => list(&config.primary_key),
        "unique_table_key" => list(&config.unique_table_key),
        "fulltext_key" => list(&config.fulltext_key),
        "unique_key" => list(&config.unique_key),
        "tags" => list(&config.tags),
        "full_refresh_strategy" => config.full_refresh_strategy.clone(),
        "chunks" => config.chunks.map(|chunks| chunks.to_string()),
        "chunk_output_by" => config.chunk_output_by.clone(),
        "incremental_strategy" => config.incremental_strategy.clone(),
        "reference" => {
            (config.table_kind == TableKind::Reference).then(|| "true".to_string())
        }
        "storage_type" => Some(
            match config.storage {
                Storage::Columnstore => "columnstore",
                Storage::Rowstore => "rowstore",
            }
            .to_string(),
        ),
        "enabled" => Some(config.enabled.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::read_macro;

    const TWO_NAMES: &str = "{# Longer. #}\n{% macro get_columns_in_relation(relation, extra) %}x{% endmacro %}\n\n{# Shorter. #}\n{% macro get_columns(a) %}y{% endmacro %}\n";

    #[test]
    fn a_macro_is_read_by_its_whole_name() {
        let (parameters, comment) = read_macro(TWO_NAMES, "get_columns", 4);
        assert_eq!(parameters, ["a"]);
        assert_eq!(comment.as_deref(), Some("Shorter."));
        let (parameters, comment) = read_macro(TWO_NAMES, "get_columns", 0);
        assert_eq!(parameters, ["a"], "a line of another macro does not matter");
        assert_eq!(comment.as_deref(), Some("Shorter."));
        let (parameters, _) = read_macro(TWO_NAMES, "get_columns_in_relation", 1);
        assert_eq!(parameters, ["relation", "extra"]);
        let (parameters, comment) = read_macro(TWO_NAMES, "get_col", 4);
        assert_eq!((parameters, comment), (Vec::new(), None));
    }

    #[test]
    fn the_definition_at_the_line_found_is_the_one_read() {
        let text = "{% macro pick(first) %}a{% endmacro %}\n{% macro pick(second) %}b{% endmacro %}\n";
        assert_eq!(read_macro(text, "pick", 0).0, ["first"]);
        assert_eq!(read_macro(text, "pick", 1).0, ["second"]);
        assert_eq!(read_macro(text, "PICK", 1).0, ["second"]);
    }
}
