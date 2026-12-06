//! `lint_vault` as the server would know it after one analysis: models in `analytics`,
//! sources in `raw_vault` with the column types of the golden, each model's columns
//! traced from its SQL. What is written by hand: the source types (the YAML has none
//! yet), what the chunk macros render to (nothing: no chunked rebuild), the types the
//! engine gives `count`, `sum` and `max` in `customer_orders`, the macros of dbt, and
//! a small function catalogue with the golden's texts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use s2_catalog::{Catalog, Column, DatabaseName, RelationKey, RelationSchema};
use s2_draft::{
    ProjectNames, ScratchModel, ScratchSource, ScratchText, prepare_scratch_text,
};
use s2_lineage::{LineageContext, Transform, trace_query};
use s2_sql::{TextSpan, find_model_query, parse_statements};

use crate::*;

pub(crate) fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn project() -> PathBuf {
    fixtures().join("lint_vault")
}

const MODEL_DATABASE: &str = "analytics";
const SOURCE_DATABASE: &str = "raw_vault";

const SOURCES: &[(&str, &[(&str, &str)])] = &[
    (
        "hub_customer",
        &[
            ("hub_customer_hkey", "char(32)"),
            ("customer_bk", "varchar(40)"),
            ("dv_load_ts", "datetime(6)"),
        ],
    ),
    (
        "sat_customer",
        &[
            ("hub_customer_hkey", "char(32)"),
            ("customer_name", "varchar(120)"),
            ("country_code", "char(2)"),
            ("segment", "varchar(20)"),
            ("dv_load_ts", "datetime(6)"),
        ],
    ),
    (
        "link_customer_order",
        &[
            ("link_customer_order_hkey", "char(32)"),
            ("hub_customer_hkey", "char(32)"),
            ("hub_order_hkey", "char(32)"),
            ("dv_load_ts", "datetime(6)"),
        ],
    ),
    (
        "sat_order",
        &[
            ("hub_order_hkey", "char(32)"),
            ("amount", "decimal(18,2)"),
            ("order_ts", "datetime(6)"),
        ],
    ),
    (
        "countries",
        &[("country_code", "char(2)"), ("country_name", "varchar(80)")],
    ),
    ("orders_stream", &[]),
];

/// As the engine types them after a run.
const MEASURED_TYPES: &[(&str, &str, &str)] = &[
    ("customer_orders", "order_count", "bigint"),
    ("customer_orders", "total_amount", "decimal(40,2)"),
    ("customer_orders", "last_order_ts", "datetime(6)"),
];

pub(crate) struct Fixture {
    pub catalog: Catalog,
    pub models: Vec<ModelInfo>,
    pub sources: Vec<SourceInfo>,
    pub macros: Vec<MacroInfo>,
    pub variables: Vec<ProjectVariable>,
    pub usage: UsageCounts,
    pub functions: TestFunctions,
    pub names: ProjectNames,
    /// Model name to template.
    pub templates: BTreeMap<String, String>,
}

impl Fixture {
    pub fn world(&self, file: FileKind) -> World<'_> {
        World {
            schemas: &self.catalog,
            default_database: DatabaseName(MODEL_DATABASE.into()),
            file,
            models: &self.models,
            unread_models: &[],
            sources: &self.sources,
            macros: &self.macros,
            variables: &self.variables,
            usage: &self.usage,
            functions: &self.functions,
            injected_models: &[],
        }
    }

    pub fn model_file(&self, name: &str) -> FileKind {
        FileKind::Model {
            name: name.into(),
            relation: RelationKey::new(MODEL_DATABASE, name),
        }
    }

    /// The SQL of a template: the chunk macros render to nothing, `import_chunked` to
    /// its CTE, `ref` and `source` to relation names.
    pub fn render(&self, template: &str) -> ScratchText {
        let scan = s2_draft::scan_jinja(template);
        let mut text = String::new();
        let mut copied = 0;
        for tag in &scan.tags {
            let called = tag.calls.first().map(|call| call.name.as_str());
            let replacement = match called {
                // What live_shop's macro returns: a count.
                Some("count_shared_columns") => "0".to_string(),
                Some("chunk_where" | "chunk_and") => {
                    " ".repeat(template[tag.span.start..tag.span.end].chars().count())
                }
                Some("import_chunked") => {
                    let model = tag.calls[0]
                        .arguments
                        .iter()
                        .find_map(|argument| match argument {
                            s2_draft::CallArgument::Text { value, .. } => {
                                Some(value.clone())
                            }
                            _ => None,
                        })
                        .unwrap_or_default();
                    format!(
                        "{model} as (\n    select * from {{{{ ref('{model}') }}}}\n)"
                    )
                }
                _ => continue,
            };
            text.push_str(&template[copied..tag.span.start]);
            text.push_str(&replacement);
            copied = tag.span.end;
        }
        text.push_str(&template[copied..]);
        prepare_scratch_text(&text, &self.names)
    }
}

pub(crate) fn prepare_fixture() -> Fixture {
    let mut catalog = Catalog::new();
    let mut sources = Vec::new();
    for (table, columns) in SOURCES {
        let relation = RelationKey::new(SOURCE_DATABASE, table);
        let schema = match columns.is_empty() {
            true => RelationSchema::open(),
            false => RelationSchema::declared(
                columns
                    .iter()
                    .map(|(name, data_type)| Column {
                        name: name.to_string(),
                        data_type: Some(data_type.to_string()),
                    })
                    .collect(),
            ),
        };
        catalog.update_or_create_relation(relation.clone(), schema);
        sources.push(SourceInfo {
            source: "raw".into(),
            table: table.to_string(),
            relation,
            columns: match columns.is_empty() {
                true => DeclaredColumns::NotDeclared,
                false => DeclaredColumns::Declared(
                    columns.iter().map(|(name, _)| name.to_string()).collect(),
                ),
            },
        });
    }

    let mut files = Vec::new();
    gather_files(&project().join("models"), &mut files);
    files.sort();
    let settings = read_model_settings(&files);
    let mut templates = BTreeMap::new();
    let mut models = Vec::new();
    for path in files.iter().filter(|path| has_extension(path, "sql")) {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let setting = settings.get(&name).cloned().unwrap_or_default();
        templates.insert(name.clone(), std::fs::read_to_string(path).unwrap());
        models.push(ModelInfo {
            kind: ModelKind::Model,
            relation: RelationKey::new(MODEL_DATABASE, &name),
            materialized: match (setting.materialized.as_deref(), setting.reference) {
                (Some("table"), true) => "reference table".into(),
                (Some(materialized), _) => materialized.into(),
                (None, _) => "view".into(),
            },
            key_columns: setting.key_columns,
            file: path
                .strip_prefix(project())
                .unwrap()
                .to_string_lossy()
                .to_string(),
            columns: Vec::new(),
            name,
        });
    }
    let names = ProjectNames {
        models: models
            .iter()
            .map(|model| ScratchModel {
                name: model.name.clone(),
                relation: format!("{MODEL_DATABASE}.{}", model.name),
            })
            .collect(),
        sources: sources
            .iter()
            .map(|source| ScratchSource {
                source: source.source.clone(),
                table: source.table.clone(),
                relation: format!("{SOURCE_DATABASE}.{}", source.table),
            })
            .collect(),
    };
    let mut fixture = Fixture {
        catalog,
        models,
        sources,
        macros: prepare_macros(),
        variables: Vec::new(),
        usage: UsageCounts::default(),
        functions: TestFunctions,
        names,
        templates,
    };
    trace_models(&mut fixture);
    fixture
}

/// Three passes: a model is traced after the models it reads.
pub(crate) fn trace_models(fixture: &mut Fixture) {
    let mut uses = Vec::new();
    for pass in 0..3 {
        uses.clear();
        for index in 0..fixture.models.len() {
            let name = fixture.models[index].name.clone();
            let template = fixture.templates[&name].clone();
            let sql = fixture.render(&template).sql;
            let parsed = parse_statements(&sql);
            let query = find_model_query(&parsed).expect("every fixture model parses");
            let context = LineageContext {
                schemas: &fixture.catalog,
                default_database: DatabaseName(MODEL_DATABASE.into()),
                model: Some(fixture.models[index].relation.clone()),
                injected_models: &[],
            };
            let lineage = trace_query(query, &parsed.text, &context);
            let mut columns: Vec<ModelColumn> = lineage
                .outputs
                .iter()
                .map(|output| ModelColumn {
                    name: output.name.clone(),
                    data_type: output.data_type.clone(),
                    copies: match (output.transform, output.inputs.as_slice()) {
                        (Transform::Copied | Transform::Renamed, [only]) => {
                            Some(only.column.clone())
                        }
                        _ => None,
                    },
                })
                .collect();
            for (model, column, data_type) in MEASURED_TYPES {
                if *model == name
                    && let Some(known) =
                        columns.iter_mut().find(|known| known.name == *column)
                {
                    known.data_type = Some(data_type.to_string());
                }
            }
            if pass == 2 {
                uses.push(prepare_model_use(&name, &template, query, &lineage));
            }
            let relation = fixture.models[index].relation.clone();
            let schema = RelationSchema::inferred(
                columns
                    .iter()
                    .map(|column| Column {
                        name: column.name.clone(),
                        data_type: column.data_type.clone(),
                    })
                    .collect(),
                lineage.schema.completeness,
            );
            fixture.catalog.update_or_create_relation(relation, schema);
            fixture.models[index].columns = columns;
        }
    }
    fixture.usage = gather_usage_counts(&uses);
}

#[derive(Debug, Clone, Default)]
struct ModelSetting {
    materialized: Option<String>,
    /// `reference: true`: a table copied to every node.
    reference: bool,
    key_columns: Vec<String>,
}

const KEY_SETTINGS: &[&str] = &[
    "shard_key",
    "sort_key",
    "primary_key",
    "unique_key",
    "unique_table_key",
];

/// `materialized`, `reference` and the key settings of each `- name:` entry of the YAML files.
fn read_model_settings(files: &[PathBuf]) -> BTreeMap<String, ModelSetting> {
    let mut settings: BTreeMap<String, ModelSetting> = BTreeMap::new();
    for path in files.iter().filter(|path| has_extension(path, "yml")) {
        let text = std::fs::read_to_string(path).unwrap();
        if !text.contains("\nmodels:") {
            continue;
        }
        let mut current: Option<String> = None;
        for line in text.lines() {
            if let Some(name) = line.strip_prefix("  - name: ") {
                current = Some(name.trim().to_string());
                continue;
            }
            let Some(model) = &current else {
                continue;
            };
            let Some((key, value)) = line.trim().split_once(':') else {
                continue;
            };
            let entry = settings.entry(model.clone()).or_default();
            let value = value.trim();
            if key == "materialized" {
                entry.materialized = Some(value.to_string());
            } else if key == "reference" {
                entry.reference = value == "true";
            } else if KEY_SETTINGS.contains(&key) {
                let names = value.trim_matches(['[', ']']).split(',');
                entry.key_columns.extend(
                    names
                        .map(|name| name.trim().to_string())
                        .filter(|name| !name.is_empty()),
                );
            }
        }
    }
    settings
}

pub(crate) fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|found| found == extension)
}

pub(crate) fn gather_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        match path.is_dir() {
            true => gather_files(&path, found),
            false => found.push(path),
        }
    }
}

/// The project's own macros read from `macros/`, with the comment above each; dbt's
/// written by hand.
fn prepare_macros() -> Vec<MacroInfo> {
    let mut macros = Vec::new();
    let mut files = Vec::new();
    gather_files(&project().join("macros"), &mut files);
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        let file = path
            .strip_prefix(project())
            .unwrap()
            .to_string_lossy()
            .to_string();
        let mut comment: Option<String> = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(inner) = trimmed.strip_prefix("{#") {
                let inner = inner
                    .trim_start_matches('-')
                    .trim_end_matches("#}")
                    .trim_end_matches('-');
                comment = Some(inner.trim().to_string());
            } else if let Some(rest) = trimmed
                .strip_prefix("{%")
                .map(|rest| rest.trim_start_matches('-').trim_start())
                .and_then(|rest| rest.strip_prefix("macro "))
            {
                let (name, rest) = rest.split_once('(').unwrap();
                let parameters = rest.split_once(')').unwrap().0;
                macros.push(MacroInfo {
                    name: name.trim().to_string(),
                    parameters: parameters
                        .split(',')
                        .map(|parameter| parameter.trim().to_string())
                        .filter(|parameter| !parameter.is_empty())
                        .collect(),
                    home: MacroHome::File(file.clone()),
                    kind: MacroKind::Macro,
                    comment: comment.take(),
                });
            }
        }
    }
    let dbt = |name: &str,
               parameters: &[&str],
               kind: MacroKind,
               comment: Option<&str>| MacroInfo {
        name: name.to_string(),
        parameters: parameters
            .iter()
            .map(|parameter| parameter.to_string())
            .collect(),
        home: MacroHome::Package("dbt".into()),
        kind,
        comment: comment.map(str::to_string),
    };
    macros.extend([
        dbt(
            "chunk_where",
            &["column"],
            MacroKind::Macro,
            Some("`where <chunk predicate>` during a chunked rebuild, and nothing otherwise."),
        ),
        dbt(
            "chunk_and",
            &["column"],
            MacroKind::Macro,
            Some("`and <chunk predicate>` during a chunked rebuild, and nothing otherwise."),
        ),
        dbt("get_chunk_filter", &["column"], MacroKind::Macro, None),
        dbt("default__get_chunk_predicate", &["column", "chunks", "chunk"], MacroKind::Macro, None),
        dbt("singlestore__get_columns_in_relation", &["relation"], MacroKind::Macro, None),
        dbt("is_incremental", &[], MacroKind::Macro, None),
        dbt("materialization_table_singlestore", &[], MacroKind::Materialization, None),
        dbt("test_unique", &["model", "column_name"], MacroKind::Test, None),
    ]);
    macros
}

/// A few functions with the texts of the golden.
pub(crate) struct TestFunctions;

pub(crate) const MODEL_DATABASE_NAME: &str = MODEL_DATABASE;

struct Function {
    name: &'static str,
    kind: &'static str,
    snippet: &'static str,
    signature: &'static str,
    parameters: &'static [&'static str],
    purpose: Option<&'static str>,
}

const FUNCTIONS: &[Function] = &[
    Function {
        name: "count",
        kind: "aggregate function",
        snippet: "count($1)",
        signature: "count(value)",
        parameters: &["value"],
        purpose: Some("Counts the rows, or the values that are not NULL."),
    },
    Function {
        name: "max",
        kind: "aggregate function",
        snippet: "max($1)",
        signature: "max(value)",
        parameters: &["value"],
        purpose: Some("The largest value."),
    },
    Function {
        name: "sum",
        kind: "aggregate function",
        snippet: "sum($1)",
        signature: "sum(value)",
        parameters: &["value"],
        purpose: Some("The sum of the values."),
    },
    Function {
        name: "rank",
        kind: "window function",
        snippet: "rank() over ($1)",
        signature: "rank()",
        parameters: &[],
        purpose: None,
    },
    Function {
        name: "row_number",
        kind: "window function",
        snippet: "row_number() over ($1)",
        signature: "row_number()",
        parameters: &[],
        purpose: None,
    },
    Function {
        name: "date_format",
        kind: "date and time",
        snippet: "date_format($1, $2)",
        signature: "date_format(date, format)",
        parameters: &["date", "format"],
        purpose: Some(
            "Formats a date or time as text, by a pattern such as '%Y-%m-%d'.",
        ),
    },
    Function {
        name: "nullif",
        kind: "comparison",
        snippet: "nullif($1, $2)",
        signature: "nullif(value 1, value 2)",
        parameters: &["value 1", "value 2"],
        purpose: None,
    },
    Function {
        name: "coalesce",
        kind: "comparison",
        snippet: "coalesce($1)",
        signature: "coalesce(value, …)",
        parameters: &["value", "…"],
        purpose: Some("Returns the first value that is not NULL."),
    },
];

fn find(name: &str) -> Option<&'static Function> {
    FUNCTIONS
        .iter()
        .find(|function| function.name.eq_ignore_ascii_case(name))
}

impl FunctionCatalogue for TestFunctions {
    fn find_function(&self, name: &str) -> Option<&str> {
        find(name).map(|function| function.name)
    }

    fn list_functions(&self) -> Vec<&str> {
        FUNCTIONS.iter().map(|function| function.name).collect()
    }

    fn describe_signature(&self, name: &str) -> String {
        find(name)
            .map(|function| function.signature.to_string())
            .unwrap_or_default()
    }

    fn prepare_snippet(&self, name: &str) -> String {
        find(name)
            .map(|function| function.snippet.to_string())
            .unwrap_or_default()
    }

    fn describe_kind(&self, name: &str) -> String {
        find(name)
            .map(|function| function.kind.to_string())
            .unwrap_or_default()
    }

    fn list_parameters(&self, name: &str) -> Vec<String> {
        find(name)
            .map(|function| {
                function
                    .parameters
                    .iter()
                    .map(|parameter| parameter.to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn describe_purpose(&self, name: &str) -> Option<String> {
        find(name)?.purpose.map(str::to_string)
    }
}

/// `▮` marks the cursor in a text; the text without it and the offset.
pub(crate) fn split_cursor(text: &str) -> (String, usize) {
    let offset = text.find('▮').expect("a cursor");
    (text.replacen('▮', "", 1), offset)
}

/// The cursor in a model template: a Jinja tag, or the SQL it renders to.
pub(crate) fn locate_in_template(
    fixture: &Fixture,
    template_with_cursor: &str,
    world: &World,
) -> Cursor {
    let (template, offset) = split_cursor(template_with_cursor);
    if let Some(cursor) = locate_jinja_cursor(&template, offset) {
        return Cursor::Jinja(cursor);
    }
    let scratch = fixture.render(&template);
    let at = scratch
        .map
        .locate_in_sql(TextSpan::new(offset, offset))
        .start;
    Cursor::Sql(Box::new(locate_sql_cursor(&scratch.sql, at, world)))
}

/// One line per item: `label | grey | inserted`, the last left out when the label
/// is inserted.
pub(crate) fn render_item(item: &Candidate) -> String {
    let mut parts = vec![item.label.as_str()];
    if !item.grey.is_empty() {
        parts.push(&item.grey);
    }
    if item.insert != item.label {
        parts.push(&item.insert);
    }
    parts.join(" | ")
}

pub(crate) fn render_list(list: &CompletionList) -> Vec<String> {
    list.items.iter().map(render_item).collect()
}
