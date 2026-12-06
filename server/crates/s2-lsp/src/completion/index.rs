//! What completion knows of the project: the parts of `s2_complete::World` that do
//! not depend on the file, made when the project is read and carried from one read
//! to the next, so a save counts only the models that changed.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::time::{Duration, Instant};

use s2_catalog::SchemaLookup;
use s2_complete::{
    DeclaredColumns, MacroHome, MacroInfo, MacroKind, ModelColumn, ModelInfo,
    ModelKind, ModelUse, ProjectVariable, SourceInfo, UsageCounts, gather_macro_calls,
    prepare_model_use_from,
};
use s2_draft::{ProjectNames, ScratchModel, ScratchSource};
use s2_engine::{MacroFact, MacroFactKind};
use s2_lineage::{InjectedModel, Transform};
use s2_project::{
    Materialization, NodeId, NodeKind, ProjectNode, RenderVariant, TableKind,
};
use std::ops::ControlFlow;

use s2_sourcemap::TextSpan;
use s2_sql::sqlparser::ast::{Expr, Query, Visit, Visitor};
use s2_sql::{SqlText, find_model_query, locate_span, parse_statements};

use crate::analysis::ProjectIndex;
use crate::hover::{gather_project_variables, read_macro};
use crate::symbols::display_path;

const EPHEMERAL_CTE_PREFIX: &str = "__dbt__cte__";

/// What one model's counts were made from.
#[derive(Debug, Clone)]
struct KeptUse {
    sql: u64,
    template: u64,
    functions: Vec<String>,
    macros: Vec<String>,
    used: ModelUse,
}

#[derive(Debug, Clone, Default)]
pub struct CompletionIndex {
    pub models: Vec<ModelInfo>,
    pub sources: Vec<SourceInfo>,
    pub macros: Vec<MacroInfo>,
    pub variables: Vec<ProjectVariable>,
    pub usage: UsageCounts,
    /// What `ref` and `source` name, for filling in a text that was not analysed.
    pub names: ProjectNames,
    pub injected: Vec<InjectedModel>,
    /// What making this index cost.
    pub work: CountWork,
    kept: BTreeMap<NodeId, KeptUse>,
}

/// How much of a read was done again; for the report of a save.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CountWork {
    pub models: usize,
    /// Models whose SQL was parsed again.
    pub parsed: usize,
    /// Models whose counts were taken out and put in again.
    pub recounted: usize,
    /// The counting alone, and the whole index.
    pub counting: Duration,
    pub total: Duration,
}

impl CompletionIndex {
    /// `previous` is the index of the read before: models whose SQL and template did
    /// not change are not parsed again, and only the models whose use changed are
    /// counted again.
    pub fn build(
        project: &ProjectIndex,
        engine_macros: &[MacroFact],
        previous: Option<&CompletionIndex>,
    ) -> CompletionIndex {
        let started = Instant::now();
        let snapshot = &project.project.snapshot;
        let mut models = Vec::new();
        let mut sources = Vec::new();
        let mut names = ProjectNames::default();
        for node in snapshot.enabled_nodes() {
            match node.kind {
                NodeKind::Source => {
                    let source = describe_source(project, node);
                    names.sources.push(ScratchSource {
                        source: source.source.clone(),
                        table: source.table.clone(),
                        relation: format!(
                            "{}.{}",
                            source.relation.database, source.relation.table
                        ),
                    });
                    sources.push(source);
                }
                kind => {
                    let kind = match kind {
                        NodeKind::Seed => ModelKind::Seed,
                        NodeKind::Snapshot => ModelKind::Snapshot,
                        _ => ModelKind::Model,
                    };
                    names.models.push(ScratchModel {
                        name: node.name.clone(),
                        relation: format!(
                            "{}.{}",
                            node.relation.database, node.relation.table
                        ),
                    });
                    models.push(describe_model(project, node, kind));
                }
            }
        }
        let mut index = CompletionIndex {
            models,
            sources,
            macros: gather_macros(project, engine_macros),
            variables: gather_project_variables(
                &project.root,
                &project.project.snapshot.project_name,
            ),
            usage: UsageCounts::default(),
            names,
            injected: gather_injected_models(project),
            work: CountWork::default(),
            kept: BTreeMap::new(),
        };
        let counting = Instant::now();
        index.work = index.count_uses(project, previous);
        index.work.counting = counting.elapsed();
        index.work.total = started.elapsed();
        index
    }

    fn count_uses(
        &mut self,
        project: &ProjectIndex,
        previous: Option<&CompletionIndex>,
    ) -> CountWork {
        let mut work = CountWork::default();
        let empty = BTreeMap::new();
        let before = previous.map_or(&empty, |previous| &previous.kept);
        self.usage = previous
            .map_or_else(UsageCounts::default, |previous| previous.usage.clone());
        for node in project
            .project
            .snapshot
            .enabled_nodes()
            .filter(|node| node.kind == NodeKind::Model)
        {
            let Some(render) = node.find_render(RenderVariant::Normal) else {
                continue;
            };
            let Some(variant) =
                project
                    .project
                    .lineage
                    .find_node(&node.id)
                    .and_then(|lineage| {
                        lineage
                            .variants
                            .iter()
                            .find(|variant| variant.variant == RenderVariant::Normal)
                    })
            else {
                continue;
            };
            work.models += 1;
            let template = project.find_template(&node.id).unwrap_or_default();
            let (sql_hash, template_hash) = (hash_of(&render.sql), hash_of(template));
            let old = before.get(&node.id);
            let (functions, macros) = match old {
                Some(old) if old.sql == sql_hash && old.template == template_hash => {
                    (old.functions.clone(), old.macros.clone())
                }
                _ => {
                    work.parsed += 1;
                    let parsed = parse_statements(&render.sql);
                    let produced =
                        render.source_map.as_ref().map_or_else(Vec::new, |map| {
                            map.gather_produced_spans(render.sql.len())
                        });
                    let functions = find_model_query(&parsed)
                        .map(|query| {
                            gather_written_calls(query, &parsed.text, &produced)
                        })
                        .unwrap_or_default();
                    (functions, gather_macro_calls(template))
                }
            };
            let used = prepare_model_use_from(
                &node.name,
                &variant.lineage,
                functions.clone(),
                macros.clone(),
            );
            if old.is_none_or(|old| old.used != used) {
                work.recounted += 1;
                if let Some(old) = old {
                    self.usage.remove_model(&old.used);
                }
                self.usage.add_model(&used);
            }
            self.kept.insert(
                node.id.clone(),
                KeptUse {
                    sql: sql_hash,
                    template: template_hash,
                    functions,
                    macros,
                    used,
                },
            );
        }
        for (id, old) in before {
            if !self.kept.contains_key(id) {
                work.recounted += 1;
                self.usage.remove_model(&old.used);
            }
        }
        work
    }
}

/// The functions the model's own text calls: what a macro wrote into the SQL (a chunk
/// predicate) is no call anyone typed.
fn gather_written_calls(
    query: &Query,
    text: &SqlText,
    produced: &[TextSpan],
) -> Vec<String> {
    struct Calls<'a> {
        text: &'a SqlText,
        produced: &'a [TextSpan],
        found: Vec<String>,
    }
    impl Visitor for Calls<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
            if let Expr::Function(function) = expr
                && let Some(name) =
                    function.name.0.last().and_then(|part| part.as_ident())
            {
                let at = locate_span(self.text, name.span);
                let written = at.is_none_or(|at| {
                    !self
                        .produced
                        .iter()
                        .any(|made| made.start < at.end && at.start < made.end)
                });
                if written {
                    self.found.push(name.value.to_lowercase());
                }
            }
            ControlFlow::Continue(())
        }
    }
    let mut calls = Calls {
        text,
        produced,
        found: Vec::new(),
    };
    let _ = query.visit(&mut calls);
    calls.found
}

fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn describe_model(
    project: &ProjectIndex,
    node: &ProjectNode,
    kind: ModelKind,
) -> ModelInfo {
    let config = &node.config;
    let materialized = match (config.materialization, config.table_kind) {
        (Materialization::Table, TableKind::Reference) => "reference table",
        (Materialization::Table, _) => "table",
        (Materialization::View, _) => "view",
        (Materialization::Incremental, _) => "incremental",
        (Materialization::Ephemeral, _) => "ephemeral",
        (Materialization::Seed, _) => "seed",
        (Materialization::Other, _) => "model",
    };
    let key_columns = [
        &config.shard_key,
        &config.sort_key,
        &config.primary_key,
        &config.unique_key,
        &config.unique_table_key,
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect();
    let copies = |name: &str| {
        let lineage = project.find_lineage(&node.id)?;
        let output = lineage
            .variants
            .first()?
            .lineage
            .outputs
            .iter()
            .find(|output| output.name.eq_ignore_ascii_case(name))?;
        match (output.transform, output.inputs.as_slice()) {
            (Transform::Copied | Transform::Renamed, [only]) => {
                Some(only.column.clone())
            }
            _ => None,
        }
    };
    let columns = project
        .project
        .catalog
        .find_relation(&node.relation)
        .map(|(_, schema)| {
            schema
                .columns
                .iter()
                .map(|column| ModelColumn {
                    name: column.name.clone(),
                    data_type: column.data_type.clone(),
                    copies: copies(&column.name),
                })
                .collect()
        })
        .unwrap_or_default();
    ModelInfo {
        name: node.name.clone(),
        kind,
        relation: node.relation.clone(),
        materialized: materialized.to_string(),
        key_columns,
        file: node
            .file_path
            .as_ref()
            .map(|path| display_path(path))
            .unwrap_or_default(),
        columns,
    }
}

/// `source.<package>.<source>.<table>`.
fn describe_source(project: &ProjectIndex, node: &ProjectNode) -> SourceInfo {
    let source = node.id.0.split('.').nth(2).unwrap_or_default().to_string();
    let columns = match project.project.catalog.find_relation(&node.relation) {
        Some((_, schema)) if !schema.columns.is_empty() => DeclaredColumns::Declared(
            schema
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect(),
        ),
        _ => DeclaredColumns::NotDeclared,
    };
    SourceInfo {
        source,
        table: node.name.clone(),
        relation: node.relation.clone(),
        columns,
    }
}

/// As `s2-graph` makes them: an ephemeral model is read as a CTE of this name.
fn gather_injected_models(project: &ProjectIndex) -> Vec<InjectedModel> {
    let mut injected: Vec<InjectedModel> = Vec::new();
    for node in project
        .project
        .snapshot
        .enabled_nodes()
        .filter(|node| node.is_ephemeral())
    {
        for name in [&node.relation.table, &node.name] {
            let cte_name = format!("{EPHEMERAL_CTE_PREFIX}{name}");
            if !injected.iter().any(|known| known.cte_name == cte_name) {
                injected.push(InjectedModel {
                    cte_name,
                    relation: node.relation.clone(),
                });
            }
        }
    }
    injected
}

/// The macros the engine knows, each with the file of the project or package that
/// defines it, or the package the fork ships it in. Without the engine's facts the
/// project's and packages' files stand in.
fn gather_macros(project: &ProjectIndex, engine: &[MacroFact]) -> Vec<MacroInfo> {
    let mut macros: Vec<MacroInfo> = Vec::new();
    for fact in engine {
        let file = project.find_macro_definition(&fact.name);
        let kind = match fact.kind {
            MacroFactKind::Macro => MacroKind::Macro,
            MacroFactKind::Materialization => MacroKind::Materialization,
            MacroFactKind::Test => MacroKind::Test,
        };
        let (home, comment) = match file {
            Some((path, line)) => {
                describe_home_of_file(project, path, line, &fact.name, &fact.package)
            }
            None => (MacroHome::Package(fact.package.clone()), None),
        };
        macros.push(MacroInfo {
            name: fact.name.clone(),
            parameters: fact.parameters.clone(),
            home,
            kind,
            comment: comment.filter(|_| kind == MacroKind::Macro),
        });
    }
    if engine.is_empty() {
        for (name, path, line) in project.macro_definitions() {
            let (home, comment) = describe_home_of_file(project, path, line, name, "");
            let parameters = std::fs::read_to_string(path)
                .ok()
                .map(|text| read_macro(&text, name, line).0)
                .unwrap_or_default();
            macros.push(MacroInfo {
                name: name.to_string(),
                parameters,
                home,
                kind: MacroKind::Macro,
                comment,
            });
        }
    }
    macros.sort_by(|left, right| left.name.cmp(&right.name));
    macros
}

/// A file of the project, or a package's name; and the comment above the macro.
fn describe_home_of_file(
    project: &ProjectIndex,
    path: &Path,
    line: u32,
    name: &str,
    package: &str,
) -> (MacroHome, Option<String>) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let comment = read_macro(&text, name, line).1;
    let Some(relative) = project.relative_path(path) else {
        return (MacroHome::Package(package.to_string()), comment);
    };
    let mut parts = relative.components();
    let first = parts.next().map(|part| part.as_os_str().to_string_lossy());
    let is_package = first.as_deref().is_some_and(|folder| {
        folder == "dbt_packages"
            || folder == "dbt_modules"
            || project.packages_folder().is_some_and(|folder| {
                !folder.as_os_str().is_empty() && relative.starts_with(folder)
            })
    });
    match (is_package, parts.next()) {
        (true, Some(name)) => (
            MacroHome::Package(name.as_os_str().to_string_lossy().to_string()),
            comment,
        ),
        _ => (MacroHome::File(display_path(&relative)), comment),
    }
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../tests/support/generated.rs"]
mod generated;

#[cfg(test)]
mod tests {
    use std::hint::black_box;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use s2_engine::{EngineOptions, EngineProject};
    use s2_graph::index_project;
    use s2_project::SourceColumns;

    use super::generated;
    use crate::analysis::{Analysis, EngineFacts, Staleness};

    /// The names a profile asks of the environment get placeholders, once.
    fn use_offline_environment(dir: &Path) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let found =
                s2_engine::gather_offline_environment(&EngineOptions::for_project(dir))
                    .expect("an environment");
            for placeholder in found {
                // SAFETY: only std reads the environment in these tests.
                #[allow(unsafe_code)]
                unsafe {
                    std::env::set_var(&placeholder.name, &placeholder.value)
                };
            }
        });
    }

    fn read_project(dir: &Path, previous: Option<&Analysis>) -> Analysis {
        use_offline_environment(dir);
        let mut engine = EngineProject::open(
            EngineOptions::for_project(dir).cache_in(&dir.with_extension("cache")),
        )
        .expect("a project");
        let indexed =
            index_project(&mut engine, SourceColumns::Auto).expect("an index");
        let facts = EngineFacts {
            macro_names: engine.gather_macro_names(),
            macros: engine.gather_macro_facts(),
            folders: engine.gather_project_folders(),
            previous: previous.map(|analysis| analysis.completion_arc()),
        };
        let root = engine.project_dir().to_path_buf();
        Analysis::build(indexed, root, Staleness::default(), facts)
    }

    fn copy_directory(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_directory(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("s2-completion-index-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn use_counts_follow_a_save_without_counting_the_project_again() {
        let dir = scratch("save");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lint_vault");
        copy_directory(&fixture, &dir);
        let first = read_project(&dir, None);
        let models = first.completion().work.models;
        assert!(models > 10, "{models} models");
        assert_eq!(
            first.completion().work.parsed,
            models,
            "the first read parses all"
        );

        let again = read_project(&dir, Some(&first));
        let work = again.completion().work;
        assert_eq!(
            (work.parsed, work.recounted),
            (0, 0),
            "a read of the same files"
        );
        assert_eq!(again.completion().usage, first.completion().usage);

        let file = dir.join("models/marts/customer_orders.sql");
        let saved = std::fs::read_to_string(&file).unwrap();
        let changed = saved.replace(
            "    sum(amount) as total_amount,",
            "    sum(amount) as total_amount,\n    min(order_ts) as first_order_ts,\n    crc32(customer_bk) as bucket,",
        );
        assert_ne!(saved, changed);
        std::fs::write(&file, changed).unwrap();
        let second = read_project(&dir, Some(&first));
        let work = second.completion().work;
        assert_eq!(
            work.parsed, 1,
            "only the saved model is parsed again: {work:?}"
        );
        assert!(
            (1..=3).contains(&work.recounted),
            "only the saved model and what reads it: {work:?}"
        );
        let from_scratch = read_project(&dir, None);
        assert_eq!(
            second.completion().usage,
            from_scratch.completion().usage,
            "the counts after a save are the counts of a fresh read"
        );
        assert!(
            second.completion().usage.count_function_calls("crc32")
                > first.completion().usage.count_function_calls("crc32")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `cargo test --release -p s2-lsp --lib -- --ignored --nocapture a_save_costs`
    #[test]
    #[ignore = "a measurement, not a check"]
    fn a_save_costs_little_on_a_large_project() {
        let dir = scratch("large");
        generated::generate_project(
            &dir,
            &generated::Size {
                models: 2_000,
                source_tables: 30,
                columns_per_table: 12,
            },
        );
        let first = read_project(&dir, None);
        let work = first.completion().work;
        println!("first read: {work:?}");
        let file = dir.join("models/marts/m_1.sql");
        let saved = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, saved.replace("select *", "select 1 as one, *")).unwrap();
        let second = read_project(&dir, Some(&first));
        println!("after a save: {:?}", second.completion().work);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A key column of one model read by 500 of 2,000: what a column card and a list
    /// cost while a save is unread.
    /// `cargo test [--release] -p s2-lsp --lib -- --ignored --nocapture a_request_costs`
    #[test]
    #[ignore = "a measurement, not a check"]
    fn a_request_costs_little_on_a_large_project() {
        let dir = scratch("requests");
        generated::generate_project(
            &dir,
            &generated::Size {
                models: 1_500,
                source_tables: 30,
                columns_per_table: 20,
            },
        );
        let wide: Vec<String> = ["`key`", "name", "amount", "created_ts"]
            .into_iter()
            .map(str::to_string)
            .chain((4..18).map(|column| format!("extra_{column}")))
            .collect();
        for index in 0..500 {
            let text = format!(
                "select {} from {{{{ ref('hub_0') }}}}\nwhere amount > {index}\n",
                wide.join(", ")
            );
            std::fs::write(dir.join(format!("models/marts/fan_{index}.sql")), text)
                .unwrap();
        }
        let analysis = read_project(&dir, None);
        let node = analysis
            .project
            .snapshot
            .enabled_nodes()
            .find(|node| node.name == "hub_0")
            .map(|node| node.id.clone())
            .unwrap();
        let column = s2_graph::ColumnId::new(&node, "key");
        let time = |what: &str, mut run: Box<dyn FnMut() + '_>| {
            run();
            let started = Instant::now();
            for _ in 0..20 {
                run();
            }
            println!(
                "{what}: {:.2} ms",
                started.elapsed().as_secs_f64() * 1e3 / 20.0
            );
        };
        let columns: usize = analysis
            .completion()
            .models
            .iter()
            .map(|model| model.columns.len())
            .sum();
        println!(
            "{} models, {columns} columns",
            analysis.project.snapshot.enabled_nodes().count()
        );
        let feeds = crate::hover::describe_column(&analysis, &column)
            .feeds
            .unwrap();
        println!("the key feeds {feeds:?}");
        time(
            "the card of the key column",
            Box::new(|| {
                let facts = crate::hover::describe_column(&analysis, &column);
                assert!(facts.feeds.is_some_and(|feeds| feeds.models >= 500));
                black_box(&facts);
            }),
        );
        let unread = vec![PathBuf::from("models/marts/just_saved.sql")];
        time(
            "the models of a list, a save unread",
            Box::new(|| {
                let known = crate::completion::Known::find(Some(&analysis), &unread);
                assert_eq!(known.unread_models.len(), 1);
            }),
        );
        time(
            "the models of a list, nothing unread",
            Box::new(|| {
                let known = crate::completion::Known::find(Some(&analysis), &[]);
                assert!(known.unread_models.is_empty());
            }),
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
