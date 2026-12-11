//! The file that keeps a sync's result: `<cache>/warehouse/`, one per host, port,
//! user and database, because what a user sees depends on their privileges.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use s2_catalog::{ConversionLevel, RelationKey};
use s2_warehouse::ConnectionDetails;
use serde::{Deserialize, Serialize};

use crate::{NotFoundReason, WarehouseColumn, WarehouseRelation, WarehouseSnapshot};

const FORMAT_VERSION: u32 = 1;
const FOLDER: &str = "warehouse";

/// Where the columns were read, and as whom: the file's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarehouseAddress {
    pub host: String,
    pub port: String,
    pub user: String,
    pub database: String,
}

impl WarehouseAddress {
    pub fn of(details: &ConnectionDetails) -> WarehouseAddress {
        WarehouseAddress {
            host: details.host(),
            port: details.port(),
            user: details.user(),
            database: details.database(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotFileError {
    #[error("cannot read {path}: {reason}")]
    Read { path: PathBuf, reason: String },
    #[error("cannot write {path}: {reason}")]
    Write { path: PathBuf, reason: String },
    #[error("{path} holds the warehouse columns of another connection")]
    OtherAddress { path: PathBuf },
}

/// `<cache>/warehouse/<user>@<host>-<port>-<database>.json`, with every character
/// outside letters, digits, `.`, `_` and `-` replaced.
pub fn prepare_snapshot_path(cache_dir: &Path, address: &WarehouseAddress) -> PathBuf {
    let name = format!(
        "{}@{}-{}-{}.json",
        standardize_file_part(&address.user),
        standardize_file_part(&address.host),
        standardize_file_part(&address.port),
        standardize_file_part(&address.database)
    );
    cache_dir.join(FOLDER).join(name)
}

/// Replaces the file in one step; the file is readable by its owner only (0600).
pub fn write_warehouse_snapshot(
    path: &Path,
    address: &WarehouseAddress,
    snapshot: &WarehouseSnapshot,
) -> Result<(), SnapshotFileError> {
    let error = |reason: String| SnapshotFileError::Write {
        path: path.to_path_buf(),
        reason,
    };
    let text = serde_json::to_string_pretty(&prepare_file(address, snapshot))
        .map_err(|problem| error(problem.to_string()))?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|problem| error(problem.to_string()))?;
    }
    let partial = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&partial)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(&partial, path));
    if let Err(problem) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(error(problem.to_string()));
    }
    Ok(())
}

/// Refuses a file written for another host, port, user or database.
pub fn read_warehouse_snapshot(
    path: &Path,
    address: &WarehouseAddress,
) -> Result<WarehouseSnapshot, SnapshotFileError> {
    let error = |reason: String| SnapshotFileError::Read {
        path: path.to_path_buf(),
        reason,
    };
    let text =
        std::fs::read_to_string(path).map_err(|problem| error(problem.to_string()))?;
    let file: SnapshotFile =
        serde_json::from_str(&text).map_err(|problem| error(problem.to_string()))?;
    if file.version != FORMAT_VERSION {
        return Err(error(format!("unknown format version {}", file.version)));
    }
    if file.address() != *address {
        return Err(SnapshotFileError::OtherAddress {
            path: path.to_path_buf(),
        });
    }
    Ok(file.into_snapshot())
}

fn standardize_file_part(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '_' | '-' => character,
            _ => '_',
        })
        .collect()
}

#[derive(Serialize, Deserialize)]
struct SnapshotFile {
    version: u32,
    host: String,
    port: String,
    user: String,
    database: String,
    /// Seconds since 1970-01-01 UTC.
    read_at: u64,
    /// Absent in files written before it was kept, and when it was not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversion_level: Option<String>,
    relations: Vec<RelationEntry>,
}

#[derive(Serialize, Deserialize)]
struct RelationEntry {
    database: String,
    table: String,
    /// Absent when not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    columns: Option<Vec<ColumnEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    not_found: Option<NotFoundEntry>,
}

#[derive(Serialize, Deserialize)]
struct ColumnEntry {
    name: String,
    #[serde(rename = "type")]
    column_type: String,
    nullable: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum NotFoundEntry {
    NoColumns,
    NameNotSent,
}

fn prepare_file(
    address: &WarehouseAddress,
    snapshot: &WarehouseSnapshot,
) -> SnapshotFile {
    let relations = snapshot
        .relations
        .iter()
        .map(|(key, relation)| {
            let (columns, not_found) = match relation {
                WarehouseRelation::Found(columns) => {
                    (Some(columns.iter().map(prepare_column).collect()), None)
                }
                WarehouseRelation::NotFound(reason) => {
                    (None, Some(prepare_reason(*reason)))
                }
            };
            RelationEntry {
                database: key.database.clone(),
                table: key.table.clone(),
                columns,
                not_found,
            }
        })
        .collect();
    SnapshotFile {
        version: FORMAT_VERSION,
        host: address.host.clone(),
        port: address.port.clone(),
        user: address.user.clone(),
        database: address.database.clone(),
        read_at: snapshot
            .read_at
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or_default(),
        conversion_level: snapshot.conversion_level.map(|level| level.to_string()),
        relations,
    }
}

fn prepare_column(column: &WarehouseColumn) -> ColumnEntry {
    ColumnEntry {
        name: column.name.clone(),
        column_type: column.column_type.clone(),
        nullable: column.nullable,
    }
}

fn prepare_reason(reason: NotFoundReason) -> NotFoundEntry {
    match reason {
        NotFoundReason::NoColumns => NotFoundEntry::NoColumns,
        NotFoundReason::NameNotSent => NotFoundEntry::NameNotSent,
    }
}

impl SnapshotFile {
    fn address(&self) -> WarehouseAddress {
        WarehouseAddress {
            host: self.host.clone(),
            port: self.port.clone(),
            user: self.user.clone(),
            database: self.database.clone(),
        }
    }

    fn into_snapshot(self) -> WarehouseSnapshot {
        let mut relations = BTreeMap::new();
        for entry in self.relations {
            let key = RelationKey::new(&entry.database, &entry.table);
            let relation = match (entry.columns, entry.not_found) {
                (Some(columns), _) => WarehouseRelation::Found(
                    columns
                        .into_iter()
                        .map(|column| WarehouseColumn {
                            name: column.name,
                            column_type: column.column_type,
                            nullable: column.nullable,
                        })
                        .collect(),
                ),
                (None, Some(NotFoundEntry::NameNotSent)) => {
                    WarehouseRelation::NotFound(NotFoundReason::NameNotSent)
                }
                (None, _) => WarehouseRelation::NotFound(NotFoundReason::NoColumns),
            };
            relations.insert(key, relation);
        }
        WarehouseSnapshot {
            read_at: UNIX_EPOCH + Duration::from_secs(self.read_at),
            relations,
            conversion_level: self
                .conversion_level
                .as_deref()
                .and_then(ConversionLevel::read),
        }
    }
}
