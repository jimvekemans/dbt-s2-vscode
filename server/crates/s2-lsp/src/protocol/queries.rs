//! The wire types of the notifications that change a query while it runs or after it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Lifts or sets again the time limit of the query with this token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "KeepQueryAliveParams.ts")]
pub struct KeepQueryAliveParams {
    /// The `queryToken` the query was started with.
    pub query_token: String,
    /// On: the query has no time limit. Off: it is stopped `timeoutSeconds` from now.
    pub keep_alive: bool,
    /// The limit when `keepAlive` is off, 1 to 600 (`dbtS2.live.timeoutSeconds`).
    pub timeout_seconds: u32,
}

/// Cancels the query with this token if it runs, and forgets its rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "CloseQueryParams.ts")]
pub struct CloseQueryParams {
    /// The `queryToken` the query was started with.
    pub query_token: String,
}
