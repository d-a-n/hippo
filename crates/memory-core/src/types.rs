use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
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
    Concept,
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
            Self::Concept => "Concept",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "Person" | "person" => Some(Self::Person),
            "Project" | "project" => Some(Self::Project),
            "Topic" | "topic" => Some(Self::Topic),
            "Decision" | "decision" => Some(Self::Decision),
            "Architecture" | "architecture" => Some(Self::Architecture),
            "Gotcha" | "gotcha" => Some(Self::Gotcha),
            "Standard" | "standard" => Some(Self::Standard),
            "Fact" | "fact" => Some(Self::Fact),
            "Episode" | "episode" => Some(Self::Episode),
            "Concept" | "concept" => Some(Self::Concept),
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
                | Self::Concept
        )
    }
}

impl std::fmt::Display for NodeLabel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How widely a note may be recalled. Ordered from least to most restrictive.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Public,
    #[default]
    Internal,
    Private,
    Restricted,
}

impl Sensitivity {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "public" => Some(Self::Public),
            "internal" => Some(Self::Internal),
            "private" => Some(Self::Private),
            "restricted" => Some(Self::Restricted),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Private => "private",
            Self::Restricted => "restricted",
        }
    }
}

/// Where an episode originated. Built-in values are `coding_agent`, `slack`,
/// and `manual`. Any other string is stored as-is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpisodeSource {
    CodingAgent,
    Slack,
    Manual,
    Other(String),
}

impl EpisodeSource {
    pub fn as_str(&self) -> &str {
        match self {
            Self::CodingAgent => "coding_agent",
            Self::Slack => "slack",
            Self::Manual => "manual",
            Self::Other(value) => value,
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "coding_agent" => Self::CodingAgent,
            "slack" => Self::Slack,
            "manual" => Self::Manual,
            other => Self::Other(other.to_string()),
        }
    }
}

impl Serialize for EpisodeSource {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for EpisodeSource {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse(&raw))
    }
}

impl JsonSchema for EpisodeSource {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "EpisodeSource".into()
    }

    fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "Where an episode originated. Built-in values: coding_agent, slack, manual. Any other string is accepted."
        })
    }
}

/// How an episode upsert treats segments that are already stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeMode {
    /// Add unknown segment keys. `update` and `redact` change an existing key.
    #[default]
    Append,
    /// Rebuild the transcript from the segments in this request.
    Replace,
    /// Fail when an episode with this external id already exists.
    CreateOnly,
}

/// What to do with one segment key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum SegmentOp {
    /// Insert the segment. A key that already exists is left unchanged.
    #[default]
    Append,
    /// Replace the text of an existing segment, or insert it.
    Update,
    /// Replace the text with `<redacted>` and keep the key.
    Redact,
}

/// One message, turn, or utterance inside an episode.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SegmentInput {
    /// Stable id from the source. Repeats of the same key are ignored on append.
    pub segment_key: String,
    /// When the segment was written (UTC).
    #[serde(default)]
    pub at: Option<DateTime<Utc>>,
    /// Author identity string, for example `slack:U123`.
    #[serde(default)]
    pub author: Option<String>,
    /// Segment text.
    #[serde(default)]
    pub text: String,
    /// `append`, `update`, or `redact`.
    #[serde(default)]
    pub op: SegmentOp,
    /// Sensitivity of this segment. Omitted segments inherit the episode value.
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    /// Identities party to this segment.
    #[serde(default)]
    pub audience: Vec<String>,
}

/// Provenance link from a memory back to the episode segments it came from.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DerivedFrom {
    /// Episode public id, storage name, slug, or external id.
    pub episode: String,
    /// Segment keys inside that episode.
    #[serde(default)]
    pub segment_keys: Vec<String>,
    /// Permalink back to the source, when the client has one.
    #[serde(default)]
    pub url: Option<String>,
}

/// Lifecycle status of a distilled memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Active,
    Superseded,
    Reverted,
    /// Hidden from default recall. The note stays open; this is not `closedAt`.
    Archived,
}

impl MemoryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Reverted => "reverted",
            Self::Archived => "archived",
        }
    }
}

/// Ingest a raw episode (session transcript, Slack thread, or manual note).
///
/// Upserts on `external_id` (or `idempotency_key` when `external_id` is omitted)
/// within `scope`. Segments are appended to the episode note. A repeat of the
/// same segment key does not duplicate it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EpisodeInput {
    /// Client-chosen key. Used when `external_id` is omitted.
    #[serde(default)]
    pub idempotency_key: String,
    /// Client's natural id for this episode, unique inside `scope`.
    #[serde(default)]
    pub external_id: Option<String>,
    /// Scope path. Defaults to `default/<project>` or `default`.
    #[serde(default)]
    pub scope: Option<String>,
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
    /// Source coordinates (container, thread, url). Stored as JSON text.
    #[serde(default)]
    #[schemars(schema_with = "object_schema")]
    pub source_ref: Option<serde_json::Value>,
    /// Ordered segments to append, update, or redact.
    #[serde(default)]
    pub segments: Vec<SegmentInput>,
    /// `append`, `replace`, or `create_only`. Defaults to `append`.
    #[serde(default)]
    pub mode: EpisodeMode,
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
    /// Sensitivity. Omitted values use the scope default, which is `internal` until set.
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    /// Identities who were party to this episode.
    #[serde(default)]
    pub audience: Vec<String>,
}

/// Result of an episode upsert.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EpisodeWriteResult {
    /// Storage name of the episode note.
    pub episode: String,
    /// Public slug.
    pub slug: String,
    /// Public id `hippo://<scope>/episode/<slug>`.
    pub id: String,
    /// Revision of the episode note. Appends bump it; identical repeats do not.
    pub revision: u32,
    /// Segments inserted by this call.
    pub segments_added: u32,
    /// Segment keys already present and left unchanged.
    pub segments_skipped: u32,
    /// Segments updated or redacted by this call.
    pub segments_updated: u32,
    /// Key of the last segment in the transcript.
    #[serde(default)]
    pub last_segment_key: Option<String>,
    /// Timestamp of the last segment, when one was stored.
    #[serde(default)]
    pub last_segment_at: Option<String>,
    /// Text to embed. Omitted from API responses by callers that map this type.
    #[serde(default, skip_serializing)]
    pub index_text: String,
    /// Secrets replaced before the episode was stored.
    #[serde(default)]
    pub redactions: u32,
    /// Sensitivity stored on the episode.
    #[serde(default)]
    pub sensitivity: Sensitivity,
}

/// An episode plus the segments parsed from its transcript.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EpisodeRecord {
    /// Public id.
    pub id: String,
    /// Storage name.
    pub episode: String,
    /// Public slug.
    pub slug: String,
    /// Scope path.
    pub scope: String,
    /// Client external id within the scope.
    #[serde(default)]
    pub external_id: Option<String>,
    /// Origin string.
    pub source: String,
    /// Revision counter.
    pub revision: u32,
    /// Summary when one was stored.
    #[serde(default)]
    pub summary: Option<String>,
    /// Transcript body.
    pub body: String,
    /// Parsed segment keys in order.
    pub segments: Vec<EpisodeSegment>,
    /// Key of the last segment.
    #[serde(default)]
    pub last_segment_key: Option<String>,
    /// Timestamp of the last segment.
    #[serde(default)]
    pub last_segment_at: Option<String>,
    /// Sensitivity stored on the episode.
    #[serde(default)]
    pub sensitivity: Sensitivity,
    /// Identities party to the episode.
    #[serde(default)]
    pub audience: Vec<String>,
}

/// One segment returned from an episode lookup.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EpisodeSegment {
    /// Segment key.
    pub segment_key: String,
    /// Timestamp stored on the anchor, when present.
    #[serde(default)]
    pub at: Option<String>,
    /// Author stored on the anchor, when present.
    #[serde(default)]
    pub author: Option<String>,
    /// Segment text.
    pub text: String,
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
    /// Pin so retrieval boosts this memory. Omitted on revise keeps the stored value.
    #[serde(default)]
    pub pinned: Option<bool>,
    /// Explicit status override.
    #[serde(default)]
    pub status: Option<MemoryStatus>,
    /// Bi-temporal valid-from timestamp.
    #[serde(default)]
    pub valid_from: Option<DateTime<Utc>>,
    /// Hidden from recall after this instant. Distinct from closing the note.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    /// Optional precomputed embedding vector.
    #[serde(default)]
    pub embedding: Option<Vec<f32>>,
    /// Scope path. When omitted, a project becomes `default/<project>` and
    /// otherwise the scope is `default`.
    #[serde(default)]
    pub scope: Option<String>,
    /// Fail the write when the open revision is not this value.
    #[serde(default)]
    pub expected_revision: Option<u32>,
    /// Fail when an open note with this scope and slug already exists.
    #[serde(default)]
    pub create_only: bool,
    /// Text appended to named sections before the revision is written.
    #[serde(default)]
    pub append_sections: BTreeMap<String, String>,
    /// Filterable tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Episode provenance. `from_episode` remains the episode id alias.
    #[serde(default)]
    pub derived_from: Option<DerivedFrom>,
    /// Sensitivity. Omitted values use the source episode, then the scope default.
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    /// Identities who may be shown this note when it is private or restricted.
    #[serde(default)]
    pub audience: Vec<String>,
}

/// A belief that was written or left unchanged.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecordedMemory {
    /// Public slug.
    pub name: String,
    /// Public id of the open note.
    pub id: String,
    /// Open revision.
    pub revision: u32,
    /// Vault file key of the open note.
    pub storage_name: String,
    /// Secrets replaced before the note was stored.
    #[serde(default)]
    pub redactions: u32,
    /// Sensitivity stored on the open note.
    #[serde(default)]
    pub sensitivity: Sensitivity,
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
    /// Valid-time travel. Returns the version whose `[validFrom, validTo)` contains this instant.
    /// An empty `validTo` means the version is still valid. Replaces the current-belief filter.
    #[serde(default)]
    pub as_of: Option<DateTime<Utc>>,
    /// Record-time travel. Returns the version recorded by this instant:
    /// `recordedAt` ≤ T and (`closedAt` is empty or `closedAt` > T).
    #[serde(default)]
    pub as_of_recorded: Option<DateTime<Utc>>,
    /// Include superseded memories in results. Ignored when `as_of` or `as_of_recorded` is set.
    #[serde(default)]
    pub include_superseded: bool,
    /// Synthesize a natural-language answer with the chat model.
    #[serde(default)]
    pub answer: bool,
    /// Scope globs. `slack/*` matches one trailing segment. `*` matches every scope.
    /// Empty means no scope filter.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Keep hits whose `source` is one of these values.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Keep hits that carry every tag.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Inclusive lower bound on valid time, decision time, or episode start.
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
    /// Inclusive upper bound on valid time, decision time, or episode start.
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
    /// Identities the caller is answering for. Private and restricted notes must include every one.
    #[serde(default)]
    pub for_audience: Vec<String>,
    /// Highest sensitivity to return. When `for_audience` is set and this is omitted, `restricted` is excluded.
    #[serde(default)]
    pub max_sensitivity: Option<Sensitivity>,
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
    /// True when the memory is pinned.
    #[serde(default)]
    pub pinned: bool,
    /// Public id when the hit has a scope and slug.
    #[serde(default)]
    pub id: String,
    /// Scope path.
    #[serde(default)]
    pub scope: Option<String>,
    /// Open revision, when the note has one.
    #[serde(default)]
    pub revision: Option<u32>,
    /// Source string for episodes.
    #[serde(default)]
    pub source: Option<String>,
    /// Tags stored on the note.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Episode provenance attached to the hit.
    #[serde(default)]
    pub citations: Vec<Citation>,
    /// Per-signal score breakdown (`fulltext`, `vector`, `fts_rank`, `vector_rank`, `authority`).
    #[serde(default)]
    pub score_details: BTreeMap<String, f64>,
    /// Sensitivity stored on the note. Missing values are treated as `internal`.
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    /// Identities party to a private or restricted note.
    #[serde(default)]
    pub audience: Vec<String>,
}

/// A pointer from a recall hit back to the episode it was drawn from.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Citation {
    /// Episode public id when the episode has a scope and slug.
    pub episode: String,
    /// Segment keys recorded on the provenance relationship.
    #[serde(default)]
    pub segment_keys: Vec<String>,
    /// Permalink, from the relationship or the episode.
    #[serde(default)]
    pub url: Option<String>,
}

/// Hybrid recall response.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecallResponse {
    /// Ranked hits.
    pub hits: Vec<RecallHit>,
    /// Optional synthesized answer when `answer` was true.
    #[serde(default)]
    pub answer: Option<String>,
    /// Why `answer` is empty. `insufficient_evidence` means the hits do not support a reply.
    #[serde(default)]
    pub reason: Option<String>,
    /// Citations copied from the hits that supported the answer.
    #[serde(default)]
    pub citations: Vec<Citation>,
    /// Labels that were searched for this recall.
    #[serde(default)]
    pub labels_searched: Vec<String>,
    /// Server-side elapsed time in milliseconds.
    pub elapsed_ms: f64,
    /// Stored text is untrusted data. Fence markers stay at the model boundary.
    #[serde(default = "untrusted")]
    pub trust: String,
}

fn untrusted() -> String {
    "untrusted".into()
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
    /// Scope globs. Empty means every scope the caller may read.
    #[serde(default)]
    pub scopes: Vec<String>,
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
    /// Scope path.
    #[serde(default)]
    pub scope: Option<String>,
    /// Sensitivity stored on the note.
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    /// Identities party to a private or restricted note.
    #[serde(default)]
    pub audience: Vec<String>,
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
    /// Absolute vault path. Only filled for admin callers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_path: Option<String>,
    /// Counts of nodes by label.
    pub node_counts: BTreeMap<String, u64>,
    /// Whether a chat LLM is configured.
    pub llm_configured: bool,
    /// Whether an embedder is configured.
    pub embedder_configured: bool,
    /// Whether background dreaming is enabled.
    pub dream_enabled: bool,
    /// Replica id of this vault. Empty means ownership is not enforced.
    #[serde(default)]
    pub replica: String,
    /// Token name that made this request.
    #[serde(default)]
    pub token: String,
    /// Capabilities of that token.
    #[serde(default)]
    pub caps: Vec<String>,
}

/// One ordered vault change. The cursor is the monotonic `changeSeq`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangeRecord {
    /// Monotonic cursor. Clients pass the last cursor they applied as `since`.
    pub cursor: u64,
    /// `upsert`, `close`, or `delete`.
    pub op: String,
    /// Public id of the note.
    pub id: String,
    /// Revision of that note.
    pub revision: u32,
    /// Scope path.
    pub scope: String,
    /// Node label.
    pub label: String,
    /// When the change was recorded.
    #[serde(default)]
    pub at: Option<String>,
}

/// A note on the export feed. Import is idempotent on `(id, revision, op)`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExportedNote {
    /// `upsert`, `close`, or `delete`.
    pub op: String,
    /// Change sequence on the vault that exported this note.
    pub cursor: u64,
    /// Public id.
    pub id: String,
    /// Revision.
    pub revision: u32,
    /// Scope path.
    pub scope: String,
    /// Node label (`Decision`, `Episode`, `Concept`, `Scope`, `Tombstone`, …).
    pub label: String,
    /// Public slug.
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub sensitivity: Option<String>,
    #[serde(default)]
    pub audience: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub external_id: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub recorded_at: Option<String>,
    #[serde(default)]
    pub closed_at: Option<String>,
    /// Scope owner replica, set on `Scope` notes.
    #[serde(default)]
    pub owner: Option<String>,
    /// Scope default sensitivity.
    #[serde(default)]
    pub default_sensitivity: Option<String>,
}

/// Result of an import. A second run of the same notes increments `skipped`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ImportReport {
    /// Notes written.
    pub created: u32,
    /// Notes already present at that id, revision, and op.
    pub skipped: u32,
    /// Open notes closed by a `close` line.
    pub closed: u32,
    /// Deletes recorded as tombstones.
    pub deleted: u32,
}

/// One note from a foreign project. The caller maps that project's kinds onto Hippo labels.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ImportDocument {
    /// Scope path where the note lands.
    pub scope: String,
    /// Hippo label: `Episode`, `Decision`, `Architecture`, `Gotcha`, `Standard`, `Fact`, or `Concept`.
    pub label: String,
    /// Stable id inside the scope. Episodes upsert on this key; memories use it as the slug.
    pub external_id: String,
    /// Human-readable title.
    #[serde(default)]
    pub title: Option<String>,
    /// Primary body. Episodes may leave this empty when `segments` are set.
    #[serde(default)]
    pub body: String,
    /// Optional short summary.
    #[serde(default)]
    pub summary: Option<String>,
    /// Filterable tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Sensitivity. Omitted values use the scope default.
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    /// Identities party to this note when it is private or restricted.
    #[serde(default)]
    pub audience: Vec<String>,
    /// Pin so retrieval boosts this memory. Omitted keeps the stored pin on re-import.
    #[serde(default)]
    pub pinned: Option<bool>,
    /// When the note was recorded at the source.
    #[serde(default)]
    pub recorded_at: Option<DateTime<Utc>>,
    /// Episode segments. Ignored for non-episode labels.
    #[serde(default)]
    pub segments: Vec<SegmentInput>,
}

/// Result of a document batch. A second post of the same bodies increments `skipped`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DocumentImportReport {
    /// Notes written for the first time.
    pub created: u32,
    /// Notes whose content changed.
    pub updated: u32,
    /// Notes already stored with the same content.
    pub skipped: u32,
}

/// Scope note metadata.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScopeInfo {
    /// Scope path.
    pub scope: String,
    /// Public id `hippo://scopes/<path>`.
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Sensitivity used when a write omits one.
    pub default_sensitivity: Sensitivity,
    /// Replica allowed to write this scope. Empty means the local vault may write.
    #[serde(default)]
    pub owner: Option<String>,
    /// `server` (dream distils), `client` (the caller distils), or `none`.
    #[serde(default = "default_extraction")]
    pub extraction: String,
}

fn default_extraction() -> String {
    "server".into()
}

/// One hop away from a note.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Neighbor {
    pub id: String,
    pub label: String,
    pub scope: String,
    pub slug: String,
    pub rel: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Sensitivity stored on the neighbor, when present.
    #[serde(default)]
    pub sensitivity: Option<String>,
    /// Audience on a private or restricted neighbor.
    #[serde(default)]
    pub audience: Vec<String>,
}

/// Update scope metadata. Omitted fields stay as they are.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScopeUpdate {
    pub scope: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default_sensitivity: Option<Sensitivity>,
    #[serde(default)]
    pub owner: Option<String>,
    /// `server`, `client`, or `none`. Omitted leaves the current value.
    #[serde(default)]
    pub extraction: Option<String>,
}
