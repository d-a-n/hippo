use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("config: {0}")]
    Config(String),

    #[error("store: {0}")]
    Store(String),

    #[error("locked: vault is locked by another process or still open during sync")]
    Locked,

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("not_owner: {0}")]
    NotOwner(String),

    #[error("validation: {0}")]
    Validation(String),

    #[error("llm: {0}")]
    Llm(String),

    #[error("dream: {0}")]
    Dream(String),

    #[error("git: {0}")]
    Git(String),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    #[error("json: {0}")]
    Json(#[from] serde_json::Error),

    #[error("toml: {0}")]
    Toml(#[from] toml::de::Error),

    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn retryable(&self) -> bool {
        matches!(self, Error::Locked | Error::Conflict(_))
    }

    /// Stable code for REST and MCP clients.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "not_found",
            Self::Conflict(_) => "conflict",
            Self::Forbidden(_) => "forbidden",
            Self::NotOwner(_) => "not_owner",
            Self::Validation(_) | Self::Json(_) | Self::Config(_) | Self::Toml(_) => "validation",
            Self::Locked => "locked",
            Self::Llm(_) => "llm",
            _ => "error",
        }
    }
}
