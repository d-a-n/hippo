use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodeInput {
    pub idempotency_key: String,
    pub source: EpisodeSource,
    pub body: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub thread_ts: Option<String>,
    #[serde(default)]
    pub permalink: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub mentions: Vec<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub extract_now: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryWrite {
    pub label: NodeLabel,
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub sections: BTreeMap<String, String>,
    #[serde(default)]
    pub properties: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub decided_by: Vec<PersonRef>,
    #[serde(default)]
    pub from_episode: Option<String>,
    #[serde(default)]
    pub supersedes: Option<String>,
    #[serde(default)]
    pub supersede_reason: Option<String>,
    #[serde(default)]
    pub slot: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub status: Option<MemoryStatus>,
    #[serde(default)]
    pub valid_from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub embedding: Option<Vec<f32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonRef {
    pub name: String,
    #[serde(default)]
    pub role: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallQuery {
    pub query: String,
    #[serde(default = "default_k")]
    pub k: usize,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub labels: Vec<NodeLabel>,
    #[serde(default)]
    pub as_of: Option<DateTime<Utc>>,
    #[serde(default)]
    pub include_superseded: bool,
    #[serde(default)]
    pub answer: bool,
}

fn default_k() -> usize {
    8
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallHit {
    pub label: String,
    pub name: String,
    pub title: Option<String>,
    pub body: Option<String>,
    pub score: f64,
    pub status: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
    pub grounds: Option<String>,
    pub decided_by: Vec<String>,
    pub project: Option<String>,
    pub episode: Option<String>,
    pub permalink: Option<String>,
    #[serde(default)]
    pub superseded: bool,
    #[serde(default)]
    pub score_details: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallResponse {
    pub hits: Vec<RecallHit>,
    #[serde(default)]
    pub answer: Option<String>,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineQuery {
    pub since: DateTime<Utc>,
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    50
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineItem {
    pub label: String,
    pub name: String,
    pub title: Option<String>,
    pub at: DateTime<Utc>,
    pub project: Option<String>,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamRequest {
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub max_clusters: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DreamReport {
    pub dry_run: bool,
    pub episodes_distilled: usize,
    pub clusters_considered: usize,
    pub merges: usize,
    pub supersessions: usize,
    pub links_created: usize,
    pub episodes_compacted: usize,
    pub cancelled: bool,
    pub notes: Vec<String>,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionBrief {
    pub project: Option<String>,
    pub standards: Vec<RecallHit>,
    pub recent_decisions: Vec<RecallHit>,
    pub gotchas: Vec<RecallHit>,
    pub truncated: bool,
    pub chars: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResponse {
    pub version: String,
    pub vault_path: String,
    pub node_counts: BTreeMap<String, u64>,
    pub llm_configured: bool,
    pub embedder_configured: bool,
    pub dream_enabled: bool,
}
