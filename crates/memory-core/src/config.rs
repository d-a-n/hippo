use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub vault: VaultConfig,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default)]
    pub dream: DreamConfig,
    #[serde(default)]
    pub git: GitConfig,
    #[serde(default)]
    pub retrieval: RetrievalConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultConfig {
    pub path: PathBuf,
    #[serde(default = "default_body_props")]
    pub markdown_body_properties: String,
}

fn default_body_props() -> String {
    "body,grounds,alternatives,symptom,root_cause,fix,components,data_flow,rationale,examples,summary"
        .into()
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::from("./memory-vault"),
            markdown_body_properties: default_body_props(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default = "default_true")]
    pub mcp_enabled: bool,
    #[serde(default = "default_brief_chars")]
    pub session_brief_max_chars: usize,
}

fn default_bind() -> String {
    "127.0.0.1:8765".into()
}
fn default_true() -> bool {
    true
}
fn default_brief_chars() -> usize {
    6000
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: default_bind(),
            auth_token: None,
            mcp_enabled: true,
            session_brief_max_chars: default_brief_chars(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// OpenAI-compatible base URL, e.g. https://api.openai.com/v1
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default = "default_chat_model")]
    pub chat_model: String,
    #[serde(default = "default_embed_model")]
    pub embed_model: String,
    #[serde(default = "default_embed_dims")]
    pub embed_dimensions: usize,
    /// Optional Anthropic API key; when set with anthropic_base_url, chat uses Anthropic Messages API.
    #[serde(default)]
    pub anthropic_api_key: Option<String>,
    #[serde(default)]
    pub anthropic_base_url: Option<String>,
    #[serde(default = "default_anthropic_model")]
    pub anthropic_model: String,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_chat_model() -> String {
    "gpt-4.1-mini".into()
}
fn default_embed_model() -> String {
    "text-embedding-3-small".into()
}
fn default_embed_dims() -> usize {
    1536
}
fn default_anthropic_model() -> String {
    "claude-sonnet-4-5".into()
}
fn default_timeout_secs() -> u64 {
    120
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: None,
            api_key: None,
            chat_model: default_chat_model(),
            embed_model: default_embed_model(),
            embed_dimensions: default_embed_dims(),
            anthropic_api_key: None,
            anthropic_base_url: None,
            anthropic_model: default_anthropic_model(),
            timeout_secs: default_timeout_secs(),
        }
    }
}

impl LlmConfig {
    pub fn chat_configured(&self) -> bool {
        (self.api_key.is_some() && self.base_url.is_some()) || self.anthropic_api_key.is_some()
    }

    pub fn embed_configured(&self) -> bool {
        self.api_key.is_some() && self.base_url.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_idle")]
    pub idle_window_secs: u64,
    #[serde(default = "default_max_clusters")]
    pub max_clusters_per_run: usize,
    #[serde(default = "default_min_cold")]
    pub min_cold_pages: usize,
    #[serde(default = "default_compact_days")]
    pub episode_compact_after_days: u64,
    #[serde(default = "default_contradiction_min")]
    pub contradiction_band_min: f64,
    #[serde(default = "default_contradiction_max")]
    pub contradiction_band_max: f64,
    #[serde(default)]
    pub auto_git_commit: bool,
}

fn default_idle() -> u64 {
    300
}
fn default_max_clusters() -> usize {
    8
}
fn default_min_cold() -> usize {
    3
}
fn default_compact_days() -> u64 {
    90
}
fn default_contradiction_min() -> f64 {
    0.45
}
fn default_contradiction_max() -> f64 {
    0.80
}

impl Default for DreamConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_window_secs: default_idle(),
            max_clusters_per_run: default_max_clusters(),
            min_cold_pages: default_min_cold(),
            episode_compact_after_days: default_compact_days(),
            contradiction_band_min: default_contradiction_min(),
            contradiction_band_max: default_contradiction_max(),
            auto_git_commit: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_remote")]
    pub remote: String,
    #[serde(default = "default_branch")]
    pub branch: String,
}

fn default_remote() -> String {
    "origin".into()
}
fn default_branch() -> String {
    "main".into()
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            remote: default_remote(),
            branch: default_branch(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetrievalConfig {
    #[serde(default = "default_rrf_c")]
    pub rrf_constant: f64,
    #[serde(default = "default_vector_weight")]
    pub vector_weight: f64,
    #[serde(default = "default_ft_weight")]
    pub fulltext_weight: f64,
    #[serde(default = "default_authority")]
    pub authority_boost: f64,
}

fn default_rrf_c() -> f64 {
    60.0
}
fn default_vector_weight() -> f64 {
    0.7
}
fn default_ft_weight() -> f64 {
    0.3
}
fn default_authority() -> f64 {
    1.15
}

impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            rrf_constant: default_rrf_c(),
            vector_weight: default_vector_weight(),
            fulltext_weight: default_ft_weight(),
            authority_boost: default_authority(),
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let mut cfg = if let Some(p) = path {
            let text = std::fs::read_to_string(p)?;
            toml::from_str(&text)?
        } else if Path::new("hippo.toml").exists() {
            let text = std::fs::read_to_string("hippo.toml")?;
            toml::from_str(&text)?
        } else {
            Config::default()
        };
        cfg.apply_env();
        Ok(cfg)
    }

    pub fn apply_env(&mut self) {
        if let Ok(v) = std::env::var("HIPPO_VAULT") {
            self.vault.path = PathBuf::from(v);
        }
        if let Ok(v) = std::env::var("HIPPO_BIND") {
            self.server.bind = v;
        }
        if let Ok(v) = std::env::var("HIPPO_AUTH_TOKEN") {
            self.server.auth_token = Some(v);
        }
        if let Ok(v) = std::env::var("HIPPO_LLM_BASE_URL") {
            self.llm.base_url = Some(v);
        }
        if let Ok(v) = std::env::var("HIPPO_LLM_API_KEY") {
            self.llm.api_key = Some(v);
        }
        if let Ok(v) = std::env::var("OPENAI_API_KEY") {
            if self.llm.api_key.is_none() {
                self.llm.api_key = Some(v);
            }
            if self.llm.base_url.is_none() {
                self.llm.base_url = Some("https://api.openai.com/v1".into());
            }
        }
        if let Ok(v) = std::env::var("HIPPO_CHAT_MODEL") {
            self.llm.chat_model = v;
        }
        if let Ok(v) = std::env::var("HIPPO_EMBED_MODEL") {
            self.llm.embed_model = v;
        }
        if let Ok(v) = std::env::var("ANTHROPIC_API_KEY") {
            self.llm.anthropic_api_key = Some(v);
            if self.llm.anthropic_base_url.is_none() {
                self.llm.anthropic_base_url = Some("https://api.anthropic.com".into());
            }
        }
        if let Ok(v) = std::env::var("HIPPO_DREAM_ENABLED") {
            self.dream.enabled = matches!(v.as_str(), "1" | "true" | "TRUE" | "yes");
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.vault.path.as_os_str().is_empty() {
            return Err(Error::Config("vault.path must be set".into()));
        }
        if self.dream.contradiction_band_min >= self.dream.contradiction_band_max {
            return Err(Error::Config(
                "dream.contradiction_band_min must be < contradiction_band_max".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_loads() {
        let c = Config::default();
        assert!(c.validate().is_ok());
        assert_eq!(c.server.bind, "127.0.0.1:8765");
    }
}
