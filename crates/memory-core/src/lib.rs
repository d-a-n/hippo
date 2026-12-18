//! Domain types, configuration, slug helpers, and prompt-injection fencing.

pub mod access;
pub mod config;
pub mod error;
pub mod fence;
pub mod identity;
pub mod redact;
pub mod slug;
pub mod transcript;
pub mod types;

pub use access::{
    constant_time_eq, inherit_trust, note_visible, token_hash, token_hash_eq, Access, Capability,
};
pub use config::{
    bind_is_loopback, default_config_path, default_logs_dir, host_allowed, parse_bool_env, Config,
    DreamConfig, LlmConfig, LogConfig, RedactionConfig, RetrievalConfig, ServerConfig, TokenConfig,
    VaultConfig,
};
pub use error::{Error, Result};
pub use fence::{fence_untrusted, UntrustedBlock};
pub use identity::{
    archived_key, code_scope_from_remote, content_hash, cypher_node_label, label_snake,
    legacy_scope, normalize_scope, open_key, parse_public_id, public_id, resolve_scope, scope_key,
    scope_matches, scope_public_id, NodeRef, PublicId, DEFAULT_SCOPE,
};
pub use redact::{redact, redact_owned};
pub use slug::{sanitize_slug, slugify};
pub use transcript::{
    apply_segments, parse_transcript, render_transcript, SegmentStats, StoredSegment,
};
pub use types::*;
