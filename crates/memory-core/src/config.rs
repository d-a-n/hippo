use crate::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Top-level Hippo configuration (`~/.hippo/hippo.toml` by default, plus `HIPPO_*` env overrides).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Config {
    /// Markdown vault settings.
    #[serde(default)]
    pub vault: VaultConfig,
    /// HTTP daemon bind address, auth, and MCP.
    #[serde(default)]
    pub server: ServerConfig,
    /// Chat and embedding providers.
    #[serde(default)]
    pub llm: LlmConfig,
    /// Background consolidation / dreaming.
    #[serde(default)]
    pub dream: DreamConfig,
    /// Optional git sync for the vault.
    #[serde(default)]
    pub git: GitConfig,
    /// Hybrid retrieval weights.
    #[serde(default)]
    pub retrieval: RetrievalConfig,
    /// Verbose logging to `~/.hippo/logs` (daily rotation, 7-day retention).
    #[serde(default)]
    pub log: LogConfig,
}

/// Vault location and which frontmatter fields map to markdown body sections.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VaultConfig {
    /// Path to the Markdown vault directory.
    /// Defaults to `~/.hippo/vault`. `hippo serve` creates it when missing.
    pub path: PathBuf,
    /// Comma-separated property names written as markdown body sections.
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
            path: PathBuf::from("~/.hippo/vault"),
            markdown_body_properties: default_body_props(),
        }
    }
}

/// REST + MCP daemon settings.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ServerConfig {
    /// Bind address, e.g. `127.0.0.1:8765`.
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Optional bearer token; when set, all routes except `/healthz` require `Authorization: Bearer …`.
    #[serde(default)]
    pub auth_token: Option<String>,
    /// Enable the Streamable HTTP MCP endpoint at `/mcp`.
    #[serde(default = "default_true")]
    pub mcp_enabled: bool,
    /// Max characters for session-start briefs.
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

/// LLM and embedding configuration (OpenAI-compatible HTTP, optional Anthropic chat).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LlmConfig {
    /// OpenAI-compatible base URL, e.g. `https://api.openai.com/v1`.
    #[serde(default)]
    pub base_url: Option<String>,
    /// API key for the OpenAI-compatible endpoint.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Chat model id.
    #[serde(default = "default_chat_model")]
    pub chat_model: String,
    /// Embedding model id.
    #[serde(default = "default_embed_model")]
    pub embed_model: String,
    /// Embedding vector dimensions.
    #[serde(default = "default_embed_dims")]
    pub embed_dimensions: usize,
    /// Optional Anthropic API key; when set with anthropic_base_url, chat uses Anthropic Messages API.
    #[serde(default)]
    pub anthropic_api_key: Option<String>,
    /// Anthropic API base URL.
    #[serde(default)]
    pub anthropic_base_url: Option<String>,
    /// Anthropic chat model id.
    #[serde(default = "default_anthropic_model")]
    pub anthropic_model: String,
    /// HTTP timeout for LLM calls in seconds.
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

/// Non-destructive dreaming / consolidation.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DreamConfig {
    /// Enable background dreaming when the daemon is idle.
    #[serde(default)]
    pub enabled: bool,
    /// Seconds of inactivity before a dream pass may start.
    #[serde(default = "default_idle")]
    pub idle_window_secs: u64,
    /// Max clusters considered per dream run.
    #[serde(default = "default_max_clusters")]
    pub max_clusters_per_run: usize,
    /// Minimum cold pages before consolidation.
    #[serde(default = "default_min_cold")]
    pub min_cold_pages: usize,
    /// Compact episode bodies older than this many days.
    #[serde(default = "default_compact_days")]
    pub episode_compact_after_days: u64,
    /// Lower bound of the contradiction similarity band.
    #[serde(default = "default_contradiction_min")]
    pub contradiction_band_min: f64,
    /// Upper bound of the contradiction similarity band.
    #[serde(default = "default_contradiction_max")]
    pub contradiction_band_max: f64,
    /// Commit the vault after a successful dream when git is enabled.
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

/// Optional git remote sync for the vault.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GitConfig {
    /// Enable git checkpoint / push on sync.
    #[serde(default)]
    pub enabled: bool,
    /// Remote name.
    #[serde(default = "default_remote")]
    pub remote: String,
    /// Branch name.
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

/// Hybrid retrieval fusion weights.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RetrievalConfig {
    /// Reciprocal-rank fusion constant.
    #[serde(default = "default_rrf_c")]
    pub rrf_constant: f64,
    /// Weight for the vector channel.
    #[serde(default = "default_vector_weight")]
    pub vector_weight: f64,
    /// Weight for the full-text channel.
    #[serde(default = "default_ft_weight")]
    pub fulltext_weight: f64,
    /// Multiplier applied to pinned / authoritative memories.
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

/// Verbose debug logging.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct LogConfig {
    /// When true, write debug logs to `~/.hippo/logs` (daily files, keep 7 days)
    /// and raise the default filter from `info` to `debug`. Override with `HIPPO_VERBOSE`.
    /// `RUST_LOG`, when set, still controls the filter.
    #[serde(default)]
    pub verbose: bool,
}

/// Parse a truthy/falsy env override. Returns `None` for unrecognized values.
pub fn parse_bool_env(raw: &str) -> Option<bool> {
    match raw {
        "1" | "true" | "TRUE" | "yes" => Some(true),
        "0" | "false" | "FALSE" | "no" => Some(false),
        _ => None,
    }
}

impl Config {
    /// Load configuration.
    ///
    /// An explicit `path` (`--config` / `HIPPO_CONFIG`) is required to exist.
    /// With no path, `~/.hippo/hippo.toml` is used when that file exists; otherwise
    /// built-in defaults apply.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let fallback = default_config_path().filter(|p| p.is_file());
        Self::load_with(path, fallback.as_deref())
    }

    fn load_with(path: Option<&Path>, fallback: Option<&Path>) -> Result<Self> {
        let mut cfg = if let Some(p) = path {
            let text = std::fs::read_to_string(p)?;
            toml::from_str(&text)?
        } else if let Some(p) = fallback {
            let text = std::fs::read_to_string(p)?;
            toml::from_str(&text)?
        } else {
            Config::default()
        };
        cfg.apply_env();
        cfg.expand_paths();
        Ok(cfg)
    }

    pub fn expand_paths(&mut self) {
        self.vault.path = expand_home(&self.vault.path);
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
            if let Some(b) = parse_bool_env(&v) {
                self.dream.enabled = b;
            }
        }
        if let Ok(v) = std::env::var("HIPPO_VERBOSE") {
            if let Some(b) = parse_bool_env(&v) {
                self.log.verbose = b;
            }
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

/// Default config file: `~/.hippo/hippo.toml`, beside the default vault.
///
/// `None` when no home directory is known (`HOME` / `USERPROFILE` unset).
pub fn default_config_path() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".hippo").join("hippo.toml"))
}

/// Default verbose log directory: `~/.hippo/logs`.
///
/// `None` when no home directory is known (`HOME` / `USERPROFILE` unset).
pub fn default_logs_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".hippo").join("logs"))
}

fn home_dir() -> Option<PathBuf> {
    ["HOME", "USERPROFILE"].into_iter().find_map(|key| {
        let value = std::env::var_os(key)?;
        if value.is_empty() {
            None
        } else {
            Some(PathBuf::from(value))
        }
    })
}

fn expand_home(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~" {
        return home_dir().unwrap_or_else(|| path.to_path_buf());
    }
    let Some(rest) = text.strip_prefix("~/") else {
        return path.to_path_buf();
    };
    match home_dir() {
        Some(home) => home.join(rest),
        None => path.to_path_buf(),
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
        assert_eq!(c.vault.path, PathBuf::from("~/.hippo/vault"));
    }

    #[test]
    fn default_config_path_is_beside_the_vault() {
        let Some(home) = home_dir() else {
            return;
        };
        assert_eq!(
            default_config_path(),
            Some(home.join(".hippo").join("hippo.toml"))
        );
        assert_eq!(default_logs_dir(), Some(home.join(".hippo").join("logs")));
    }

    #[test]
    fn load_uses_fallback_file_and_ignores_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("hippo.toml");
        std::fs::write(&cfg_path, "[server]\nsession_brief_max_chars = 4321\n").unwrap();
        let cfg = Config::load_with(None, Some(&cfg_path)).unwrap();
        assert_eq!(cfg.server.session_brief_max_chars, 4321);

        let missing = dir.path().join("absent.toml");
        let cfg = Config::load_with(None, None).unwrap();
        assert_eq!(cfg.server.session_brief_max_chars, default_brief_chars());
        assert!(Config::load_with(Some(&missing), None).is_err());
    }

    #[test]
    fn tilde_vault_path_expands_to_home() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("hippo.toml");
        std::fs::write(&cfg_path, "[vault]\npath = \"~/hippo-test-vault\"\n").unwrap();
        let cfg = Config::load(Some(&cfg_path)).unwrap();
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
            .expect("HOME or USERPROFILE");
        assert_eq!(cfg.vault.path, PathBuf::from(home).join("hippo-test-vault"));
    }

    #[test]
    fn log_verbose_defaults_off() {
        assert!(!Config::default().log.verbose);
    }

    #[test]
    fn log_verbose_loads_from_toml() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("hippo.toml");
        std::fs::write(&cfg_path, "[log]\nverbose = true\n").unwrap();
        let cfg = Config::load_with(None, Some(&cfg_path)).unwrap();
        assert!(cfg.log.verbose);
    }

    #[test]
    fn parse_bool_env_truthy_and_falsy() {
        assert_eq!(parse_bool_env("1"), Some(true));
        assert_eq!(parse_bool_env("true"), Some(true));
        assert_eq!(parse_bool_env("TRUE"), Some(true));
        assert_eq!(parse_bool_env("yes"), Some(true));
        assert_eq!(parse_bool_env("0"), Some(false));
        assert_eq!(parse_bool_env("false"), Some(false));
        assert_eq!(parse_bool_env("FALSE"), Some(false));
        assert_eq!(parse_bool_env("no"), Some(false));
        assert_eq!(parse_bool_env("maybe"), None);
        assert_eq!(parse_bool_env(""), None);
    }
}
