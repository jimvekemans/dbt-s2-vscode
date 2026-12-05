//! Loading a project from `--artifacts`, as `dbt-s2 --artifacts` does.

use std::collections::HashSet;
use std::path::Path;

use s2_catalog::RelationKey;
use s2_graph::{IndexedProject, index_project};
use s2_lineage::{InjectedModel, LineageContext};
use s2_project::{
    ArtifactProject, NodeKind, ProjectNode, RenderVariant, SourceColumns,
};
use s2_sql::Query;

const EPHEMERAL_CTE_PREFIX: &str = "__dbt__cte__";

pub fn load_artifacts(
    artifacts: &Path,
    project: Option<&Path>,
) -> Result<IndexedProject, String> {
    let mut source = ArtifactProject::open(artifacts);
    if let Some(project) = project
        && project.join("dbt_project.yml").is_file()
    {
        source = source.with_project_directory(project);
    }
    index_project(&mut source, SourceColumns::Auto).map_err(|error| error.to_string())
}

/// Enabled models with a normal render, in id order.
pub fn gather_models(indexed: &IndexedProject) -> Vec<&ProjectNode> {
    indexed
        .snapshot
        .enabled_nodes()
        .filter(|node| node.kind == NodeKind::Model)
        .filter(|node| node.find_render(RenderVariant::Normal).is_some())
        .collect()
}

/// As `s2-graph` builds them.
pub fn gather_injected_models(indexed: &IndexedProject) -> Vec<InjectedModel> {
    let mut injected: Vec<InjectedModel> = Vec::new();
    for node in indexed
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

/// Every relation the catalog or a node knows, lowercased.
pub fn gather_known_relations(indexed: &IndexedProject) -> HashSet<RelationKey> {
    let from_catalog = indexed.catalog.relations().map(|(key, _)| key);
    let from_nodes = indexed.snapshot.enabled_nodes().map(|node| &node.relation);
    from_catalog.chain(from_nodes).map(fold_key).collect()
}

pub fn fold_key(key: &RelationKey) -> RelationKey {
    RelationKey::new(&key.database.to_lowercase(), &key.table.to_lowercase())
}

pub fn prepare_context<'a>(
    indexed: &'a IndexedProject,
    node: &ProjectNode,
    injected: &'a [InjectedModel],
) -> LineageContext<'a> {
    LineageContext {
        schemas: &indexed.catalog,
        default_database: indexed.snapshot.default_database.clone(),
        model: Some(node.relation.clone()),
        injected_models: injected,
    }
}

/// The traced lineage of `query`, `None` when the resolver panics.
pub fn trace_safely(
    query: &Query,
    text: &s2_sql::SqlText,
    context: &LineageContext,
) -> Option<s2_lineage::QueryLineage> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s2_lineage::trace_query(query, text, context)
    }))
    .ok()
}

/// Runs `work` on a thread with a large stack: deep generated SQL recurses deeply.
pub fn run_with_large_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn_scoped(scope, work)
            .expect("a worker thread starts")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}
