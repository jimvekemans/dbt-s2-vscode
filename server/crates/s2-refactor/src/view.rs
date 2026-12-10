//! A model as the lineage and the source map have it: each render with its names
//! placed in the compiled SQL and in the template.

use std::path::{Path, PathBuf};

use s2_graph::{ColumnId, NodeLineage};
use s2_lineage::{BaseColumn, QueryLineage, SymbolKind, SymbolTarget};
use s2_project::{CompiledRender, NodeId, ProjectNode, RenderVariant};
use s2_sourcemap::TemplateLocation;
use s2_sql::{SqlText, TextSpan, locate_span};

use crate::World;
use crate::syntax::{Syntax, read_syntax};

/// The comment that opens the wrapper the engine puts around a model's select.
const EPHEMERAL_WRAPPER: &str = "EPHEMERAL-SELECT-WRAPPER-START";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Definition(TextSpan),
    Column(BaseColumn),
    Relation(s2_catalog::RelationKey),
}

#[derive(Debug, Clone)]
pub(crate) struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub at: TextSpan,
    pub targets: Vec<Target>,
}

pub(crate) struct RenderView<'w> {
    pub variant: RenderVariant,
    pub render: &'w CompiledRender,
    pub lineage: &'w QueryLineage,
    pub compiled: SqlText,
    pub syntax: Syntax,
    /// In the order of the lineage's symbols.
    pub symbols: Vec<Symbol>,
}

pub(crate) struct ModelView<'w> {
    pub node: &'w ProjectNode,
    pub lineage: &'w NodeLineage,
    pub path: PathBuf,
    pub template: SqlText,
    /// The `{{ }}` and `{% %}` tags of the template.
    pub tags: Vec<TextSpan>,
    pub renders: Vec<RenderView<'w>>,
}

/// Where a name of the compiled SQL is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// In the SQL of the template, as it stands.
    Written(TextSpan),
    /// By Jinja: the tag that writes it.
    Jinja(TextSpan),
    Nowhere,
}

impl<'w> World<'w> {
    /// The model of `node` as it is on screen when it is the open one, else as saved.
    pub(crate) fn find_view(&self, node: &NodeId) -> Option<ModelView<'w>> {
        if let Some(open) = self.open
            && open.node.id == *node
        {
            return ModelView::new(self, open.node, open.lineage);
        }
        let saved = self.project.snapshot.nodes.get(node)?;
        let lineage = self.project.lineage.find_node(node)?;
        ModelView::new(self, saved, lineage)
    }

    pub(crate) fn find_view_of_file(&self, file: &Path) -> Option<ModelView<'w>> {
        let node = self.find_node_of_file(file)?;
        self.find_view(&node.id)
    }

    pub(crate) fn find_node_of_file(&self, file: &Path) -> Option<&'w ProjectNode> {
        if let Some(open) = self.open
            && find_node_file(self, open.node).as_deref() == Some(file)
        {
            return self.project.snapshot.nodes.get(&open.node.id);
        }
        self.project.snapshot.enabled_nodes().find(|node| {
            has_template(node) && find_node_file(self, node).as_deref() == Some(file)
        })
    }

    /// The column of the relation a base column names, in the project.
    pub(crate) fn resolve_column(&self, column: &BaseColumn) -> Option<ColumnId> {
        let resolved = self.project.lineage.resolve_column(column);
        self.project
            .snapshot
            .nodes
            .contains_key(&resolved.node)
            .then_some(resolved)
    }
}

/// The package a node comes from; `None` for the project's own.
pub(crate) fn find_package<'n>(
    world: &World,
    node: &'n ProjectNode,
) -> Option<&'n str> {
    let package = node.id.0.split('.').nth(1)?;
    let own = package.is_empty() || package == world.project.snapshot.project_name;
    (!own).then_some(package)
}

/// The node's file among the project's files: a package's own paths are under the
/// package's folder.
pub(crate) fn find_node_file(world: &World, node: &ProjectNode) -> Option<PathBuf> {
    let file = node.file_path.as_ref()?;
    match find_package(world, node) {
        None => Some(file.clone()),
        Some(package) => Some(world.files.package_folder().join(package).join(file)),
    }
}

/// A model or snapshot: a file whose text is a template.
pub(crate) fn has_template(node: &ProjectNode) -> bool {
    matches!(
        node.kind,
        s2_project::NodeKind::Model | s2_project::NodeKind::Snapshot
    )
}

impl<'w> ModelView<'w> {
    pub(crate) fn new(
        world: &World<'w>,
        node: &'w ProjectNode,
        lineage: &'w NodeLineage,
    ) -> Option<ModelView<'w>> {
        let path = find_node_file(world, node)?;
        let text = world.files.read_file(&path)?;
        Some(ModelView::with_text(node, lineage, path, &text))
    }

    /// The model of a node whose text is known, without the project's files.
    pub(crate) fn from_parts(
        node: &'w ProjectNode,
        lineage: &'w NodeLineage,
        text: &str,
    ) -> Option<ModelView<'w>> {
        let path = node.file_path.clone()?;
        Some(ModelView::with_text(node, lineage, path, text))
    }

    fn with_text(
        node: &'w ProjectNode,
        lineage: &'w NodeLineage,
        path: PathBuf,
        text: &str,
    ) -> ModelView<'w> {
        let template = SqlText::new(text);
        let tags = s2_draft::scan_jinja(template.as_str())
            .tags
            .iter()
            .filter(|tag| tag.kind != s2_draft::TagKind::Comment)
            .map(|tag| tag.span)
            .collect();
        let mut renders = Vec::new();
        for variant in &lineage.variants {
            let Some(render) = node.find_render(variant.variant) else {
                continue;
            };
            renders.push(RenderView::new(render, &variant.lineage, variant.variant));
        }
        ModelView {
            node,
            lineage,
            path,
            template,
            tags,
            renders,
        }
    }

    /// Where the name at `compiled` is written: a name that the source map links to
    /// the argument of a call is the call's.
    pub(crate) fn find_place(&self, render: &RenderView, compiled: TextSpan) -> Place {
        match render.find_template_location(compiled) {
            TemplateLocation::Exact(at) => {
                match self.tags.iter().find(|tag| tag.contains(at)) {
                    Some(tag) => Place::Jinja(*tag),
                    None => Place::Written(at),
                }
            }
            TemplateLocation::InsideMacroCall { call } => Place::Jinja(call),
            TemplateLocation::Injected => Place::Nowhere,
        }
    }
}

impl<'w> RenderView<'w> {
    pub(crate) fn new(
        render: &'w CompiledRender,
        lineage: &'w QueryLineage,
        variant: RenderVariant,
    ) -> RenderView<'w> {
        let parsed = read_syntax(&render.sql);
        let symbols = lineage
            .symbols
            .iter()
            .filter_map(|symbol| {
                let at = locate_span(&parsed.text, symbol.at)?;
                let targets = symbol
                    .targets
                    .iter()
                    .filter_map(|target| match target {
                        SymbolTarget::Definition(span) => {
                            locate_span(&parsed.text, *span).map(Target::Definition)
                        }
                        SymbolTarget::Column(column) => {
                            Some(Target::Column(column.clone()))
                        }
                        SymbolTarget::Relation(key) => {
                            Some(Target::Relation(key.clone()))
                        }
                    })
                    .collect();
                Some(Symbol {
                    name: symbol.name.clone(),
                    kind: symbol.kind,
                    at,
                    targets,
                })
            })
            .collect();
        RenderView {
            variant,
            render,
            lineage,
            compiled: parsed.text,
            syntax: parsed.syntax,
            symbols,
        }
    }

    pub(crate) fn find_template_location(
        &self,
        compiled: TextSpan,
    ) -> TemplateLocation {
        match &self.render.source_map {
            Some(map) => map.locate_in_template(compiled),
            None => TemplateLocation::Injected,
        }
    }

    /// Every compiled copy of the template text.
    pub(crate) fn gather_compiled_copies(&self, template: TextSpan) -> Vec<TextSpan> {
        match &self.render.source_map {
            Some(map) => map.locate_in_compiled(template),
            None => Vec::new(),
        }
    }

    /// The narrowest symbol that covers the offset; a cursor just after a name counts.
    pub(crate) fn find_symbol_at(&self, offset: usize) -> Option<&Symbol> {
        self.symbols
            .iter()
            .filter(|symbol| symbol.at.start <= offset && offset <= symbol.at.end)
            .min_by_key(|symbol| symbol.at.len())
    }

    /// Whether `holder` is the `as <model>` of the wrapper that the engine puts around
    /// the select of a model that reads ephemeral models: the select inside it is the
    /// model's.
    pub(crate) fn wraps_model(&self, holder: &str, model: &str) -> bool {
        holder == model && self.compiled.as_str().contains(EPHEMERAL_WRAPPER)
    }

    pub(crate) fn is_star(&self, span: TextSpan) -> bool {
        self.compiled.slice(span).trim_end().ends_with('*')
    }
}
