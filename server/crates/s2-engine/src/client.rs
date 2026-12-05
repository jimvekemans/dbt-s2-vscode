//! Offline introspection: a `SidecarClient` that answers from an `s2-catalog` catalog
//! and records every question per rendered file, and the `AdapterFactory` that wraps
//! it the way `build_adapter` does for the sidecar case
//! (`dbt-compilation/src/core.rs:820-840`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use arrow::record_batch::RecordBatch;
use dbt_adapter::adapter::{AdapterFactory, DefaultAdapterFactory};
use dbt_adapter::cache::RelationCache;
use dbt_adapter::config::AdapterConfig;
use dbt_adapter::engine::query_comment::QueryCommentConfig;
use dbt_adapter::engine::{SidecarClient, SidecarEngine};
use dbt_adapter::sql_types::TypeOpsFactory;
use dbt_adapter::stmt_splitter::StmtSplitter;
use dbt_adapter::{Adapter, AdapterEngine, AdapterImpl, AdapterType};
use dbt_adapter_engine::noop_connection::NoopConnection;
use dbt_adapter_engine::sidecar_client::ColumnInfo;
use dbt_adbc::{Backend, Connection, QueryCtx};
use dbt_common::cancellation::CancellationToken;
use dbt_common::io_args::ReplayMode;
use dbt_common::{AdapterResult, FsResult};
use dbt_schema_store::SchemaStoreTrait;
use dbt_schemas::dbt_types::RelationType;
use dbt_schemas::schemas::common::ResolvedQuoting;
use dbt_schemas::schemas::project::QueryComment;
use dbt_schemas::schemas::relations::base::BaseRelation;
use dbt_schemas::schemas::{InternalDbtNodeAttributes, ResolvedCloudConfig};
use minijinja::{State, Value};

use s2_catalog::{Catalog, RelationKey, SchemaLookup, SchemaOrigin};
use s2_project::{Materialization, NodeKind, ProjectSnapshot, RenderVariant};

use crate::connection::ProfileCapture;

/// Types are not tracked by lineage; macros that look at them get a string type.
const UNKNOWN_DATA_TYPE: &str = "text";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Question {
    ListRelations {
        database: String,
        schema: String,
    },
    RelationType {
        database: String,
        schema: String,
        table: String,
    },
    Columns {
        relation_name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Relations(Vec<String>),
    RelationType(Option<RelationType>),
    Columns(Vec<(String, String)>),
}

#[derive(Debug, Clone)]
struct RelationEntry {
    database: String,
    table: String,
    kind: RelationType,
}

/// What the client knows: which relations exist, and their columns.
#[derive(Debug, Default)]
struct Knowledge {
    /// By lowercased (database, table). SingleStore has no schema level: the fork's
    /// relation repeats the database as the schema (`relation_impl.rs:369`).
    relations: BTreeMap<(String, String), RelationEntry>,
    /// Each model's or snapshot's own relation, lowercased, by its template file.
    own_relations: BTreeMap<PathBuf, (String, String)>,
    /// The relations of the incremental models, which the full-refresh pass renders.
    first_built: BTreeSet<(String, String)>,
    catalog: Catalog,
}

// The file being rendered on this thread: the fork renders a node synchronously on
// one thread, between creating and destroying its listeners.
thread_local! {
    static RENDERING: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

// Renders of unsaved text on this thread: answered, never recorded.
#[cfg(feature = "spike")]
thread_local! {
    static UNRECORDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Until dropped, questions on this thread are answered but not recorded; the
/// files it opened are closed again even when a render failed half-way.
#[cfg(feature = "spike")]
pub(crate) struct UnrecordedGuard {
    depth: usize,
}

#[cfg(feature = "spike")]
impl Drop for UnrecordedGuard {
    fn drop(&mut self) {
        RENDERING.with_borrow_mut(|stack| stack.truncate(self.depth));
        UNRECORDED.set(false);
    }
}

type RecordKey = (RenderVariant, Option<PathBuf>);

#[derive(Debug)]
pub(crate) struct CatalogClient {
    knowledge: RwLock<Knowledge>,
    variant: Mutex<RenderVariant>,
    /// Per variant and rendered file (`None`: asked outside any render).
    records: Mutex<BTreeMap<RecordKey, BTreeMap<Question, Answer>>>,
    questions_answered: AtomicUsize,
    statements_received: AtomicUsize,
}

impl CatalogClient {
    pub fn new() -> CatalogClient {
        CatalogClient {
            knowledge: RwLock::new(Knowledge::default()),
            variant: Mutex::new(RenderVariant::Normal),
            records: Mutex::new(BTreeMap::new()),
            questions_answered: AtomicUsize::new(0),
            statements_received: AtomicUsize::new(0),
        }
    }

    /// Every enabled model, seed, snapshot and source exists, so `is_incremental()` is
    /// true and `{{ this }}` resolves; ephemeral models do not. The full-refresh pass
    /// renders the first build: there a node's own relation does not exist. The fork
    /// lists a schema once and answers later existence questions from that list, so
    /// in that pass no incremental model's relation is listed.
    pub fn update_relations(&self, snapshot: &ProjectSnapshot) {
        let mut relations = BTreeMap::new();
        let mut own_relations = BTreeMap::new();
        let mut first_built = BTreeSet::new();
        for node in snapshot.enabled_nodes() {
            let kind = match (node.kind, node.config.materialization) {
                (NodeKind::Model, Materialization::Ephemeral) => continue,
                (NodeKind::Model, Materialization::View) => RelationType::View,
                _ => RelationType::Table,
            };
            let entry = RelationEntry {
                database: node.relation.database.clone(),
                table: node.relation.table.clone(),
                kind,
            };
            let key = fold(&entry.database, &entry.table);
            if let Some(file) = &node.file_path
                && matches!(node.kind, NodeKind::Model | NodeKind::Snapshot)
            {
                own_relations.insert(file.clone(), key.clone());
            }
            if node.config.materialization == Materialization::Incremental {
                first_built.insert(key.clone());
            }
            relations.insert(key, entry);
        }
        let mut knowledge = self.knowledge.write().unwrap();
        knowledge.relations = relations;
        knowledge.own_relations = own_relations;
        knowledge.first_built = first_built;
    }

    pub fn update_catalog(&self, catalog: Catalog) {
        self.knowledge.write().unwrap().catalog = catalog;
    }

    /// The warehouse columns among what the client knows.
    pub fn gather_warehouse_schemas(&self) -> Catalog {
        let knowledge = self.knowledge.read().unwrap();
        let mut warehouse = Catalog::new();
        for (key, schema) in knowledge.catalog.relations() {
            if schema.origin == SchemaOrigin::Warehouse {
                warehouse.update_or_create_relation(key.clone(), schema.clone());
            }
        }
        warehouse
    }

    /// Every relation whose columns were asked for, with the files whose render
    /// asked (`None`: outside any render). The fork asks whether a relation exists
    /// before it asks for columns, so a relation outside the project counts when its
    /// existence was asked.
    pub fn gather_asked_relations(
        &self,
    ) -> BTreeMap<RelationKey, BTreeSet<Option<PathBuf>>> {
        let knowledge = self.knowledge.read().unwrap();
        let records = self.records.lock().unwrap();
        let mut asked: BTreeMap<RelationKey, BTreeSet<Option<PathBuf>>> =
            BTreeMap::new();
        for ((_, file), questions) in records.iter() {
            for question in questions.keys() {
                let Some(relation) = find_asked_relation(&knowledge, question) else {
                    continue;
                };
                asked.entry(relation).or_default().insert(file.clone());
            }
        }
        asked
    }

    pub fn set_variant(&self, variant: RenderVariant) {
        *self.variant.lock().unwrap() = variant;
    }

    #[cfg(feature = "spike")]
    pub fn enter_unrecorded(&self) -> UnrecordedGuard {
        UNRECORDED.set(true);
        UnrecordedGuard {
            depth: RENDERING.with_borrow(Vec::len),
        }
    }

    /// A file starts rendering on this thread: its old answers no longer apply.
    pub fn begin_render(&self, file: &Path) {
        RENDERING.with_borrow_mut(|stack| stack.push(file.to_path_buf()));
        #[cfg(feature = "spike")]
        if UNRECORDED.get() {
            return;
        }
        let key = (self.current_variant(), Some(file.to_path_buf()));
        self.records.lock().unwrap().remove(&key);
    }

    pub fn end_render(&self, file: &Path) {
        RENDERING.with_borrow_mut(|stack| {
            if let Some(position) = stack.iter().rposition(|open| open == file) {
                stack.remove(position);
            }
        });
    }

    /// Rendered files that asked a question whose answer is now different, and how
    /// many such questions were asked outside any render.
    pub fn gather_changed_answers(&self) -> (Vec<(RenderVariant, PathBuf)>, usize) {
        let knowledge = self.knowledge.read().unwrap();
        let records = self.records.lock().unwrap();
        let mut changed = Vec::new();
        let mut unattributed = 0;
        for ((variant, file), asked) in records.iter() {
            let asker = Asker {
                variant: *variant,
                file: file.as_deref(),
            };
            let differs = asked.iter().any(|(question, answer)| {
                answer_question(&knowledge, asker, question) != *answer
            });
            match (differs, file) {
                (false, _) => {}
                (true, Some(file)) => changed.push((*variant, file.clone())),
                (true, None) => unattributed += 1,
            }
        }
        (changed, unattributed)
    }

    pub fn questions_answered(&self) -> usize {
        self.questions_answered.load(Ordering::Relaxed)
    }

    /// Statements the fork tried to run (hooks, `run_query`); none are executed.
    pub fn statements_received(&self) -> usize {
        self.statements_received.load(Ordering::Relaxed)
    }

    fn current_variant(&self) -> RenderVariant {
        *self.variant.lock().unwrap()
    }

    fn ask(&self, question: Question) -> Answer {
        let file = RENDERING.with_borrow(|stack| stack.last().cloned());
        let asker = Asker {
            variant: self.current_variant(),
            file: file.as_deref(),
        };
        let answer = answer_question(&self.knowledge.read().unwrap(), asker, &question);
        self.questions_answered.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "spike")]
        if UNRECORDED.get() {
            return answer;
        }
        let key = (self.current_variant(), file);
        let mut records = self.records.lock().unwrap();
        records
            .entry(key)
            .or_default()
            .insert(question, answer.clone());
        answer
    }
}

fn fold(database: &str, table: &str) -> (String, String) {
    (database.to_lowercase(), table.to_lowercase())
}

/// Who asks: the pass, and the template being rendered.
#[derive(Clone, Copy)]
struct Asker<'a> {
    variant: RenderVariant,
    file: Option<&'a Path>,
}

impl Asker<'_> {
    /// In the full-refresh pass, the relation the rendered node builds.
    fn find_unbuilt<'k>(
        &self,
        knowledge: &'k Knowledge,
    ) -> Option<&'k (String, String)> {
        match self.variant {
            RenderVariant::FullRefresh => knowledge.own_relations.get(self.file?),
            RenderVariant::Normal => None,
        }
    }
}

fn answer_question(knowledge: &Knowledge, asker: Asker, question: &Question) -> Answer {
    let unbuilt = asker.find_unbuilt(knowledge);
    let is_unbuilt = |entry: &RelationEntry| {
        unbuilt.is_some_and(|own| *own == fold(&entry.database, &entry.table))
    };
    match question {
        Question::ListRelations { database, schema } => {
            let databases = [database.to_lowercase(), schema.to_lowercase()];
            let listed = |entry: &&RelationEntry| match asker.variant {
                RenderVariant::FullRefresh => !knowledge
                    .first_built
                    .contains(&fold(&entry.database, &entry.table)),
                RenderVariant::Normal => true,
            };
            let names = knowledge
                .relations
                .values()
                .filter(|entry| databases.contains(&entry.database.to_lowercase()))
                .filter(listed)
                .map(|entry| entry.table.clone())
                .collect();
            Answer::Relations(names)
        }
        Question::RelationType {
            database,
            schema,
            table,
        } => Answer::RelationType(
            find_entry(knowledge, database, schema, table)
                .filter(|entry| !is_unbuilt(entry))
                .map(|entry| entry.kind),
        ),
        Question::Columns { relation_name } => {
            let parts = split_relation_name(relation_name);
            let (database, schema, table) = match parts.as_slice() {
                [database, schema, table] => {
                    (database.as_str(), schema.as_str(), table)
                }
                [schema, table] => ("", schema.as_str(), table),
                [table] => ("", "", table),
                _ => return Answer::Columns(Vec::new()),
            };
            let built = find_entry(knowledge, database, schema, table)
                .is_none_or(|entry| !is_unbuilt(&entry));
            match built {
                true => {
                    Answer::Columns(gather_columns(knowledge, database, schema, table))
                }
                false => Answer::Columns(Vec::new()),
            }
        }
    }
}

/// As the project or the catalog spells it when known, else as asked; `None` without
/// a database, and for the existence of a project relation.
fn find_asked_relation(
    knowledge: &Knowledge,
    question: &Question,
) -> Option<RelationKey> {
    let (database, schema, table) = match question {
        Question::Columns { relation_name } => {
            let parts = split_relation_name(relation_name);
            match parts.as_slice() {
                [database, schema, table] => {
                    (database.clone(), schema.clone(), table.clone())
                }
                [schema, table] => (String::new(), schema.clone(), table.clone()),
                _ => return None,
            }
        }
        Question::RelationType {
            database,
            schema,
            table,
        } => {
            let in_project = [database, schema]
                .iter()
                .any(|name| knowledge.relations.contains_key(&fold(name, table)));
            if in_project {
                return None;
            }
            (database.clone(), schema.clone(), table.clone())
        }
        Question::ListRelations { .. } => return None,
    };
    if let Some(entry) = find_entry(knowledge, &database, &schema, &table) {
        return Some(RelationKey::new(&entry.database, &entry.table));
    }
    let database = [database, schema]
        .into_iter()
        .find(|name| !name.is_empty())?;
    Some(RelationKey::new(&database, &table))
}

/// The database may arrive as the database or the schema part.
fn find_entry(
    knowledge: &Knowledge,
    database: &str,
    schema: &str,
    table: &str,
) -> Option<RelationEntry> {
    let candidates = [database, schema];
    let databases = candidates.iter().filter(|name| !name.is_empty());
    for database in databases {
        if let Some(entry) = knowledge.relations.get(&fold(database, table)) {
            return Some(entry.clone());
        }
        let key = RelationKey::new(database, table);
        if let Some((stored, _)) = knowledge.catalog.find_relation(&key) {
            return Some(RelationEntry {
                database: stored.database.clone(),
                table: stored.table.clone(),
                kind: RelationType::Table,
            });
        }
    }
    None
}

fn gather_columns(
    knowledge: &Knowledge,
    database: &str,
    schema: &str,
    table: &str,
) -> Vec<(String, String)> {
    let Some(entry) = find_entry(knowledge, database, schema, table) else {
        return Vec::new();
    };
    let key = RelationKey::new(&entry.database, &entry.table);
    let Some((_, schema)) = knowledge.catalog.find_relation(&key) else {
        return Vec::new();
    };
    schema
        .columns
        .iter()
        .map(|column| {
            let data_type = column.data_type.as_deref().unwrap_or(UNKNOWN_DATA_TYPE);
            (column.name.clone(), data_type.to_string())
        })
        .collect()
}

/// From `sidecar_relation_name`: DuckDB identifier rules, a part may be double-quoted.
fn split_relation_name(relation_name: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut characters = relation_name.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '"' if quoted && characters.peek() == Some(&'"') => {
                current.push('"');
                characters.next();
            }
            '"' => quoted = !quoted,
            '.' if !quoted => parts.push(std::mem::take(&mut current)),
            _ => current.push(character),
        }
    }
    parts.push(current);
    parts
}

impl SidecarClient for CatalogClient {
    fn execute(
        &self,
        _ctx: &QueryCtx,
        _sql: &str,
        _fetch: bool,
    ) -> AdapterResult<Option<RecordBatch>> {
        self.statements_received.fetch_add(1, Ordering::Relaxed);
        Ok(None)
    }

    fn new_connection(
        &self,
        _state: Option<&State>,
        _node_id: Option<String>,
    ) -> AdapterResult<Box<dyn Connection>> {
        Ok(Box::new(NoopConnection))
    }

    fn shutdown(&self) -> AdapterResult<()> {
        Ok(())
    }

    fn get_relation_type(
        &self,
        _quoting: &ResolvedQuoting,
        database: &str,
        schema: &str,
        table: &str,
    ) -> AdapterResult<Option<RelationType>> {
        let question = Question::RelationType {
            database: database.to_string(),
            schema: schema.to_string(),
            table: table.to_string(),
        };
        match self.ask(question) {
            Answer::RelationType(kind) => Ok(kind),
            _ => Ok(None),
        }
    }

    fn get_columns(&self, relation_name: &str) -> AdapterResult<Vec<ColumnInfo>> {
        let question = Question::Columns {
            relation_name: relation_name.to_string(),
        };
        let Answer::Columns(columns) = self.ask(question) else {
            return Ok(Vec::new());
        };
        let columns = columns
            .into_iter()
            .map(|(name, data_type)| ColumnInfo { name, data_type })
            .collect();
        Ok(columns)
    }

    /// Complete lists: the adapter caches one answer per schema
    /// (`dbt-adapter/src/adapter/mod.rs:1475`).
    fn list_relations(
        &self,
        _quoting: &ResolvedQuoting,
        database: &str,
        schema: &str,
    ) -> AdapterResult<Vec<(String, String, String, RelationType)>> {
        let question = Question::ListRelations {
            database: database.to_string(),
            schema: schema.to_string(),
        };
        let Answer::Relations(names) = self.ask(question) else {
            return Ok(Vec::new());
        };
        let knowledge = self.knowledge.read().unwrap();
        let databases = [database.to_lowercase(), schema.to_lowercase()];
        let relations = knowledge
            .relations
            .values()
            .filter(|entry| databases.contains(&entry.database.to_lowercase()))
            .filter(|entry| names.contains(&entry.table))
            .map(|entry| {
                let database = entry.database.clone();
                (database.clone(), database, entry.table.clone(), entry.kind)
            })
            .collect();
        Ok(relations)
    }
}

/// Builds `SidecarEngine` -> `AdapterImpl` -> `Adapter` around [`CatalogClient`].
/// `AdapterConfig::default()`, as `build_adapter` does: profile credentials never
/// reach the adapter. The resolved profile is kept aside for live mode.
pub(crate) struct CatalogAdapterFactory {
    client: Arc<CatalogClient>,
    profile: Arc<ProfileCapture>,
    inner: DefaultAdapterFactory,
}

impl CatalogAdapterFactory {
    pub fn new(
        client: Arc<CatalogClient>,
        profile: Arc<ProfileCapture>,
    ) -> CatalogAdapterFactory {
        CatalogAdapterFactory {
            client,
            profile,
            inner: DefaultAdapterFactory,
        }
    }
}

impl AdapterFactory for CatalogAdapterFactory {
    fn create_adapter(
        &self,
        adapter_type: AdapterType,
        config: dbt_yaml::Mapping,
        type_ops_factory: Arc<dyn TypeOpsFactory>,
        _replay_mode: Option<ReplayMode>,
        _flags: BTreeMap<String, Value>,
        schema_cache: Option<Arc<dyn SchemaStoreTrait>>,
        quoting: ResolvedQuoting,
        _query_comment: Option<QueryComment>,
        token: CancellationToken,
        _cloud_config: Option<&ResolvedCloudConfig>,
        _threads: Option<usize>,
    ) -> FsResult<Arc<Adapter>> {
        self.profile.remember(adapter_type, &config);
        let client: Arc<dyn SidecarClient> = self.client.clone();
        let engine = SidecarEngine::new(
            adapter_type,
            Backend::DuckDBExtended,
            client,
            quoting,
            AdapterConfig::default(),
            type_ops_factory.create(adapter_type),
            self.stmt_splitter(),
            QueryCommentConfig::from_query_comment(None, adapter_type, false, None),
            Arc::new(RelationCache::default()),
        );
        let adapter_impl =
            AdapterImpl::new(Arc::new(engine) as Arc<dyn AdapterEngine>, schema_cache);
        Ok(Arc::new(Adapter::new(Arc::new(adapter_impl), None, token)))
    }

    fn stmt_splitter(&self) -> Arc<dyn StmtSplitter> {
        self.inner.stmt_splitter()
    }

    fn create_relation_from_node(
        &self,
        node: &dyn InternalDbtNodeAttributes,
        adapter_type: AdapterType,
    ) -> Result<Box<dyn BaseRelation>, minijinja::Error> {
        self.inner.create_relation_from_node(node, adapter_type)
    }
}
