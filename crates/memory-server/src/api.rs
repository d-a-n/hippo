//! Shared request / response shapes for REST and MCP.
//!
//! These types are the single deserialization surface for both transports.
//! Doc comments become JSON Schema descriptions via `schemars`.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Split a comma-separated scopes query string into globs.
pub(crate) fn split_scopes(raw: Option<String>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Change feed query. `scopes` is a comma-separated list of scope globs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ChangeParams {
    /// Return changes whose cursor is greater than this.
    #[serde(default)]
    pub since: Option<u64>,
    /// Comma-separated scope globs. Empty means every scope the token can read.
    #[serde(default)]
    pub scopes: Option<String>,
    /// Maximum changes to return.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Export query. Same filters as the change feed, with full note bodies.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ExportParams {
    #[serde(default)]
    pub since: Option<u64>,
    #[serde(default)]
    pub scopes: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Import a page of exported notes. A repeat of the same `(id, revision, op)` is skipped.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ImportBody {
    /// Count what would change and write nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Notes in change order.
    pub notes: Vec<memory_core::ExportedNote>,
}

/// Import notes from a foreign project. The caller maps that project's kinds onto Hippo labels.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ImportDocumentsBody {
    /// Provenance string stored on each note. Hippo does not interpret it.
    pub source: String,
    /// Count what would change and write nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Documents to upsert.
    pub documents: Vec<memory_core::ImportDocument>,
}

/// Scope lookup. The path may contain slashes, so it is a query parameter.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScopeQuery {
    pub scope: String,
}

/// Depth-limited neighborhood of one note.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NeighborQuery {
    /// Public id `hippo://<scope>/<label>/<slug>`.
    pub id: String,
    /// Hops to walk, from 1 to 3.
    #[serde(default)]
    pub depth: Option<u32>,
}

/// A page of neighboring notes.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NeighborPage {
    pub neighbors: Vec<memory_core::Neighbor>,
}

/// Feedback on a recalled note. `wrong` and `stale` set `needsReview`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FeedbackBody {
    pub id: String,
    /// `useful`, `wrong`, or `stale`.
    pub signal: String,
}

/// Delete a note and leave a body-less tombstone on the change feed.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PurgeBody {
    pub id: String,
}

/// Lint one scope for missing provenance and contradictions.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LintQuery {
    pub scope: String,
}

/// Notes found by lint.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LintReport {
    pub notes: Vec<String>,
}

/// Archive `from` and point it at `into`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MergeBody {
    pub from: String,
    /// Person the source is folded into.
    pub into: String,
}

/// Readiness probe body.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReadyResponse {
    pub ready: bool,
}

/// A page of exported notes.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExportPage {
    pub notes: Vec<memory_core::ExportedNote>,
}

/// A page of change records.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangePage {
    pub changes: Vec<memory_core::ChangeRecord>,
}

/// Filter a label list by optional project and limit.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ProjectLimitQuery {
    /// Project slug.
    #[serde(default)]
    pub project: Option<String>,
    /// Comma-separated scope globs. Empty means every scope the token can read.
    #[serde(default)]
    pub scopes: Option<String>,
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
    /// Comma-separated scope globs. Empty means every scope the token can read.
    #[serde(default)]
    pub scopes: Option<String>,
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

/// Fetch a single node by public id, or by label and slug.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetNodeQuery {
    /// Public id `hippo://<scope>/<label>/<slug>`, optionally `@revision`.
    #[serde(default)]
    pub id: Option<String>,
    /// Node label (e.g. `Decision`, `Gotcha`, or snake_case forms accepted by MCP).
    #[serde(default)]
    pub label: Option<String>,
    /// Public slug or storage name.
    #[serde(default)]
    pub name: Option<String>,
    /// Scope path. Required when a bare slug exists in more than one scope.
    #[serde(default)]
    pub scope: Option<String>,
    /// Closed revision. Omit for the open note.
    #[serde(default)]
    pub revision: Option<u32>,
}

/// Look up one episode by public id or by scope and external id.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EpisodeLookup {
    /// Public id `hippo://<scope>/episode/<slug>`.
    #[serde(default)]
    pub id: Option<String>,
    /// Scope path when `external_id` is set.
    #[serde(default)]
    pub scope: Option<String>,
    /// Client external id or legacy idempotency key.
    #[serde(default)]
    pub external_id: Option<String>,
}

/// Create a relationship that the ontology already declares.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkBody {
    /// Public id, slug, or storage name of the source note.
    pub from: String,
    /// Public id, slug, or storage name of the target note.
    pub to: String,
    /// Relationship type, in snake or screaming snake case.
    pub rel: String,
    /// Segment keys stored on the relationship when it records provenance.
    #[serde(default)]
    pub segment_keys: Vec<String>,
    /// Permalink stored on the relationship.
    #[serde(default)]
    pub url: Option<String>,
}

/// Health check response.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HealthResponse {
    /// Always `true` when the process is up.
    pub ok: bool,
}
