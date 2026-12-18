//! Shared request / response shapes for REST and MCP.
//!
//! These types are the single deserialization surface for both transports.
//! Doc comments become JSON Schema descriptions via `schemars`.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Filter a label list by optional project and limit.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ProjectLimitQuery {
    /// Project slug.
    #[serde(default)]
    pub project: Option<String>,
    /// Maximum rows to return.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Timeline query with optional window start (defaults to ~30 days ago).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct TimelineParams {
    /// Inclusive start of the window (UTC). Defaults to 30 days ago when omitted.
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
    /// Optional inclusive end of the window (UTC).
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
    /// Restrict to a project slug.
    #[serde(default)]
    pub project: Option<String>,
    /// Maximum items to return.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Read-only Cypher query.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CypherBody {
    /// Cypher statement (read-only).
    pub statement: String,
    /// Named parameters for the statement.
    #[serde(default)]
    #[schemars(schema_with = "object_schema")]
    pub parameters: serde_json::Map<String, Value>,
}

fn object_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "additionalProperties": true
    })
}

/// Session-start hook body.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SessionStartBody {
    /// Project slug to brief on.
    #[serde(default)]
    pub project: Option<String>,
}

/// Vault sync / git checkpoint body.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SyncBody {
    /// Optional commit message.
    #[serde(default)]
    pub message: Option<String>,
}

/// Architecture notes for one project.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ArchitectureQuery {
    /// Project slug (required).
    pub project: String,
}

/// Fetch a single node by label and name.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetNodeQuery {
    /// Node label (e.g. `Decision`, `Gotcha`, or snake_case forms accepted by MCP).
    pub label: String,
    /// Node name / slug.
    pub name: String,
}

/// Health check response.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HealthResponse {
    /// Always `true` when the process is up.
    pub ok: bool,
}

/// Name-only write acknowledgement.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NameResponse {
    /// Created or updated node name.
    pub name: String,
}

/// Episode ingest acknowledgement.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EpisodeResponse {
    /// Episode node name.
    pub episode: String,
}
