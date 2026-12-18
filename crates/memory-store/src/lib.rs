//! RelateDB Markdown vault lifecycle and Cypher repository.

mod feed;
mod git;
mod lifecycle;
mod mutate;
mod repository;
mod schema;
mod value;
mod vault;

pub use git::GitSync;
pub use repository::MemoryRepository;
pub use vault::{init_vault, Vault, VaultCoordinator};
