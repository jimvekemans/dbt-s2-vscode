//! Which columns a relation has, and how we know.

use std::collections::BTreeMap;

use s2_sql::sqlparser::ast::Ident;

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
        RelationSchema {
            columns,
            completeness: Completeness::Closed,
            order: ColumnOrder::Trusted,
            origin: SchemaOrigin::Unknown,
        } // dummy
    }

    /// From lineage of the model's own query.
    pub fn inferred(
        columns: Vec<Column>,
        completeness: Completeness,
    ) -> RelationSchema {
        RelationSchema {
            columns,
            completeness,
            order: ColumnOrder::Untrusted,
            origin: SchemaOrigin::Unknown,
        } // dummy
    }

    pub fn open() -> RelationSchema {
        RelationSchema::declared(Vec::new()) // dummy
    }

    /// Case-insensitive.
    pub fn find_column(&self, name: &str) -> Option<&Column> {
        let _ = name;
        None // dummy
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
}

impl Catalog {
    pub fn new() -> Catalog {
        Catalog::default()
    }

    pub fn update_or_create_relation(
        &mut self,
        key: RelationKey,
        schema: RelationSchema,
    ) -> SchemaChange {
        let _ = (key, schema);
        SchemaChange::Unchanged // dummy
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
        let _ = key;
        None // dummy
    }
}

/// `None` for zero or more than two name parts.
pub fn standardize_relation_name(
    parts: &[Ident],
    default_database: &DatabaseName,
) -> Option<RelationKey> {
    let _ = (parts, default_database);
    None // dummy
}
