//! Offline introspection: a `SidecarClient` answering from an in-memory catalog, and an
//! `AdapterFactory` that wraps it the way `build_adapter` does for the sidecar case
//! (fork: crates/dbt-compilation/src/core.rs:820-840).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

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
use dbt_schemas::schemas::InternalDbtNodeAttributes;
use dbt_schemas::schemas::common::ResolvedQuoting;
use dbt_schemas::schemas::project::QueryComment;
use dbt_schemas::schemas::relations::base::BaseRelation;
use dbt_schemas_core::dbt_cloud::ResolvedCloudConfig;
use dbt_schemas_core::dbt_types::RelationType;
use minijinja::{State, Value};

#[derive(Debug, Clone)]
struct Entry {
    database: String,
    name: String,
    kind: RelationType,
    columns: Vec<ColumnInfo>,
}

/// Relations keyed by lower-cased (database, name). SingleStore has no separate schema:
/// the fork's relation sets database == schema (relation_impl.rs:369).
#[derive(Debug, Default)]
pub struct CatalogClient {
    relations: BTreeMap<(String, String), Entry>,
    /// Every question asked and every statement sent, in order.
    pub log: Mutex<Vec<String>>,
}

fn col(name: &str, data_type: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.to_string(),
        data_type: data_type.to_string(),
    }
}

impl CatalogClient {
    /// The fixture's sources (with their declared columns) and its non-ephemeral models.
    pub fn mini_vault() -> Self {
        let mut c = Self::default();
        let src =
            |cols: &[&str]| cols.iter().map(|n| col(n, "text")).collect::<Vec<_>>();
        c.add(
            "raw_vault",
            "hub_customer",
            RelationType::Table,
            src(&[
                "hub_customer_hkey",
                "customer_bk",
                "dv_load_ts",
                "dv_rec_src",
            ]),
        );
        c.add(
            "raw_vault",
            "sat_customer_details",
            RelationType::Table,
            src(&[
                "hub_customer_hkey",
                "customer_name",
                "customer_email",
                "dv_load_ts",
                "dv_cdc_ts",
                "dv_rec_src",
            ]),
        );
        c.add(
            "raw_vault",
            "customer_legacy",
            RelationType::Table,
            src(&["hub_customer_hkey", "customer_bk", "legacy_flag"]),
        );
        c.add("raw_vault", "orders_stream", RelationType::Table, vec![]);
        for view in [
            "hub_customer",
            "sat_customer_details",
            "stg_customer_legacy",
            "dim_customer",
            "all_customers",
            "customer_order_totals",
        ] {
            c.add("analytics", view, RelationType::View, vec![]);
        }
        c.add("analytics", "fct_orders", RelationType::Table, vec![]);
        c
    }

    fn add(
        &mut self,
        database: &str,
        name: &str,
        kind: RelationType,
        columns: Vec<ColumnInfo>,
    ) {
        self.relations.insert(
            (database.to_lowercase(), name.to_lowercase()),
            Entry {
                database: database.to_string(),
                name: name.to_string(),
                kind,
                columns,
            },
        );
    }

    fn record(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }

    fn lookup(&self, database: &str, schema: &str, table: &str) -> Option<&Entry> {
        let table = table.to_lowercase();
        [database, schema]
            .iter()
            .filter(|d| !d.is_empty())
            .find_map(|d| self.relations.get(&(d.to_lowercase(), table.clone())))
    }
}

/// `relation_name` comes from `sidecar_relation_name` (DuckDB identifier rules, parts may be quoted).
fn split_relation_name(relation_name: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = relation_name.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            '.' if !quoted => parts.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    parts.push(cur);
    parts
}

impl SidecarClient for CatalogClient {
    fn execute(
        &self,
        _ctx: &QueryCtx,
        sql: &str,
        fetch: bool,
    ) -> AdapterResult<Option<RecordBatch>> {
        self.record(format!("execute(fetch={fetch}): {}", sql.trim()));
        Ok(None)
    }

    fn new_connection(
        &self,
        _state: Option<&State>,
        node_id: Option<String>,
    ) -> AdapterResult<Box<dyn Connection>> {
        self.record(format!("new_connection({node_id:?})"));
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
        let found = self.lookup(database, schema, table).map(|e| e.kind);
        self.record(format!(
            "get_relation_type({database}.{schema}.{table}) -> {found:?}"
        ));
        Ok(found)
    }

    fn get_columns(&self, relation_name: &str) -> AdapterResult<Vec<ColumnInfo>> {
        let parts = split_relation_name(relation_name);
        let (db, schema, table) = match parts.as_slice() {
            [d, s, t] => (d.as_str(), s.as_str(), t.as_str()),
            [s, t] => ("", s.as_str(), t.as_str()),
            [t] => ("", "", t.as_str()),
            _ => ("", "", ""),
        };
        let cols = self
            .lookup(db, schema, table)
            .map(|e| e.columns.clone())
            .unwrap_or_default();
        self.record(format!(
            "get_columns({relation_name}) -> {} columns",
            cols.len()
        ));
        Ok(cols)
    }

    fn list_relations(
        &self,
        _quoting: &ResolvedQuoting,
        database: &str,
        schema: &str,
    ) -> AdapterResult<Vec<(String, String, String, RelationType)>> {
        let keys = [database.to_lowercase(), schema.to_lowercase()];
        let out: Vec<_> = self
            .relations
            .values()
            .filter(|e| keys.contains(&e.database.to_lowercase()))
            .map(|e| {
                (
                    e.database.clone(),
                    e.database.clone(),
                    e.name.clone(),
                    e.kind,
                )
            })
            .collect();
        self.record(format!(
            "list_relations({database}.{schema}) -> {}",
            out.len()
        ));
        Ok(out)
    }
}

/// Builds `SidecarEngine` -> `AdapterImpl` -> `Adapter` around [`CatalogClient`].
pub struct CatalogAdapterFactory {
    pub client: Arc<CatalogClient>,
    pub inner: DefaultAdapterFactory,
    pub created: AtomicUsize,
    pub created_for: Mutex<HashMap<String, usize>>,
}

impl CatalogAdapterFactory {
    pub fn new(client: Arc<CatalogClient>) -> Self {
        Self {
            client,
            inner: DefaultAdapterFactory,
            created: AtomicUsize::new(0),
            created_for: Mutex::new(HashMap::new()),
        }
    }
}

impl AdapterFactory for CatalogAdapterFactory {
    fn create_adapter(
        &self,
        adapter_type: AdapterType,
        _config: dbt_yaml::Mapping,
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
        self.created.fetch_add(1, Ordering::SeqCst);
        *self
            .created_for
            .lock()
            .unwrap()
            .entry(format!("{adapter_type:?}"))
            .or_default() += 1;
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
