use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Graph node label used throughout the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeLabel {
    Person,
    Project,
    Topic,
    Decision,
    Architecture,
    Gotcha,
    Standard,
    Fact,
    Episode,
}

impl NodeLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Project => "Project",
            Self::Topic => "Topic",
            Self::Decision => "Decision",
            Self::Architecture => "Architecture",
            Self::Gotcha => "Gotcha",
            Self::Standard => "Standard",
            Self::Fact => "Fact",
            Self::Episode => "Episode",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "Person" => Some(Self::Person),
            "Project" => Some(Self::Project),
            "Topic" => Some(Self::Topic),
            "Decision" => Some(Self::Decision),
            "Architecture" => Some(Self::Architecture),
            "Gotcha" => Some(Self::Gotcha),
            "Standard" => Some(Self::Standard),
            "Fact" => Some(Self::Fact),
            "Episode" => Some(Self::Episode),
            _ => None,
        }
    }

    pub fn is_memory(self) -> bool {
        matches!(
            self,
            Self::Decision
                | Self::Architecture
                | Self::Gotcha
                | Self::Standard
                | Self::Fact
                | Self::Episode
        )
    }
}

impl std::fmt::Display for NodeLabel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where an episode originated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeSource {
    CodingAgent,
    Slack,
    Manual,
}

impl EpisodeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CodingAgent => "coding_agent",
            Self::Slack => "slack",
            Self::Manual => "manual",
        }
    }
}

/// Lifecycle status of a distilled memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Active,
    Superseded,
    Reverted,
}

impl MemoryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Reverted => "reverted",
        }
    }
}

/// Ingest a raw episode (session transcript, Slack thread, or manual note).
/// Idempotent on `idempotency_key`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EpisodeInput {
    /// Client-chosen key; repeats return the same episode without double-writing.
    pub idempotency_key: String,
    /// Origin of the episode.
    pub source: EpisodeSource,
    /// Full transcript or note body.
    pub body: String,
    /// Optional short summary.
    #[serde(default)]
    pub summary: Option<String>,
    /// Coding-agent identifier when `source` is `coding_agent`.
    #[serde(default)]
    pub agent: Option<String>,
    /// Slack channel name or id.
    #[serde(default)]
    pub channel: Option<String>,
    /// Slack thread timestamp.
    #[serde(default)]
    pub thread_ts: Option<String>,
    /// Permalink back to the source message or session.
    #[serde(default)]
    pub permalink: Option<String>,
    /// Human author when known.
    #[serde(default)]
    pub author: Option<String>,
    /// Project slug this episode belongs to.
    #[serde(default)]
    pub project: Option<String>,
    /// Mentioned person slugs.
    #[serde(default)]
    pub mentions: Vec<String>,
    /// Topic slugs to attach.
    #[serde(default)]
    pub topics: Vec<String>,
    /// Episode start time (UTC).
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    /// Episode end time (UTC).
    #[serde(default)]
    pub ended_at: Option<DateTime<Utc>>,
    /// When true, attempt immediate extraction into memories.
    #[serde(default)]
    pub extract_now: bool,
}

/// Create or update a distilled memory node.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MemoryWrite {
    /// Memory kind (`decision`, `architecture`, `gotcha`, `standard`, or `fact`).
    pub label: NodeLabel,
    /// Stable slug / name for the node.
    pub name: String,
    /// Human-readable title.
    #[serde(default)]
    pub title: Option<String>,
    /// Primary markdown body.
    #[serde(default)]
    pub body: String,
    /// Named markdown sections (grounds, symptom, fix, …).
    #[serde(default)]
    pub sections: BTreeMap<String, String>,
    /// Extra JSON properties stored on the node.
    #[serde(default)]
    #[schemars(schema_with = "object_schema")]
    pub properties: BTreeMap<String, serde_json::Value>,
    /// Project slug.
    #[serde(default)]
    pub project: Option<String>,
    /// Topic slugs.
    #[serde(default)]
    pub topics: Vec<String>,
    /// People who decided / authored this memory.
    #[serde(default)]
    pub decided_by: Vec<PersonRef>,
    /// Episode this memory was distilled from.
    #[serde(default)]
    pub from_episode: Option<String>,
    /// Name of an older memory this one replaces.
    #[serde(default)]
    pub supersedes: Option<String>,
    /// Why the older memory was superseded.
    #[serde(default)]
    pub supersede_reason: Option<String>,
    /// Optional slot key for mutually exclusive architecture notes.
    #[serde(default)]
    pub slot: Option<String>,
    /// Pin so retrieval boosts this memory.
    #[serde(default)]
    pub pinned: bool,
    /// Explicit status override.
    #[serde(default)]
    pub status: Option<MemoryStatus>,
    /// Bi-temporal valid-from timestamp.
    #[serde(default)]
    pub valid_from: Option<DateTime<Utc>>,
    /// Optional precomputed embedding vector.
    #[serde(default)]
    pub embedding: Option<Vec<f32>>,
}

fn object_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "additionalProperties": true
    })
}

/// Reference to a person on a decision.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PersonRef {
    /// Person slug or display name.
    pub name: String,
    /// Optional role (e.g. author, reviewer).
    #[serde(default)]
    pub role: Option<String>,
}

/// Hybrid recall query (BM25 + vector, fused with WRRF).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecallQuery {
    /// Natural-language question or search string.
    pub query: String,
    /// Maximum hits to return.
    #[serde(default = "default_k")]
    pub k: usize,
    /// Restrict results to a project slug.
    #[serde(default)]
    pub project: Option<String>,
    /// Restrict to these labels (empty = all memory labels).
    #[serde(default)]
    pub labels: Vec<NodeLabel>,
    /// Time-travel: evaluate the graph as of this UTC timestamp.
    #[serde(default)]
    pub as_of: Option<DateTime<Utc>>,
    /// Include superseded memories in results.
    #[serde(default)]
    pub include_superseded: bool,
    /// Synthesize a natural-language answer with the chat model.
    #[serde(default)]
    pub answer: bool,
}

fn default_k() -> usize {
    8
}

/// One hit from hybrid recall or a list endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecallHit {
    /// Node label string.
    pub label: String,
    /// Node name / slug.
    pub name: String,
    /// Display title when present.
    pub title: Option<String>,
    /// Body excerpt or full body.
    pub body: Option<String>,
    /// Combined retrieval score.
    pub score: f64,
    /// Memory status when applicable.
    pub status: Option<String>,
    /// When the decision was recorded.
    pub decided_at: Option<DateTime<Utc>>,
    /// Decision grounds section when present.
    pub grounds: Option<String>,
    /// People attached to the memory.
    pub decided_by: Vec<String>,
    /// Project slug.
    pub project: Option<String>,
    /// Source episode name.
    pub episode: Option<String>,
    /// Source permalink.
    pub permalink: Option<String>,
    /// True when this hit is superseded.
    #[serde(default)]
    pub superseded: bool,
    /// Per-signal score breakdown.
    #[serde(default)]
    pub score_details: BTreeMap<String, f64>,
}

/// Hybrid recall response.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecallResponse {
    /// Ranked hits.
    pub hits: Vec<RecallHit>,
    /// Optional synthesized answer when `answer` was true.
    #[serde(default)]
    pub answer: Option<String>,
    /// Server-side elapsed time in milliseconds.
    pub elapsed_ms: f64,
}

/// Chronological timeline query.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TimelineQuery {
    /// Inclusive start of the window (UTC).
    pub since: DateTime<Utc>,
    /// Optional inclusive end of the window (UTC).
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
    /// Restrict to a project slug.
    #[serde(default)]
    pub project: Option<String>,
    /// Maximum items to return.
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    50
}

/// One timeline row.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TimelineItem {
    /// Node label.
    pub label: String,
    /// Node name.
    pub name: String,
    /// Display title.
    pub title: Option<String>,
    /// Event timestamp.
    pub at: DateTime<Utc>,
    /// Project slug.
    pub project: Option<String>,
    /// Short summary when available.
    pub summary: Option<String>,
}

/// Run a dream / consolidation pass.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DreamRequest {
    /// Preview changes without writing.
    #[serde(default)]
    pub dry_run: bool,
    /// Cap how many clusters this pass considers.
    #[serde(default)]
    pub max_clusters: Option<usize>,
}

/// Result of a dream pass.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DreamReport {
    /// Whether this was a dry run.
    pub dry_run: bool,
    /// Episodes distilled into memories.
    pub episodes_distilled: usize,
    /// Clusters examined.
    pub clusters_considered: usize,
    /// Memories merged.
    pub merges: usize,
    /// Memories superseded.
    pub supersessions: usize,
    /// Graph links created.
    pub links_created: usize,
    /// Old episodes compacted.
    pub episodes_compacted: usize,
    /// True if cancelled mid-pass.
    pub cancelled: bool,
    /// Human-readable notes from the pass.
    pub notes: Vec<String>,
    /// Elapsed milliseconds.
    pub elapsed_ms: f64,
}

/// Session-start brief injected into coding agents.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionBrief {
    /// Project the brief was scoped to.
    pub project: Option<String>,
    /// Active standards for the project.
    pub standards: Vec<RecallHit>,
    /// Recent decisions.
    pub recent_decisions: Vec<RecallHit>,
    /// Known gotchas.
    pub gotchas: Vec<RecallHit>,
    /// True when the brief was truncated to the configured char budget.
    pub truncated: bool,
    /// Character count of the rendered brief.
    pub chars: usize,
}

/// Daemon / vault status.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StatusResponse {
    /// Hippo package version.
    pub version: String,
    /// Absolute vault path.
    pub vault_path: String,
    /// Counts of nodes by label.
    pub node_counts: BTreeMap<String, u64>,
    /// Whether a chat LLM is configured.
    pub llm_configured: bool,
    /// Whether an embedder is configured.
    pub embedder_configured: bool,
    /// Whether background dreaming is enabled.
    pub dream_enabled: bool,
}
