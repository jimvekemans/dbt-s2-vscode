//! Snapshot parts from the fork's in-memory results: nodes from its manifest, renders
//! from compiled code and recorded spans.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use dbt_compilation::traits::CompiledProject;
use dbt_schemas::schemas::manifest::build_manifest;

use s2_project::{
    CompiledRender, Materialization, NodeId, NodeKind, ProblemKind, ProjectNode,
    ProjectSnapshot, RenderProblem, RenderVariant, prepare_snapshot_from_manifest,
};
use s2_sourcemap::{RenderSpans, SourceMap};

use crate::EngineError;

/// Nodes, configs and declared columns as the fork resolved them; no renders.
pub(crate) fn prepare_base_snapshot(
    compiled: &dyn CompiledProject,
    project_dir: &Path,
) -> Result<ProjectSnapshot, EngineError> {
    let manifest = build_manifest("dbt-s2", compiled.resolved_state());
    let text =
        serde_json::to_string(&manifest).map_err(|error| EngineError::Compile {
            project: project_dir.to_path_buf(),
            message: format!("cannot serialize the manifest: {error}"),
        })?;
    prepare_snapshot_from_manifest(&text, Some(project_dir)).map_err(|error| {
        EngineError::Compile {
            project: project_dir.to_path_buf(),
            message: error.to_string(),
        }
    })
}

/// Enabled models and snapshots, with the variants each one renders in.
pub(crate) fn gather_rendered_nodes(
    snapshot: &ProjectSnapshot,
) -> Vec<(&ProjectNode, Vec<RenderVariant>)> {
    snapshot
        .enabled_nodes()
        .filter(|node| matches!(node.kind, NodeKind::Model | NodeKind::Snapshot))
        .map(|node| {
            let mut variants = vec![RenderVariant::Normal];
            if node.config.materialization == Materialization::Incremental {
                variants.push(RenderVariant::FullRefresh);
            }
            (node, variants)
        })
        .collect()
}

pub(crate) fn has_incremental_models(snapshot: &ProjectSnapshot) -> bool {
    gather_rendered_nodes(snapshot)
        .iter()
        .any(|(_, variants)| variants.contains(&RenderVariant::FullRefresh))
}

/// Where a node's template lives: the project for its own nodes, the package
/// directory for a package's.
pub(crate) fn find_template_path(
    snapshot: &ProjectSnapshot,
    node: &ProjectNode,
    project_dir: &Path,
    install_path: &Path,
) -> Option<PathBuf> {
    let file_path = node.file_path.as_ref()?;
    let package = node.id.0.split('.').nth(1)?;
    match package == snapshot.project_name {
        true => Some(project_dir.join(file_path)),
        false => Some(install_path.join(package).join(file_path)),
    }
}

pub(crate) fn prepare_render(
    variant: RenderVariant,
    sql: &str,
    template: Option<&str>,
    spans: Option<RenderSpans>,
    compiled_path: Option<PathBuf>,
) -> CompiledRender {
    let source_map = template.map(|template| {
        SourceMap::from_render_spans(&spans.unwrap_or_default(), template, sql)
    });
    CompiledRender {
        variant,
        sql: sql.to_string(),
        compiled_path,
        source_map,
    }
}

/// As the fork writes it: `<target>/compiled/<package>/<original file path>`.
pub(crate) fn prepare_compiled_path(
    target_dir: &Path,
    node: &ProjectNode,
) -> Option<PathBuf> {
    let package = node.id.0.split('.').nth(1)?;
    let file_path = node.file_path.as_ref()?;
    Some(target_dir.join("compiled").join(package).join(file_path))
}

/// What a model whose text renders to nothing is told.
pub(crate) const NO_SQL: &str = "the engine produced no SQL for it";

/// Renders and their problems, by node and variant.
#[derive(Debug, Clone, Default)]
pub(crate) struct RenderStore {
    pub renders: BTreeMap<(NodeId, RenderVariant), CompiledRender>,
    pub failures: HashMap<(NodeId, RenderVariant), String>,
}

impl RenderStore {
    /// `base` with every enabled model's renders, or a problem saying why it has none.
    pub fn assemble(&self, base: &ProjectSnapshot) -> ProjectSnapshot {
        let mut snapshot = base.clone();
        let mut problems = Vec::new();
        let wanted: Vec<(NodeId, Vec<RenderVariant>)> = gather_rendered_nodes(base)
            .into_iter()
            .map(|(node, variants)| (node.id.clone(), variants))
            .collect();
        for (id, variants) in wanted {
            let node = snapshot
                .nodes
                .get_mut(&id)
                .expect("node from the same snapshot");
            for variant in variants {
                let key = (id.clone(), variant);
                match self.renders.get(&key) {
                    Some(render) => node.renders.push(render.clone()),
                    None => problems.push(RenderProblem {
                        node: id.clone(),
                        variant,
                        kind: ProblemKind::NotCompiled,
                        message: self
                            .failures
                            .get(&key)
                            .cloned()
                            .unwrap_or_else(|| NO_SQL.to_string()),
                    }),
                }
            }
        }
        snapshot.problems = problems;
        snapshot
    }

    /// Drops what belongs to nodes no longer in the project.
    pub fn retain_nodes(&mut self, snapshot: &ProjectSnapshot) {
        self.renders
            .retain(|(id, _), _| snapshot.nodes.contains_key(id));
        self.failures
            .retain(|(id, _), _| snapshot.nodes.contains_key(id));
    }
}

/// What a render of `wanted` schedules: the nodes, plus the ephemeral models they
/// paste in (their SQL comes from the ephemeral model's own render).
pub(crate) fn gather_schedule(
    snapshot: &ProjectSnapshot,
    wanted: impl IntoIterator<Item = NodeId>,
) -> Vec<String> {
    let mut scheduled: BTreeSet<NodeId> = BTreeSet::new();
    let mut pending: Vec<NodeId> = wanted.into_iter().collect();
    while let Some(id) = pending.pop() {
        let Some(node) = snapshot.nodes.get(&id) else {
            continue;
        };
        if !scheduled.insert(id.clone()) {
            continue;
        }
        let ephemeral_parents = node.depends_on.iter().filter(|parent| {
            snapshot
                .nodes
                .get(*parent)
                .is_some_and(ProjectNode::is_ephemeral)
        });
        pending.extend(ephemeral_parents.cloned());
    }
    scheduled.into_iter().map(|id| id.0).collect()
}

/// Ephemeral models are pasted into their dependents as CTEs, so a dependent's SQL
/// changes with them; the fork only evicts the changed node itself.
pub(crate) fn gather_ephemeral_dependents(
    snapshot: &ProjectSnapshot,
    changed: &BTreeSet<NodeId>,
) -> BTreeSet<NodeId> {
    let mut children: HashMap<&NodeId, Vec<&NodeId>> = HashMap::new();
    for node in snapshot.enabled_nodes() {
        for parent in &node.depends_on {
            children.entry(parent).or_default().push(&node.id);
        }
    }
    let mut pending: Vec<&NodeId> = changed
        .iter()
        .filter(|id| {
            snapshot
                .nodes
                .get(*id)
                .is_some_and(ProjectNode::is_ephemeral)
        })
        .collect();
    let mut dependents = BTreeSet::new();
    while let Some(id) = pending.pop() {
        for child in children.get(id).into_iter().flatten() {
            if dependents.insert((*child).clone())
                && snapshot.nodes[*child].is_ephemeral()
            {
                pending.push(child);
            }
        }
    }
    dependents
}
