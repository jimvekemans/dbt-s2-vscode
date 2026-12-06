//! Loading a project from `--artifacts`, as `dbt-s2 --artifacts` does.

use std::path::Path;

use s2_graph::{IndexedProject, index_project};
use s2_lineage::InjectedModel;
use s2_project::{
    ArtifactProject, NodeKind, ProjectNode, RenderVariant, SourceColumns,
};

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
