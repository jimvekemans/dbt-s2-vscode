//! Snapshot parts from the fork's in-memory results: nodes from its manifest, renders
//! from compiled code and recorded spans.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use dbt_compilation::traits::CompiledProject;
use dbt_schemas::schemas::manifest::build_manifest;
use dbt_yaml::Value;

use s2_project::{
    CompiledRender, Materialization, NodeId, NodeKind, ProblemKind, ProjectNode,
    ProjectSnapshot, RenderProblem, RenderVariant, prepare_snapshot_from_manifest,
};
use s2_sourcemap::{RenderSpans, SourceMap};

use crate::EngineError;
use crate::connection::gather_target_names;
use crate::environment::{
    NamedValues, gather_shown_names, read_environment_variables, reads_environment,
};
use crate::packages::find_install_path;
use crate::reads::ReachingMacros;
use crate::settings::drop_environment_settings;

/// Nodes, configs and declared columns as the fork resolved them; no renders.
pub(crate) fn prepare_base_snapshot(
    compiled: &dyn CompiledProject,
    project_dir: &Path,
    given: Option<&BTreeSet<String>>,
) -> Result<ProjectSnapshot, EngineError> {
    let manifest = build_manifest("dbt-s2", compiled.resolved_state());
    let text =
        serde_json::to_string(&manifest).map_err(|error| EngineError::Compile {
            project: project_dir.to_path_buf(),
            message: format!("cannot serialize the manifest: {error}"),
        })?;
    let mut snapshot = prepare_snapshot_from_manifest(&text, Some(project_dir))
        .map_err(|error| EngineError::Compile {
            project: project_dir.to_path_buf(),
            message: error.to_string(),
        })?;
    let target = gather_target_names(compiled);
    drop_environment_types(&mut snapshot, project_dir, &target, given);
    Ok(snapshot)
}

/// A YAML file as the engine reads it: parsed, or, when it does not parse, whether its
/// text reads the environment.
pub(crate) struct Yaml {
    pub document: Option<Value>,
    pub reads: bool,
}

pub(crate) fn read_yaml(path: &Path, variables: &BTreeSet<String>) -> Yaml {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Yaml {
            document: None,
            reads: false,
        };
    };
    match parse_yaml(&text) {
        Some(document) => Yaml {
            document: Some(document),
            reads: false,
        },
        None => Yaml {
            document: None,
            reads: reads_environment(&text, variables),
        },
    }
}

/// The document of YAML text, which the fork also reads past a leading byte order mark.
pub(crate) fn parse_yaml(text: &str) -> Option<Value> {
    dbt_yaml::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()
}

/// Notes where the SQL of each render holds the value of a variable the project names:
/// no problem quotes what Jinja wrote there.
fn hold_named_values(snapshot: &mut ProjectSnapshot, named: &NamedValues) {
    for node in snapshot.nodes.values_mut() {
        for render in &mut node.renders {
            if let Some(source_map) = render.source_map.as_mut() {
                source_map.hold_values(named.find_in(&render.sql));
            }
        }
    }
}

/// A type that YAML writes from the environment is no declared type: no catalog, card or
/// inference takes it. A file that cannot be parsed and reads the environment loses all
/// its types; one that cannot be read leaves them.
fn drop_environment_types(
    snapshot: &mut ProjectSnapshot,
    project_dir: &Path,
    target: &BTreeSet<String>,
    given: Option<&BTreeSet<String>>,
) {
    let variables =
        read_environment_variables(project_dir, &find_install_path(project_dir));
    let named =
        NamedValues::gather(project_dir, &gather_shown_names(snapshot, target), given);
    let mut documents: HashMap<PathBuf, Yaml> = HashMap::new();
    for node in snapshot.nodes.values_mut() {
        let Some(yaml) = node.yaml_path.clone() else {
            continue;
        };
        if node
            .declared_columns
            .iter()
            .all(|column| column.data_type.is_none())
        {
            continue;
        }
        let yaml = documents
            .entry(yaml.clone())
            .or_insert_with(|| read_yaml(&project_dir.join(&yaml), &variables));
        if yaml.reads {
            for declared in &mut node.declared_columns {
                declared.data_type = None;
            }
            continue;
        }
        let columns = yaml
            .document
            .as_ref()
            .and_then(|document| find_yaml_entry(document, node))
            .and_then(|entry| entry.get("columns"))
            .and_then(Value::as_sequence);
        for declared in &mut node.declared_columns {
            let written = columns
                .and_then(|columns| {
                    columns
                        .iter()
                        .find(|column| is_named(column, &declared.name))
                })
                .and_then(|column| column.get("data_type"))
                .and_then(Value::as_str);
            if written.is_some_and(|text| reads_environment(text, &variables)) {
                declared.data_type = None;
                continue;
            }
            // What the YAML writes as a literal tells nothing the repository does not; any
            // other type that holds the value of a variable the project names read it.
            let literal = written.is_some_and(|text| {
                !text.contains("{{")
                    && !text.contains("{%")
                    && declared.data_type.as_deref() == Some(text)
            });
            if !literal
                && declared
                    .data_type
                    .as_deref()
                    .is_some_and(|text| named.held_by(text))
            {
                declared.data_type = None;
            }
        }
    }
}

/// The entry of a node in the YAML file that declares it.
pub(crate) fn find_yaml_entry<'v>(
    document: &'v Value,
    node: &ProjectNode,
) -> Option<&'v Value> {
    let named = |section: &'v Value, key: &str, name: &str| {
        section
            .get(key)?
            .as_sequence()?
            .iter()
            .find(|entry| is_named(entry, name))
    };
    match node.kind {
        NodeKind::Source => {
            let source = node.id.0.split('.').nth(2)?;
            named(named(document, "sources", source)?, "tables", &node.name)
        }
        NodeKind::Model => named(document, "models", &node.name),
        NodeKind::Seed => named(document, "seeds", &node.name),
        NodeKind::Snapshot => named(document, "snapshots", &node.name),
    }
}

/// The `sources:` entry a source table belongs to.
pub(crate) fn find_yaml_parent<'v>(
    document: &'v Value,
    node: &ProjectNode,
) -> Option<&'v Value> {
    let source = node.id.0.split('.').nth(2)?;
    document
        .get("sources")?
        .as_sequence()?
        .iter()
        .find(|entry| is_named(entry, source))
}

fn is_named(entry: &Value, name: &str) -> bool {
    entry
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|written| written.eq_ignore_ascii_case(name))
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
    pub fn assemble(
        &self,
        base: &ProjectSnapshot,
        project_dir: &Path,
        reaching_macros: &ReachingMacros,
        target: &BTreeSet<String>,
        given: Option<&BTreeSet<String>>,
    ) -> ProjectSnapshot {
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
        let named = NamedValues::gather(
            project_dir,
            &gather_shown_names(&snapshot, target),
            given,
        );
        drop_environment_settings(&mut snapshot, project_dir, reaching_macros, &named);
        hold_named_values(&mut snapshot, &named);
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

/// The nodes whose template or CSV is a changed file or the file of an impacted node,
/// as the fork's former `CacheChanges` schedule picked them by path. By file rather
/// than by the impacted ids alone: a model whose file failed to load the time before
/// is new to the fork now, and only its file names it.
pub(crate) fn gather_changed_schedule<'a>(
    snapshot: &ProjectSnapshot,
    changed_files: impl IntoIterator<Item = &'a Path>,
    impacted: &HashSet<String>,
) -> Vec<String> {
    let mut files: HashSet<&Path> = changed_files.into_iter().collect();
    files.extend(
        snapshot
            .nodes
            .values()
            .filter(|node| impacted.contains(&node.id.0))
            .filter_map(|node| node.file_path.as_deref()),
    );
    let is_template = |path: &Path| {
        path.extension()
            .is_some_and(|extension| extension == "sql" || extension == "csv")
    };
    snapshot
        .nodes
        .values()
        .filter(|node| {
            node.file_path
                .as_deref()
                .is_some_and(|path| is_template(path) && files.contains(path))
        })
        .map(|node| node.id.0.clone())
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yaml_file_that_does_not_parse_says_whether_its_text_reads_the_environment() {
        let folder = std::env::temp_dir()
            .join(format!("dbt-s2-read-yaml-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, text: &str| {
            let path = folder.join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let variables = BTreeSet::new();
        let reading =
            read_yaml(&write("a.yml", "a: [\n{{ env_var('X') }}"), &variables);
        let plain = read_yaml(&write("b.yml", "a: [\nplain"), &variables);
        let parsed = read_yaml(&write("c.yml", "a: 1\n"), &variables);
        let missing = read_yaml(&folder.join("none.yml"), &variables);
        let _ = std::fs::remove_dir_all(&folder);
        assert!(reading.document.is_none() && reading.reads);
        assert!(plain.document.is_none() && !plain.reads);
        assert!(parsed.document.is_some() && !parsed.reads);
        assert!(missing.document.is_none() && !missing.reads);
    }
}
