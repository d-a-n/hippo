use memory_core::{Config, Error, Result};
use std::path::Path;
use std::process::Command;

pub struct GitSync;

impl GitSync {
    pub fn commit_all(vault: &Path, message: &str) -> Result<()> {
        run(vault, &["add", "-A"])?;
        let status = Command::new("git")
            .current_dir(vault)
            .args(["status", "--porcelain"])
            .output()
            .map_err(|e| Error::Git(e.to_string()))?;
        if status.stdout.is_empty() {
            return Ok(());
        }
        run(vault, &["commit", "-m", message])?;
        Ok(())
    }

    pub fn pull_push(cfg: &Config, vault: &Path) -> Result<()> {
        if !cfg.git.enabled {
            return Ok(());
        }
        run(
            vault,
            &["pull", "--rebase", &cfg.git.remote, &cfg.git.branch],
        )?;
        run(vault, &["push", &cfg.git.remote, &cfg.git.branch])?;
        Ok(())
    }

    pub fn sync(cfg: &Config, vault: &Path, commit_message: Option<&str>) -> Result<()> {
        if let Some(msg) = commit_message {
            Self::commit_all(vault, msg)?;
        }
        Self::pull_push(cfg, vault)
    }
}

fn run(cwd: &Path, args: &[&str]) -> Result<()> {
    let cmd = args.first().copied().unwrap_or("");
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .map_err(|e| Error::Git(e.to_string()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let summary: String = stderr.chars().take(200).collect();
        tracing::debug!(%cmd, error = %summary, "git failed");
        return Err(Error::Git(format!(
            "git {} failed: {}",
            args.join(" "),
            stderr
        )));
    }
    tracing::debug!(%cmd, "git ok");
    Ok(())
}
