use crate::git::GitSync;
use crate::schema::bootstrap_schema;
use crate::value::map_err;
use memory_core::{Config, Error, Result};
use parking_lot::Mutex;
use relate::{Database, MarkdownBodyProperties, OpenMode, OpenOptions, SnapshotCodecKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const RELATE_YAML: &str = include_str!("templates/relate.yaml");
const ONTOLOGY_YAML: &str = include_str!("templates/ontology.yaml");
const GITIGNORE: &str = "\
.relate/
.relate.lock
.relate.writer
*.auth-token
Chunk/
";

pub struct Vault {
    pub path: PathBuf,
    db: Database,
    embed_dims: usize,
}

impl Vault {
    pub fn open(cfg: &Config) -> Result<Self> {
        let path = cfg.vault.path.clone();
        if !path.exists() {
            tracing::debug!(path = %path.display(), "vault open failed: missing");
            return Err(Error::NotFound(format!(
                "vault does not exist at {}; run `hippo init`",
                path.display()
            )));
        }
        let bodies = MarkdownBodyProperties::parse(&cfg.vault.markdown_body_properties)
            .map_err(|e| Error::Store(e.to_string()))?;
        let opts = OpenOptions {
            snapshot_codec: Some(SnapshotCodecKind::Markdown),
            markdown_body_properties: Some(bodies),
            mode: OpenMode::Writable,
            ..OpenOptions::default()
        };
        let path_str = path
            .to_str()
            .ok_or_else(|| Error::Store("vault path is not UTF-8".into()))?;
        let db = match Database::open_with(path_str, opts) {
            Ok(db) => db,
            Err(e) => {
                tracing::debug!(path = %path.display(), error = %e, "vault open failed");
                return Err(map_err(e));
            }
        };
        let mut conn = match db.connect() {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!(path = %path.display(), error = %e, "vault open failed");
                return Err(map_err(e));
            }
        };
        if let Err(e) = bootstrap_schema(&mut conn, cfg.llm.embed_dimensions) {
            tracing::debug!(path = %path.display(), error = %e, "vault open failed");
            return Err(e);
        }
        drop(conn);
        let vault = Self {
            path,
            db,
            embed_dims: cfg.llm.embed_dimensions,
        };
        if let Err(e) = crate::mutate::migrate(&vault) {
            tracing::debug!(path = %vault.path.display(), error = %e, "vault migration failed");
            return Err(e);
        }
        tracing::debug!(path = %vault.path.display(), "vault open ok");
        Ok(vault)
    }

    pub fn connect(&self) -> Result<relate::Connection> {
        self.db.connect().map_err(map_err)
    }

    pub fn checkpoint(&self) -> Result<()> {
        self.db.checkpoint().map_err(map_err)?;
        Ok(())
    }

    pub fn embed_dims(&self) -> usize {
        self.embed_dims
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Initialize a new Markdown vault directory with relate.yaml, ontology.yaml, .gitignore.
pub fn init_vault(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    write_if_missing(path.join("relate.yaml"), RELATE_YAML)?;
    write_if_missing(path.join("ontology.yaml"), ONTOLOGY_YAML)?;
    write_if_missing(path.join(".gitignore"), GITIGNORE)?;

    // First writable open creates .relate/ and installs schema from ontology.
    let cfg = Config {
        vault: memory_core::VaultConfig {
            path: path.to_path_buf(),
            ..Default::default()
        },
        ..Default::default()
    };
    let vault = Vault::open(&cfg)?;
    vault.checkpoint()?;
    drop(vault);
    Ok(())
}

fn write_if_missing(path: PathBuf, contents: &str) -> Result<()> {
    if !path.exists() {
        std::fs::write(path, contents)?;
    }
    Ok(())
}

/// Single-writer coordinator: holds the open vault, supports close→git sync→reopen.
pub struct VaultCoordinator {
    cfg: Config,
    inner: Mutex<Option<Arc<Vault>>>,
}

impl VaultCoordinator {
    pub fn open(cfg: Config) -> Result<Self> {
        cfg.validate()?;
        let vault = Arc::new(Vault::open(&cfg)?);
        Ok(Self {
            cfg,
            inner: Mutex::new(Some(vault)),
        })
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn with_vault<T>(&self, f: impl FnOnce(&Vault) -> Result<T>) -> Result<T> {
        let guard = self.inner.lock();
        let vault = guard.as_ref().ok_or(Error::Locked)?;
        f(vault)
    }

    pub fn checkpoint(&self) -> Result<()> {
        self.with_vault(|v| v.checkpoint())
    }

    /// checkpoint → drop Database → git sync → reopen → (caller backfills embeddings).
    pub fn sync(&self, commit_message: Option<&str>) -> Result<()> {
        {
            let mut guard = self.inner.lock();
            if let Some(v) = guard.as_ref() {
                v.checkpoint()?;
            }
            *guard = None;
        }
        GitSync::sync(&self.cfg, &self.cfg.vault.path, commit_message)?;
        let vault = Arc::new(Vault::open(&self.cfg)?);
        *self.inner.lock() = Some(vault);
        Ok(())
    }
}
