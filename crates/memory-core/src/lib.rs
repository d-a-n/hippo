//! Domain types, configuration, slug helpers, and prompt-injection fencing.

pub mod config;
pub mod error;
pub mod fence;
pub mod slug;
pub mod types;

pub use config::{Config, DreamConfig, LlmConfig, ServerConfig, VaultConfig};
pub use error::{Error, Result};
pub use fence::{fence_untrusted, UntrustedBlock};
pub use slug::{sanitize_slug, slugify};
pub use types::*;
