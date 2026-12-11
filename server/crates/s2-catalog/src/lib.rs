//! Which columns a relation has, and how we know.

use std::collections::{BTreeMap, HashMap};

use s2_sql::sqlparser::ast::Ident;

mod conversion;

pub use conversion::ConversionLevel;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DatabaseName(pub String);

/// A SingleStore relation: two-part names, no schema level.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelationKey {
    pub database: String,
    pub table: String,
}

impl RelationKey {
    pub fn new(database: &str, table: &str) -> RelationKey {
        RelationKey {
            database: database.to_string(),
            table: table.to_string(),
        }
    }

    fn folded(&self) -> RelationKey {
        RelationKey {
            database: self.database.to_lowercase(),
            table: self.table.to_lowercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub data_type: Option<String>,
}

impl Column {
    pub fn named(name: &str) -> Column {
        Column {
            name: name.to_string(),
            data_type: None,
        }
    }
}

/// `Open`: the relation may have columns beyond those listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completeness {
    Closed,
    Open,
}

/// `Untrusted`: listed order may differ from the table's (YAML declarations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnOrder {
    Trusted,
    Untrusted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaOrigin {
    Declared,
    Inferred,
    Unknown,
    /// Read from `information_schema.columns`: complete, in table order, typed.
    Warehouse,
}

impl SchemaOrigin {
    /// Warehouse columns outrank YAML and the unknown, and never replace a model's
    /// inferred schema; otherwise the newer schema wins.
    fn may_replace(self, current: SchemaOrigin) -> bool {
        !matches!(
            (self, current),
            (
                SchemaOrigin::Declared | SchemaOrigin::Unknown,
                SchemaOrigin::Warehouse
            ) | (SchemaOrigin::Warehouse, SchemaOrigin::Inferred)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationSchema {
    pub columns: Vec<Column>,
    pub completeness: Completeness,
    pub order: ColumnOrder,
    pub origin: SchemaOrigin,
}

impl RelationSchema {
    /// From YAML: open when no columns are declared, order never trusted.
    pub fn declared(columns: Vec<Column>) -> RelationSchema {
        let completeness = match columns.is_empty() {
            true => Completeness::Open,
            false => Completeness::Closed,
        };
        RelationSchema {
            columns,
            completeness,
            order: ColumnOrder::Untrusted,
            origin: SchemaOrigin::Declared,
        }
    }

    /// From lineage of the model's own query.
    pub fn inferred(
        columns: Vec<Column>,
        completeness: Completeness,
    ) -> RelationSchema {
        RelationSchema {
            columns,
            completeness,
            order: ColumnOrder::Trusted,
            origin: SchemaOrigin::Inferred,
        }
    }

    /// From the warehouse: closed, in table order.
    pub fn from_warehouse(columns: Vec<Column>) -> RelationSchema {
        RelationSchema {
            columns,
            completeness: Completeness::Closed,
            order: ColumnOrder::Trusted,
            origin: SchemaOrigin::Warehouse,
        }
    }

    /// Nothing is known about the columns.
    pub fn open() -> RelationSchema {
        RelationSchema {
            columns: Vec::new(),
            completeness: Completeness::Open,
            order: ColumnOrder::Untrusted,
            origin: SchemaOrigin::Unknown,
        }
    }

    /// Case-insensitive.
    pub fn find_column(&self, name: &str) -> Option<&Column> {
        let name = name.to_lowercase();
        self.columns
            .iter()
            .find(|column| column.name.to_lowercase() == name)
    }

    /// Types alone do not count: lineage only depends on names, order and openness.
    pub fn differs_in_shape(&self, other: &RelationSchema) -> bool {
        let names = |schema: &RelationSchema| -> Vec<String> {
            schema
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect()
        };
        names(self) != names(other) || self.completeness != other.completeness
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaChange {
    Created,
    Changed,
    Unchanged,
}

/// Read access to relation schemas, for lineage.
pub trait SchemaLookup {
    /// Exact match first, then case-insensitive; returns the stored key.
    fn find_relation(
        &self,
        key: &RelationKey,
    ) -> Option<(&RelationKey, &RelationSchema)>;
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    relations: BTreeMap<RelationKey, RelationSchema>,
    /// Lowercased key to the stored keys with that spelling, first stored first.
    folded_keys: HashMap<RelationKey, Vec<RelationKey>>,
    /// The warehouse columns of a relation whose schema a model infers: where they
    /// have a type, it wins over the inferred one. By stored key.
    warehouse_columns: BTreeMap<RelationKey, Vec<Column>>,
}

impl Catalog {
    pub fn new() -> Catalog {
        Catalog::default()
    }

    /// Keeps the current schema, and reports `Unchanged`, when its origin outranks
    /// the new one's (see [`SchemaOrigin`]). Warehouse columns and an inferred schema
    /// of the same relation are both kept: the inferred columns, with the warehouse's
    /// types.
    pub fn update_or_create_relation(
        &mut self,
        key: RelationKey,
        mut schema: RelationSchema,
    ) -> SchemaChange {
        let current = self.relations.get_mut(&key);
        match (schema.origin, current) {
            (SchemaOrigin::Warehouse, Some(current))
                if current.origin == SchemaOrigin::Inferred =>
            {
                apply_warehouse_types(&mut current.columns, &schema.columns);
                self.warehouse_columns.insert(key, schema.columns);
                return SchemaChange::Unchanged;
            }
            (SchemaOrigin::Inferred, Some(current))
                if current.origin == SchemaOrigin::Warehouse =>
            {
                self.warehouse_columns
                    .insert(key.clone(), current.columns.clone());
            }
            _ => {}
        }
        if schema.origin == SchemaOrigin::Inferred
            && let Some(warehouse) = self.warehouse_columns.get(&key)
        {
            apply_warehouse_types(&mut schema.columns, warehouse);
        }
        let outranked = self
            .relations
            .get(&key)
            .is_some_and(|current| !schema.origin.may_replace(current.origin));
        if outranked {
            return SchemaChange::Unchanged;
        }
        self.store_relation(key, schema)
    }

    /// Whatever the current schema's origin; warehouse types kept for it are dropped.
    pub fn replace_relation(
        &mut self,
        key: RelationKey,
        schema: RelationSchema,
    ) -> SchemaChange {
        self.warehouse_columns.remove(&key);
        self.store_relation(key, schema)
    }

    /// The type the warehouse gave a column of the relation.
    pub fn find_warehouse_type(&self, key: &RelationKey, column: &str) -> Option<&str> {
        let (stored_key, schema) = self.find_relation(key)?;
        let columns = match schema.origin {
            SchemaOrigin::Warehouse => &schema.columns,
            _ => self.warehouse_columns.get(stored_key)?,
        };
        columns
            .iter()
            .find(|known| known.name.eq_ignore_ascii_case(column))?
            .data_type
            .as_deref()
    }

    fn store_relation(
        &mut self,
        key: RelationKey,
        schema: RelationSchema,
    ) -> SchemaChange {
        let change = match self.relations.get(&key) {
            None => SchemaChange::Created,
            Some(current) if current.differs_in_shape(&schema) => SchemaChange::Changed,
            Some(_) => SchemaChange::Unchanged,
        };
        if change == SchemaChange::Created {
            self.folded_keys
                .entry(key.folded())
                .or_default()
                .push(key.clone());
        }
        self.relations.insert(key, schema);
        change
    }

    pub fn remove_relation(&mut self, key: &RelationKey) -> Option<RelationSchema> {
        self.warehouse_columns.remove(key);
        let removed = self.relations.remove(key)?;
        let folded = key.folded();
        if let Some(stored) = self.folded_keys.get_mut(&folded) {
            stored.retain(|stored_key| stored_key != key);
            if stored.is_empty() {
                self.folded_keys.remove(&folded);
            }
        }
        Some(removed)
    }

    pub fn relations(&self) -> impl Iterator<Item = (&RelationKey, &RelationSchema)> {
        self.relations.iter()
    }
}

impl SchemaLookup for Catalog {
    fn find_relation(
        &self,
        key: &RelationKey,
    ) -> Option<(&RelationKey, &RelationSchema)> {
        if let Some(found) = self.relations.get_key_value(key) {
            return Some(found);
        }
        let stored_key = self.folded_keys.get(&key.folded())?.first()?;
        self.relations.get_key_value(stored_key)
    }
}

fn apply_warehouse_types(columns: &mut [Column], warehouse: &[Column]) {
    for column in columns {
        let typed = warehouse
            .iter()
            .find(|known| known.name.eq_ignore_ascii_case(&column.name))
            .and_then(|known| known.data_type.clone());
        if typed.is_some() {
            column.data_type = typed;
        }
    }
}

/// `None` for zero or more than two name parts.
pub fn standardize_relation_name(
    parts: &[Ident],
    default_database: &DatabaseName,
) -> Option<RelationKey> {
    // The parser keeps backticks in `quote_style`, not in `value`.
    match parts {
        [table] => Some(RelationKey::new(&default_database.0, &table.value)),
        [database, table] => Some(RelationKey::new(&database.value, &table.value)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(names: &[&str]) -> Vec<Column> {
        names.iter().map(|name| Column::named(name)).collect()
    }

    fn typed(name: &str, data_type: &str) -> Column {
        Column {
            name: name.to_string(),
            data_type: Some(data_type.to_string()),
        }
    }

    #[test]
    fn column_lookup_ignores_case() {
        let schema = RelationSchema::declared(columns(&["Customer_ID", "name"]));
        assert_eq!(
            schema.find_column("customer_id").unwrap().name,
            "Customer_ID"
        );
        assert_eq!(schema.find_column("NAME").unwrap().name, "name");
        assert!(schema.find_column("email").is_none());
    }

    #[test]
    fn relation_lookup_prefers_exact_case() {
        let mut catalog = Catalog::new();
        let upper = RelationKey::new("Vault", "Hub_Customer");
        let lower = RelationKey::new("vault", "hub_customer");
        catalog.update_or_create_relation(upper.clone(), RelationSchema::open());
        catalog.update_or_create_relation(lower.clone(), RelationSchema::open());

        let (found, _) = catalog.find_relation(&lower).unwrap();
        assert_eq!(found, &lower);
        let (found, _) = catalog.find_relation(&upper).unwrap();
        assert_eq!(found, &upper);
    }

    #[test]
    fn relation_lookup_falls_back_to_case_insensitive() {
        let mut catalog = Catalog::new();
        let stored = RelationKey::new("Vault", "Hub_Customer");
        catalog.update_or_create_relation(stored.clone(), RelationSchema::open());
        let (found, _) = catalog
            .find_relation(&RelationKey::new("VAULT", "hub_customer"))
            .unwrap();
        assert_eq!(found, &stored);
        assert!(
            catalog
                .find_relation(&RelationKey::new("vault", "hub"))
                .is_none()
        );
    }

    #[test]
    fn standardize_relation_name_strips_backticks_and_applies_default_database() {
        let default_database = DatabaseName("analytics".to_string());
        let quoted = [Ident::with_quote('`', "orders")];
        assert_eq!(
            standardize_relation_name(&quoted, &default_database),
            Some(RelationKey::new("analytics", "orders"))
        );
        let two_parts = [Ident::with_quote('`', "raw"), Ident::new("Orders")];
        assert_eq!(
            standardize_relation_name(&two_parts, &default_database),
            Some(RelationKey::new("raw", "Orders"))
        );
    }

    #[test]
    fn standardize_relation_name_rejects_zero_or_three_parts() {
        let default_database = DatabaseName("analytics".to_string());
        let three_parts = [Ident::new("a"), Ident::new("b"), Ident::new("c")];
        assert_eq!(
            standardize_relation_name(&three_parts, &default_database),
            None
        );
        assert_eq!(standardize_relation_name(&[], &default_database), None);
    }

    #[test]
    fn source_without_declared_columns_is_open() {
        let schema = RelationSchema::declared(Vec::new());
        assert_eq!(schema.completeness, Completeness::Open);
        assert_eq!(schema.origin, SchemaOrigin::Declared);
        assert_eq!(RelationSchema::open().completeness, Completeness::Open);
    }

    #[test]
    fn declared_columns_are_closed_with_untrusted_order() {
        let schema = RelationSchema::declared(columns(&["a", "b"]));
        assert_eq!(schema.completeness, Completeness::Closed);
        assert_eq!(schema.order, ColumnOrder::Untrusted);
        assert_eq!(schema.origin, SchemaOrigin::Declared);
    }

    #[test]
    fn inferred_columns_keep_a_trusted_order() {
        let schema =
            RelationSchema::inferred(columns(&["b", "a"]), Completeness::Closed);
        assert_eq!(schema.order, ColumnOrder::Trusted);
        assert_eq!(schema.origin, SchemaOrigin::Inferred);
    }

    #[test]
    fn update_reports_created_for_a_new_relation() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("vault", "hub_customer");
        let schema = RelationSchema::declared(columns(&["a"]));
        assert_eq!(
            catalog.update_or_create_relation(key.clone(), schema),
            SchemaChange::Created
        );
        assert!(catalog.find_relation(&key).is_some());
    }

    #[test]
    fn update_reports_change_only_when_names_or_order_differ() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("vault", "sat_customer");
        let inferred =
            |columns| RelationSchema::inferred(columns, Completeness::Closed);
        catalog.update_or_create_relation(key.clone(), inferred(columns(&["a", "b"])));

        let retyped = vec![typed("a", "int"), typed("b", "text")];
        let change = catalog.update_or_create_relation(key.clone(), inferred(retyped));
        assert_eq!(change, SchemaChange::Unchanged);
        let (_, stored) = catalog.find_relation(&key).unwrap();
        assert_eq!(stored.columns[0].data_type.as_deref(), Some("int"));

        let reordered = columns(&["b", "a"]);
        let change =
            catalog.update_or_create_relation(key.clone(), inferred(reordered));
        assert_eq!(change, SchemaChange::Changed);

        let renamed = columns(&["b", "c"]);
        let change = catalog.update_or_create_relation(key.clone(), inferred(renamed));
        assert_eq!(change, SchemaChange::Changed);
    }

    #[test]
    fn warehouse_columns_outrank_declared_ones() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("raw", "orders");
        let warehouse = RelationSchema::from_warehouse(vec![typed("id", "bigint(20)")]);
        catalog.update_or_create_relation(key.clone(), warehouse);
        let change = catalog.update_or_create_relation(
            key.clone(),
            RelationSchema::declared(columns(&["id", "email"])),
        );
        assert_eq!(change, SchemaChange::Unchanged);
        let (_, stored) = catalog.find_relation(&key).unwrap();
        assert_eq!(stored.origin, SchemaOrigin::Warehouse);
        assert_eq!(stored.completeness, Completeness::Closed);
        assert_eq!(stored.order, ColumnOrder::Trusted);
        catalog.update_or_create_relation(key.clone(), RelationSchema::open());
        assert_eq!(catalog.find_relation(&key).unwrap().1.columns.len(), 1);
    }

    #[test]
    fn warehouse_columns_never_replace_an_inferred_schema() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("dw", "stg_orders");
        let inferred = RelationSchema::inferred(columns(&["a"]), Completeness::Closed);
        catalog.update_or_create_relation(key.clone(), inferred);
        let warehouse = RelationSchema::from_warehouse(vec![typed("b", "int(11)")]);
        let change = catalog.update_or_create_relation(key.clone(), warehouse);
        assert_eq!(change, SchemaChange::Unchanged);
        assert_eq!(catalog.find_relation(&key).unwrap().1.columns[0].name, "a");
    }

    #[test]
    fn warehouse_types_win_over_an_inferred_schema() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("dw", "stg_orders");
        let inferred = || {
            RelationSchema::inferred(
                vec![typed("id", "bigint"), Column::named("note")],
                Completeness::Closed,
            )
        };
        catalog.update_or_create_relation(key.clone(), inferred());
        let warehouse = RelationSchema::from_warehouse(vec![
            typed("ID", "bigint(20)"),
            typed("note", "text"),
            typed("gone", "int(11)"),
        ]);
        let change = catalog.update_or_create_relation(key.clone(), warehouse);
        assert_eq!(change, SchemaChange::Unchanged);
        let types = |catalog: &Catalog| -> Vec<Option<String>> {
            let (_, stored) = catalog.find_relation(&key).unwrap();
            assert_eq!(stored.origin, SchemaOrigin::Inferred);
            stored
                .columns
                .iter()
                .map(|column| column.data_type.clone())
                .collect()
        };
        let expected = [Some("bigint(20)".to_string()), Some("text".to_string())];
        assert_eq!(types(&catalog), expected);
        catalog.update_or_create_relation(key.clone(), inferred());
        assert_eq!(types(&catalog), expected);
        let lookup = RelationKey::new("DW", "stg_orders");
        assert_eq!(catalog.find_warehouse_type(&lookup, "note"), Some("text"));
        assert_eq!(catalog.find_warehouse_type(&lookup, "missing"), None);

        catalog.remove_relation(&key);
        catalog.update_or_create_relation(key.clone(), inferred());
        assert_eq!(types(&catalog), [Some("bigint".to_string()), None]);
    }

    #[test]
    fn an_inferred_schema_keeps_the_types_of_the_warehouse_columns_it_replaces() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("dw", "stg_orders");
        let warehouse = RelationSchema::from_warehouse(vec![typed("id", "bigint(20)")]);
        catalog.update_or_create_relation(key.clone(), warehouse);
        let inferred = RelationSchema::inferred(
            vec![Column::named("id"), Column::named("added")],
            Completeness::Closed,
        );
        catalog.update_or_create_relation(key.clone(), inferred);
        let (_, stored) = catalog.find_relation(&key).unwrap();
        assert_eq!(stored.origin, SchemaOrigin::Inferred);
        assert_eq!(stored.columns[0].data_type.as_deref(), Some("bigint(20)"));
        assert_eq!(stored.columns[1].data_type, None);
        assert_eq!(catalog.find_warehouse_type(&key, "id"), Some("bigint(20)"));
    }

    #[test]
    fn replace_relation_ignores_the_origin() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("raw", "orders");
        let warehouse = RelationSchema::from_warehouse(vec![typed("id", "bigint(20)")]);
        catalog.update_or_create_relation(key.clone(), warehouse);
        let declared = RelationSchema::declared(columns(&["id", "email"]));
        let change = catalog.replace_relation(key.clone(), declared);
        assert_eq!(change, SchemaChange::Changed);
        assert_eq!(
            catalog.find_relation(&key).unwrap().1.origin,
            SchemaOrigin::Declared
        );
    }

    #[test]
    fn removed_relation_is_no_longer_found_in_any_case() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("Raw", "Orders");
        catalog.update_or_create_relation(key.clone(), RelationSchema::open());
        assert!(catalog.remove_relation(&key).is_some());
        assert!(catalog.find_relation(&key).is_none());
        assert!(
            catalog
                .find_relation(&RelationKey::new("raw", "orders"))
                .is_none()
        );
        assert!(catalog.remove_relation(&key).is_none());
    }

    #[test]
    fn update_reports_change_when_completeness_differs() {
        let mut catalog = Catalog::new();
        let key = RelationKey::new("vault", "link_order");
        let same_columns = || columns(&["a"]);
        let closed = RelationSchema::inferred(same_columns(), Completeness::Closed);
        let open = RelationSchema::inferred(same_columns(), Completeness::Open);
        catalog.update_or_create_relation(key.clone(), closed);
        let change = catalog.update_or_create_relation(key, open);
        assert_eq!(change, SchemaChange::Changed);
    }
}
