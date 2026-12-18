//! `hippo` command-line interface.

mod log;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use memory_core::{
    Config, DreamRequest, EpisodeInput, EpisodeSource, ExportedNote, ImportDocument, ImportReport,
    SegmentInput,
};
use memory_eval::{default_baseline_path, default_cases_path, run_offline};
use memory_llm::LlmClient;
use memory_server::AppState;
use memory_store::{init_vault, MemoryRepository, Vault, VaultCoordinator};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Parser)]
#[command(
    name = "hippo",
    version,
    about = "Hippo — long-term agent memory on RelateDB"
)]
pub(crate) struct Cli {
    /// Config file (default: ~/.hippo/hippo.toml, beside the vault)
    #[arg(long, global = true, env = "HIPPO_CONFIG")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Commands,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    /// Create a new Markdown vault at <path>
    Init { path: PathBuf },
    /// Run the REST + MCP daemon (default vault: ~/.hippo/vault, created if missing)
    Serve {
        #[arg(long)]
        vault: Option<PathBuf>,
        #[arg(long)]
        bind: Option<String>,
    },
    /// Forward stdio JSON-RPC to the server's POST /mcp endpoint
    McpBridge {
        /// Base URL of the hippo daemon (empty → http://127.0.0.1:8765)
        #[arg(long, default_value = "http://127.0.0.1:8765")]
        url: String,
        /// Print setup instructions instead of bridging
        #[arg(long)]
        instructions: bool,
    },
    /// Coding-agent session hooks (plugin launcher entry: `hippo hook run`)
    Hook {
        #[command(subcommand)]
        hook: HookCmd,
    },
    /// Run a dream / consolidation pass
    Dream {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        max_clusters: Option<usize>,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Checkpoint + git sync
    Sync {
        #[arg(long)]
        vault: Option<PathBuf>,
        #[arg(long)]
        message: Option<String>,
    },
    /// Manage coding-agent plugin wiring (user-wide)
    AgentPlugins {
        #[command(subcommand)]
        cmd: AgentPluginsCmd,
    },
    /// Print vault / LLM status
    Status {
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Quick health checks (vault files, config, LLM)
    Doctor {
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Offline eval / regression gate
    Eval {
        #[arg(long)]
        cases: Option<PathBuf>,
        #[arg(long)]
        compare: Option<PathBuf>,
        #[arg(long)]
        vault_template: Option<PathBuf>,
        /// Reserved: hit a live server (not yet implemented; runs offline)
        #[arg(long)]
        live: bool,
    },
    /// Pull a remote change feed into this vault
    Replicate {
        /// Remote Hippo base URL
        #[arg(long)]
        from: String,
        /// Comma-separated scope globs
        #[arg(long, default_value = "*")]
        scopes: String,
        /// Bearer token for the remote
        #[arg(long)]
        token: Option<String>,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Export notes as NDJSON
    Export {
        #[arg(long, default_value = "0")]
        since: u64,
        #[arg(long, default_value = "*")]
        scopes: String,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Import Hippo notes or a document batch from another project
    Import {
        #[command(subcommand)]
        cmd: ImportCmd,
    },
    /// Create a hashed capability token
    Token {
        #[command(subcommand)]
        cmd: TokenCmd,
    },
    /// Delete a note and leave a body-less tombstone. Git history is left intact.
    Purge {
        /// Public id `hippo://<scope>/<label>/<slug>`
        id: String,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Rebuild derived chunk notes from episode segments
    Reindex {
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Report missing provenance and contradictions in one scope
    Lint {
        scope: String,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Copy the vault after a checkpoint
    Backup {
        dest: PathBuf,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Copy a backup over the vault path
    Restore {
        src: PathBuf,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Validate the config file
    Check,
    /// Archive one person into another
    Merge {
        from: String,
        into: String,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum TokenCmd {
    /// Print a new bearer secret and the `[[server.tokens]]` block that stores its hash
    Create {
        /// Name written to the audit log
        #[arg(long)]
        name: String,
        /// Comma-separated capabilities: read, ingest, record, feedback, curate, admin
        #[arg(long, default_value = "read,ingest")]
        caps: String,
        /// Scope globs this token may read
        #[arg(long, default_value = "*")]
        read_scopes: String,
        /// Scope globs this token may write
        #[arg(long, default_value = "")]
        write_scopes: String,
        /// Highest sensitivity this token may read
        #[arg(long, default_value = "restricted")]
        max_sensitivity: String,
        /// Append the snippet to the config file
        #[arg(long)]
        write: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ImportCmd {
    /// Import an NDJSON file of exported Hippo notes
    Notes {
        path: PathBuf,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Import an NDJSON file of documents already mapped onto Hippo labels
    Documents {
        path: PathBuf,
        /// Provenance string stored on each note
        #[arg(long)]
        source: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum HookCmd {
    /// Plugin lifecycle entry (reads event JSON on stdin; talks to daemon over HTTP)
    Run {
        #[arg(long)]
        event: String,
        #[arg(long)]
        agent: Option<String>,
        /// Hippo daemon base URL (empty → http://127.0.0.1:8765)
        #[arg(long, default_value = "http://127.0.0.1:8765")]
        url: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Emit a session brief for the given project (local vault)
    SessionStart {
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Check the hook token, the vault, and an optional transcript path
    Doctor {
        /// Transcript file the hook would read
        #[arg(long)]
        transcript: Option<PathBuf>,
    },
    /// Ingest an episode from JSON on stdin (or --body)
    SessionEnd {
        #[arg(long)]
        vault: Option<PathBuf>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum AgentPluginsCmd {
    /// Install Hippo into an agent's user-wide config
    Install {
        /// Agent id: claude-code | cursor | grok | codex | pi | omp | opencode | all
        name: String,
    },
    /// Remove Hippo from an agent's user-wide config
    Uninstall {
        /// Agent id: claude-code | cursor | grok | codex | pi | omp | opencode | all
        name: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let verbose = log::resolve_verbose(cli.config.as_deref());
    let _log_guard = log::init(verbose);

    tracing::debug!(cmd = %cmd_name(&cli.cmd), verbose, "hippo starting");

    match cli.cmd {
        Commands::Init { path } => {
            init_vault(&path).map_err(anyhow::Error::msg)?;
            println!("initialized vault at {}", path.display());
        }
        Commands::Serve { vault, bind } => {
            let cfg = load_config(cli.config.as_deref(), vault.as_deref())?;
            ensure_vault(&cfg.vault.path)?;
            let (cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
            let bind = bind.unwrap_or_else(|| cfg.server.bind.clone());
            tracing::debug!(
                %bind,
                vault = %cfg.vault.path.display(),
                chat = cfg.llm.chat_configured(),
                embed = cfg.llm.embed_configured(),
                dream = cfg.dream.enabled,
                mcp = cfg.server.mcp_enabled,
                git = cfg.git.enabled,
                "hippo serve"
            );
            memory_server::serve(state, &bind)
                .await
                .map_err(anyhow::Error::msg)?;
        }
        Commands::McpBridge { url, instructions } => {
            let url = normalize_base_url(&url);
            if instructions {
                print_mcp_instructions(&url);
            } else {
                mcp_bridge(&url).await?;
            }
        }
        Commands::Hook { hook } => match hook {
            HookCmd::Run {
                event,
                agent,
                url,
                project,
            } => {
                hook_run(&event, agent.as_deref(), &normalize_base_url(&url), project).await?;
            }
            HookCmd::SessionStart { project, vault } => {
                let (_cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
                let brief = state
                    .session_start(project)
                    .await
                    .map_err(anyhow::Error::msg)?;
                println!("{}", serde_json::to_string_pretty(&brief)?);
            }
            HookCmd::Doctor { transcript } => {
                hook_doctor(cli.config.as_deref(), transcript.as_deref())?;
            }
            HookCmd::SessionEnd {
                vault,
                project,
                body,
                idempotency_key,
            } => {
                let (_cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
                let body_text = match body {
                    Some(b) => b,
                    None => {
                        let mut buf = String::new();
                        io::stdin().read_to_string(&mut buf)?;
                        buf
                    }
                };
                let ep = EpisodeInput {
                    idempotency_key: idempotency_key
                        .unwrap_or_else(|| format!("cli-{}", uuid_like())),
                    source: EpisodeSource::CodingAgent,
                    body: body_text,
                    summary: None,
                    agent: Some("hippo-cli".into()),
                    channel: None,
                    thread_ts: None,
                    permalink: None,
                    author: None,
                    project,
                    mentions: vec![],
                    topics: vec![],
                    started_at: None,
                    ended_at: None,
                    extract_now: false,
                    external_id: None,
                    scope: None,
                    source_ref: None,
                    segments: vec![],
                    mode: Default::default(),
                    sensitivity: None,
                    audience: vec![],
                };
                let written = state.ingest_episode(ep).await.map_err(anyhow::Error::msg)?;
                println!(
                    "{}",
                    serde_json::to_string(&written).map_err(anyhow::Error::msg)?
                );
            }
        },
        Commands::Dream {
            dry_run,
            max_clusters,
            vault,
        } => {
            let (_cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
            let report = state
                .dream(DreamRequest {
                    dry_run,
                    max_clusters,
                })
                .await
                .map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::Sync { vault, message } => {
            let (_cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
            let out = state.sync(message).await.map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        Commands::AgentPlugins { cmd } => match cmd {
            AgentPluginsCmd::Install { name } => agent_plugins_install(&name)?,
            AgentPluginsCmd::Uninstall { name } => agent_plugins_uninstall(&name)?,
        },
        Commands::Status { vault } => {
            let (_cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
            let st = state.status().await.map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&st)?);
        }
        Commands::Doctor { vault } => {
            doctor(cli.config.as_deref(), vault.as_deref())?;
        }
        Commands::Export {
            since,
            scopes,
            vault,
        } => {
            let cfg = load_config(cli.config.as_deref(), vault.as_deref())?;
            ensure_vault(&cfg.vault.path)?;
            let vault = Vault::open(&cfg).map_err(anyhow::Error::msg)?;
            let notes =
                MemoryRepository::export_notes(&vault, since, &split_globs_vec(&scopes), 1000)
                    .map_err(anyhow::Error::msg)?;
            for note in notes {
                println!("{}", serde_json::to_string(&note)?);
            }
        }
        Commands::Import { cmd } => match cmd {
            ImportCmd::Notes {
                path,
                dry_run,
                vault,
            } => {
                let cfg = load_config(cli.config.as_deref(), vault.as_deref())?;
                ensure_vault(&cfg.vault.path)?;
                let vault = Vault::open(&cfg).map_err(anyhow::Error::msg)?;
                let text = std::fs::read_to_string(&path)?;
                let notes = parse_ndjson(&text)?;
                let report = MemoryRepository::import_notes(&vault, &notes, dry_run)
                    .map_err(anyhow::Error::msg)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            ImportCmd::Documents {
                path,
                source,
                dry_run,
                vault,
            } => {
                let cfg = load_config(cli.config.as_deref(), vault.as_deref())?;
                ensure_vault(&cfg.vault.path)?;
                let vault = Vault::open(&cfg).map_err(anyhow::Error::msg)?;
                let text = std::fs::read_to_string(&path)?;
                let documents = parse_document_ndjson(&text)?;
                let report = MemoryRepository::import_documents(
                    &vault,
                    &source,
                    &documents,
                    dry_run,
                    &cfg.redaction,
                    &cfg.server.replica,
                )
                .map_err(anyhow::Error::msg)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        },
        Commands::Replicate {
            from,
            scopes,
            token,
            vault,
        } => {
            let cfg = load_config(cli.config.as_deref(), vault.as_deref())?;
            ensure_vault(&cfg.vault.path)?;
            let vault = Vault::open(&cfg).map_err(anyhow::Error::msg)?;
            let report = replicate(&vault, &from, &scopes, token.as_deref()).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::Token { cmd } => match cmd {
            TokenCmd::Create {
                name,
                caps,
                read_scopes,
                write_scopes,
                max_sensitivity,
                write,
            } => {
                let secret = uuid_like();
                let hash = memory_core::token_hash(&secret);
                let cap_list = caps
                    .split(',')
                    .map(str::trim)
                    .filter(|cap| !cap.is_empty())
                    .map(|cap| format!("\"{cap}\""))
                    .collect::<Vec<_>>()
                    .join(", ");
                let reads = split_globs(&read_scopes);
                let writes = split_globs(&write_scopes);
                let snippet = format!(
                    "\n[[server.tokens]]\nname = \"{name}\"\nhash = \"{hash}\"\ncaps = [{cap_list}]\nread_scopes = [{reads}]\nwrite_scopes = [{writes}]\nmax_sensitivity = \"{max_sensitivity}\"\n"
                );
                println!("secret (shown once): {secret}");
                if name == "hooks" {
                    println!("save that secret to ~/.hippo/hook-token for hippo hook");
                }
                println!("config snippet:{snippet}");
                if write {
                    let path = cli
                        .config
                        .clone()
                        .or_else(memory_core::default_config_path)
                        .context("no config path")?;
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut file = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&path)?;
                    write!(file, "{snippet}")?;
                    println!("appended to {}", path.display());
                }
            }
        },
        Commands::Eval {
            cases,
            compare,
            vault_template,
            live,
        } => {
            if live {
                eprintln!("note: --live not implemented yet; running offline eval");
            }
            let cases_path = cases.unwrap_or_else(default_cases_path);
            let baseline = compare.unwrap_or_else(default_baseline_path);
            let report = run_offline(
                vault_template.as_deref(),
                &cases_path,
                Some(baseline.as_path()),
            )
            .map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if !report.passed {
                std::process::exit(1);
            }
        }
        Commands::Purge { id, vault } => {
            let vault = open_local(cli.config.as_deref(), vault.as_deref())?;
            MemoryRepository::purge(&vault, &id).map_err(anyhow::Error::msg)?;
            println!(
                "purged {id}. The vault git history still holds the previous text; rewriting that history is a manual git operation."
            );
        }
        Commands::Reindex { vault } => {
            let vault = open_local(cli.config.as_deref(), vault.as_deref())?;
            let n = MemoryRepository::reindex_chunks(&vault).map_err(anyhow::Error::msg)?;
            println!("rebuilt {n} chunk note(s)");
        }
        Commands::Lint { scope, vault } => {
            let vault = open_local(cli.config.as_deref(), vault.as_deref())?;
            let notes = MemoryRepository::lint(&vault, &scope).map_err(anyhow::Error::msg)?;
            if notes.is_empty() {
                println!("lint {scope}: clean");
            } else {
                for note in &notes {
                    println!("{note}");
                }
                std::process::exit(1);
            }
        }
        Commands::Backup { dest, vault } => {
            let cfg = load_config(cli.config.as_deref(), vault.as_deref())?;
            let vault = Vault::open(&cfg).map_err(anyhow::Error::msg)?;
            vault.checkpoint().map_err(anyhow::Error::msg)?;
            copy_tree(&cfg.vault.path, &dest)?;
            println!(
                "backed up {} to {}",
                cfg.vault.path.display(),
                dest.display()
            );
        }
        Commands::Restore { src, vault } => {
            let cfg = load_config(cli.config.as_deref(), vault.as_deref())?;
            copy_tree(&src, &cfg.vault.path)?;
            println!(
                "restored {} onto {}",
                src.display(),
                cfg.vault.path.display()
            );
        }
        Commands::Check => {
            let cfg = load_config(cli.config.as_deref(), None)?;
            println!(
                "config ok\nvault {}\nbind {}\nreplica {}",
                cfg.vault.path.display(),
                cfg.server.bind,
                if cfg.server.replica.is_empty() {
                    "(unset)"
                } else {
                    cfg.server.replica.as_str()
                }
            );
        }
        Commands::Merge { from, into, vault } => {
            let vault = open_local(cli.config.as_deref(), vault.as_deref())?;
            MemoryRepository::merge_people(&vault, &from, &into).map_err(anyhow::Error::msg)?;
            println!("merged {from} into {into}");
        }
    }
    Ok(())
}

fn open_local(config: Option<&Path>, vault: Option<&Path>) -> Result<Vault> {
    let cfg = load_config(config, vault)?;
    ensure_vault(&cfg.vault.path)?;
    Vault::open(&cfg).map_err(anyhow::Error::msg)
}

fn cmd_name(cmd: &Commands) -> &'static str {
    match cmd {
        Commands::Init { .. } => "init",
        Commands::Serve { .. } => "serve",
        Commands::McpBridge { .. } => "mcp-bridge",
        Commands::Hook { .. } => "hook",
        Commands::Dream { .. } => "dream",
        Commands::Sync { .. } => "sync",
        Commands::AgentPlugins { .. } => "agent-plugins",
        Commands::Status { .. } => "status",
        Commands::Doctor { .. } => "doctor",
        Commands::Eval { .. } => "eval",
        Commands::Token { .. } => "token",
        Commands::Replicate { .. } => "replicate",
        Commands::Export { .. } => "export",
        Commands::Import { .. } => "import",
        Commands::Purge { .. } => "purge",
        Commands::Reindex { .. } => "reindex",
        Commands::Lint { .. } => "lint",
        Commands::Backup { .. } => "backup",
        Commands::Restore { .. } => "restore",
        Commands::Check => "check",
        Commands::Merge { .. } => "merge",
    }
}

fn ensure_vault(path: &Path) -> Result<()> {
    if path.join("relate.yaml").is_file() && path.join("ontology.yaml").is_file() {
        return Ok(());
    }
    init_vault(path).map_err(anyhow::Error::msg)?;
    eprintln!("initialized vault at {}", path.display());
    Ok(())
}

fn load_config(path: Option<&std::path::Path>, vault: Option<&std::path::Path>) -> Result<Config> {
    let mut cfg = Config::load(path).map_err(anyhow::Error::msg)?;
    if let Some(v) = vault {
        cfg.vault.path = v.to_path_buf();
        cfg.expand_paths();
    }
    cfg.validate().map_err(anyhow::Error::msg)?;
    Ok(cfg)
}

fn build_state(
    config: Option<&std::path::Path>,
    vault: Option<&std::path::Path>,
) -> Result<(Config, AppState)> {
    let cfg = load_config(config, vault)?;
    let llm = LlmClient::from_config(&cfg.llm).map_err(anyhow::Error::msg)?;
    let coordinator = Arc::new(VaultCoordinator::open(cfg.clone()).map_err(anyhow::Error::msg)?);
    let mut state = AppState::new(coordinator, llm);
    let config_path = config
        .map(std::path::Path::to_path_buf)
        .or_else(memory_core::default_config_path)
        .filter(|path| path.is_file());
    state.set_config_path(config_path);
    Ok((cfg, state))
}

fn split_globs_vec(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_ndjson(text: &str) -> Result<Vec<ExportedNote>> {
    let mut notes = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        notes.push(serde_json::from_str(line)?);
    }
    Ok(notes)
}

fn parse_document_ndjson(text: &str) -> Result<Vec<ImportDocument>> {
    let mut documents = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        documents.push(serde_json::from_str(line)?);
    }
    Ok(documents)
}

async fn replicate(
    vault: &Vault,
    from: &str,
    scopes: &str,
    token: Option<&str>,
) -> Result<ImportReport> {
    let client = reqwest::Client::new();
    let mut since = MemoryRepository::replica_cursor(vault, from).map_err(anyhow::Error::msg)?;
    let mut total = ImportReport::default();
    loop {
        let url = format!(
            "{}/api/v1/export?since={since}&scopes={scopes}&limit=200",
            from.trim_end_matches('/')
        );
        let mut req = client.get(url);
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        let body: serde_json::Value = req.send().await?.error_for_status()?.json().await?;
        let notes: Vec<ExportedNote> = serde_json::from_value(body["notes"].clone())?;
        if notes.is_empty() {
            break;
        }
        let report =
            MemoryRepository::import_notes(vault, &notes, false).map_err(anyhow::Error::msg)?;
        total.created += report.created;
        total.skipped += report.skipped;
        total.closed += report.closed;
        total.deleted += report.deleted;
        since = notes.iter().map(|note| note.cursor).max().unwrap_or(since);
        MemoryRepository::set_replica_cursor(vault, from, since).map_err(anyhow::Error::msg)?;
        if notes.len() < 200 {
            break;
        }
    }
    Ok(total)
}

fn split_globs(raw: &str) -> String {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| format!("\"{part}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

fn doctor(config: Option<&std::path::Path>, vault: Option<&std::path::Path>) -> Result<()> {
    let mut ok = true;
    let config_file = config
        .map(Path::to_path_buf)
        .or_else(memory_core::default_config_path);
    match &config_file {
        Some(p) if p.is_file() => println!("config file: {}", p.display()),
        Some(p) if config.is_some() => println!("config file: {} (missing)", p.display()),
        Some(p) => println!("config file: {} (missing, using defaults)", p.display()),
        None => println!("config file: (no home directory, using defaults)"),
    }
    let cfg = match load_config(config, vault) {
        Ok(c) => {
            println!("config: ok");
            c
        }
        Err(e) => {
            println!("config: FAIL ({e})");
            return Ok(());
        }
    };
    let path = &cfg.vault.path;
    if path.join("relate.yaml").exists() && path.join("ontology.yaml").exists() {
        println!("vault files: ok ({})", path.display());
    } else {
        println!(
            "vault files: FAIL (missing relate.yaml/ontology.yaml under {})",
            path.display()
        );
        ok = false;
    }
    match VaultCoordinator::open(cfg.clone()) {
        Ok(c) => {
            let counts = c
                .with_vault(memory_store::MemoryRepository::node_counts)
                .map_err(anyhow::Error::msg)?;
            println!("vault open: ok ({counts:?})");
        }
        Err(e) => {
            println!("vault open: FAIL ({e})");
            ok = false;
        }
    }
    println!(
        "llm chat: {}",
        if cfg.llm.chat_configured() {
            "configured"
        } else {
            "not configured"
        }
    );
    println!(
        "llm embed: {}",
        if cfg.llm.embed_configured() {
            "configured"
        } else {
            "not configured"
        }
    );
    println!(
        "dream: {}",
        if cfg.dream.enabled {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!(
        "git sync: {}",
        if cfg.git.enabled {
            "enabled"
        } else {
            "disabled"
        }
    );
    if cfg.log.verbose {
        let dir = memory_core::default_logs_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "~/.hippo/logs".into());
        println!("verbose log: on ({dir})");
    } else {
        println!("verbose log: off");
    }
    for token in &cfg.server.tokens {
        for grant in token.read_scopes.iter().chain(token.write_scopes.iter()) {
            if grant == "code/*" || grant.starts_with("code/*/") && !grant.contains("**") {
                println!(
                    "token {}: WARN grant `{grant}` is one-segment-deep; coding scopes from git remotes need `code/**`",
                    token.name
                );
            }
        }
    }
    if !ok {
        bail!("doctor found problems");
    }
    println!("doctor: all checks passed");
    Ok(())
}

fn normalize_base_url(url: &str) -> String {
    let u = url.trim();
    if u.is_empty() {
        "http://127.0.0.1:8765".into()
    } else {
        u.trim_end_matches('/').to_string()
    }
}

fn mcp_snippet() -> String {
    r#"{
  "mcpServers": {
    "hippo": {
      "command": "hippo",
      "args": ["mcp-bridge", "--url", "http://127.0.0.1:8765"]
    }
  }
}
"#
    .into()
}

fn codex_mcp_snippet() -> String {
    r#"# User-wide Codex MCP (~/.codex/config.toml)

[mcp_servers.hippo]
command = "hippo"
args = ["mcp-bridge", "--url", "http://127.0.0.1:8765"]
"#
    .into()
}

fn print_mcp_instructions(url: &str) {
    println!(
        r#"hippo MCP bridge
================
1. Start the server:  hippo serve
2. Point your agent at this bridge, e.g. ~/.cursor/mcp.json:

{}

Or POST JSON-RPC directly to {}/mcp
(tools/list, tools/call — see memory_server::mcp::tools).
"#,
        mcp_snippet(),
        url.trim_end_matches('/')
    );
}

fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")
}

fn cursor_user_dir() -> Result<PathBuf> {
    Ok(home_dir()?.join(".cursor"))
}

fn opencode_user_dir() -> Result<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(xdg).join("opencode"));
    }
    Ok(home_dir()?.join(".config").join("opencode"))
}

fn hippo_mcp_server() -> serde_json::Value {
    serde_json::json!({
        "command": "hippo",
        "args": ["mcp-bridge", "--url", "http://127.0.0.1:8765"]
    })
}

fn hippo_opencode_mcp_server() -> serde_json::Value {
    serde_json::json!({
        "type": "local",
        "command": ["hippo", "mcp-bridge", "--url", "http://127.0.0.1:8765"]
    })
}

fn hippo_hook_entry(event: &str) -> serde_json::Value {
    serde_json::json!({
        "command": format!("hippo hook run --agent cursor --event {event}")
    })
}

/// Merge Hippo into a Cursor/Claude/Pi-style `{ "mcpServers": { … } }` file.
fn merge_mcp_servers_file(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut root = if path.exists() {
        let raw = std::fs::read_to_string(path)?;
        serde_json::from_str::<serde_json::Value>(&raw)
            .with_context(|| format!("parse {}", path.display()))?
    } else {
        serde_json::json!({ "mcpServers": {} })
    };
    let servers = root
        .as_object_mut()
        .context("config root must be an object")?
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    let map = servers
        .as_object_mut()
        .context("mcpServers must be an object")?;
    if map.contains_key("hippo") {
        eprintln!("skip {}: hippo MCP already present", path.display());
        return Ok(());
    }
    map.insert("hippo".into(), hippo_mcp_server());
    std::fs::write(path, serde_json::to_string_pretty(&root)? + "\n")?;
    println!("merged hippo into {}", path.display());
    Ok(())
}

/// Merge Hippo into ~/.config/opencode/opencode.json (`mcp.servers`).
fn merge_opencode_user_mcp(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut root = if path.exists() {
        let raw = std::fs::read_to_string(path)?;
        serde_json::from_str::<serde_json::Value>(&raw)
            .with_context(|| format!("parse {}", path.display()))?
    } else {
        serde_json::json!({
            "$schema": "https://opencode.ai/config.json",
            "mcp": { "servers": {} }
        })
    };
    let obj = root
        .as_object_mut()
        .context("opencode.json root must be an object")?;
    obj.entry("$schema")
        .or_insert_with(|| serde_json::json!("https://opencode.ai/config.json"));
    let mcp = obj
        .entry("mcp")
        .or_insert_with(|| serde_json::json!({ "servers": {} }));
    let servers = mcp
        .as_object_mut()
        .context("mcp must be an object")?
        .entry("servers")
        .or_insert_with(|| serde_json::json!({}));
    let map = servers
        .as_object_mut()
        .context("mcp.servers must be an object")?;
    if map.contains_key("hippo") {
        eprintln!("skip {}: hippo MCP already present", path.display());
        return Ok(());
    }
    map.insert("hippo".into(), hippo_opencode_mcp_server());
    std::fs::write(path, serde_json::to_string_pretty(&root)? + "\n")?;
    println!("merged hippo into {}", path.display());
    Ok(())
}

/// Merge Hippo session hooks into ~/.cursor/hooks.json without dropping others.
fn merge_cursor_user_hooks(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut root = if path.exists() {
        let raw = std::fs::read_to_string(path)?;
        serde_json::from_str::<serde_json::Value>(&raw)
            .with_context(|| format!("parse {}", path.display()))?
    } else {
        serde_json::json!({ "version": 1, "hooks": {} })
    };
    let hooks = root
        .as_object_mut()
        .context("hooks.json root must be an object")?
        .entry("hooks")
        .or_insert_with(|| serde_json::json!({}));
    let hooks_map = hooks.as_object_mut().context("hooks must be an object")?;

    let mut changed = false;
    for (key, event) in [
        ("sessionStart", "session-start"),
        ("sessionEnd", "session-end"),
    ] {
        let list = hooks_map
            .entry(key.to_string())
            .or_insert_with(|| serde_json::json!([]));
        let arr = list
            .as_array_mut()
            .with_context(|| format!("hooks.{key} must be an array"))?;
        let already = arr.iter().any(|entry| {
            entry
                .get("command")
                .and_then(|c| c.as_str())
                .is_some_and(|c| c.contains("hippo hook"))
        });
        if already {
            eprintln!("skip {}: hippo {key} hook already present", path.display());
            continue;
        }
        arr.push(hippo_hook_entry(event));
        changed = true;
    }
    if changed {
        if !root.as_object().is_some_and(|o| o.contains_key("version")) {
            root.as_object_mut()
                .unwrap()
                .insert("version".into(), serde_json::json!(1));
        }
        std::fs::write(path, serde_json::to_string_pretty(&root)? + "\n")?;
        println!("merged hippo hooks into {}", path.display());
    }
    Ok(())
}

fn copy_file(src: &std::path::Path, dst: &std::path::Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if dst.exists() {
        eprintln!("skip {}: already exists", dst.display());
        return Ok(());
    }
    std::fs::copy(src, dst)
        .with_context(|| format!("copy {} → {}", src.display(), dst.display()))?;
    println!("wrote {}", dst.display());
    Ok(())
}

fn copy_dir_files(src_dir: &std::path::Path, dst_dir: &std::path::Path) -> Result<()> {
    if !src_dir.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst_dir)?;
    for entry in std::fs::read_dir(src_dir)? {
        let entry = entry?;
        let src = entry.path();
        let dst = dst_dir.join(entry.file_name());
        if src.is_dir() {
            copy_dir_files(&src, &dst)?;
        } else {
            copy_file(&src, &dst)?;
        }
    }
    Ok(())
}

fn plugin_root(agent: &str) -> PathBuf {
    // Prefer checkout layout when running from the repo; else empty (snippets only).
    let candidates = [
        PathBuf::from(format!("plugins/{agent}")),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins")
            .join(agent),
    ];
    for c in candidates {
        if c.is_dir() {
            return c;
        }
    }
    PathBuf::from(format!("plugins/{agent}"))
}

fn pi_agent_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("PI_CODING_AGENT_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if let Ok(root) = std::env::var("PI_CONFIG_DIR") {
        return PathBuf::from(root).join("agent");
    }
    home.join(".pi").join("agent")
}

fn omp_agent_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("PI_CODING_AGENT_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".omp").join("agent")
}

const SUPPORTED_AGENTS: &[&str] = &["claude-code", "cursor", "codex", "pi", "omp", "opencode"];

fn normalize_agent_name(name: &str) -> Result<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "all" => Ok("all"),
        "claude-code" | "claude" => Ok("claude-code"),
        "cursor" | "grok" | "grok-code" | "grok-build" => Ok("cursor"),
        "codex" => Ok("codex"),
        "pi" => Ok("pi"),
        "omp" | "oh-my-pi" | "ohmypi" => Ok("omp"),
        "opencode" | "omi" => Ok("opencode"),
        other => bail!(
            "unknown agent '{other}' (try: {}|all)",
            SUPPORTED_AGENTS.join("|")
        ),
    }
}

fn agent_plugins_install(name: &str) -> Result<()> {
    let key = normalize_agent_name(name)?;
    if key == "all" {
        for agent in SUPPORTED_AGENTS {
            println!("=== install {agent} ===");
            agent_plugins_install(agent)?;
        }
        return Ok(());
    }
    match key {
        "claude-code" => {
            println!("# Hippo × Claude Code → ~/.claude.json");
            merge_mcp_servers_file(&home_dir()?.join(".claude.json"))?;
            println!("tip: claude plugin marketplace add d-a-n/hippo && claude plugin install hippo@hippo");
        }
        "cursor" => {
            println!("# Hippo × Cursor / Grok Build → ~/.cursor");
            let dir = cursor_user_dir()?;
            merge_mcp_servers_file(&dir.join("mcp.json"))?;
            merge_cursor_user_hooks(&dir.join("hooks.json"))?;
        }
        "codex" => {
            println!("# Hippo × Codex → ~/.codex/config.toml");
            let cfg = home_dir()?.join(".codex").join("config.toml");
            if cfg.exists() {
                let existing = std::fs::read_to_string(&cfg)?;
                if existing.contains("[mcp_servers.hippo]") {
                    eprintln!("skip {}: hippo MCP already present", cfg.display());
                } else {
                    let mut out = existing;
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push('\n');
                    out.push_str(&codex_mcp_snippet());
                    std::fs::write(&cfg, out)?;
                    println!("updated {}", cfg.display());
                }
            } else {
                if let Some(parent) = cfg.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&cfg, codex_mcp_snippet())?;
                println!("wrote {}", cfg.display());
            }
            println!(
                "tip: codex plugin marketplace add d-a-n/hippo && codex plugin add hippo@hippo"
            );
        }
        "pi" => {
            println!("# Hippo × Pi → ~/.pi/agent");
            let root = plugin_root("pi");
            let agent = pi_agent_dir();
            copy_file(
                &root.join("extensions/hippo.ts"),
                &agent.join("extensions/hippo.ts"),
            )?;
            merge_mcp_servers_file(&agent.join("mcp.json"))?;
            copy_dir_files(&root.join("skills"), &agent.join("skills"))?;
        }
        "omp" => {
            println!("# Hippo × OMP → ~/.omp/agent");
            let root = plugin_root("omp");
            let agent = omp_agent_dir();
            copy_file(
                &root.join("extensions/hippo.ts"),
                &agent.join("extensions/hippo.ts"),
            )?;
            merge_mcp_servers_file(&agent.join("mcp.json"))?;
            copy_dir_files(&root.join("skills"), &agent.join("skills"))?;
        }
        "opencode" => {
            println!("# Hippo × OpenCode → ~/.config/opencode");
            let dir = opencode_user_dir()?;
            merge_opencode_user_mcp(&dir.join("opencode.json"))?;
            let root = plugin_root("opencode");
            let plugin_dst = dir.join("plugins").join("hippo");
            if plugin_dst.exists() {
                eprintln!("skip {}: already exists", plugin_dst.display());
            } else if root.is_dir() {
                copy_dir_files(&root, &plugin_dst)?;
                println!("wrote {}", plugin_dst.display());
            } else {
                eprintln!(
                    "warning: plugin sources not found at {}; wrote MCP config only",
                    root.display()
                );
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn agent_plugins_uninstall(name: &str) -> Result<()> {
    let key = normalize_agent_name(name)?;
    if key == "all" {
        for agent in SUPPORTED_AGENTS {
            println!("=== uninstall {agent} ===");
            agent_plugins_uninstall(agent)?;
        }
        return Ok(());
    }
    match key {
        "claude-code" => {
            remove_mcp_servers_key(&home_dir()?.join(".claude.json"))?;
        }
        "cursor" => {
            let dir = cursor_user_dir()?;
            remove_mcp_servers_key(&dir.join("mcp.json"))?;
            remove_cursor_user_hooks(&dir.join("hooks.json"))?;
        }
        "codex" => {
            remove_codex_hippo_mcp(&home_dir()?.join(".codex").join("config.toml"))?;
        }
        "pi" => {
            let agent = pi_agent_dir();
            remove_path_if_exists(&agent.join("extensions/hippo.ts"))?;
            remove_mcp_servers_key(&agent.join("mcp.json"))?;
            remove_hippo_skills(&agent.join("skills"))?;
        }
        "omp" => {
            let agent = omp_agent_dir();
            remove_path_if_exists(&agent.join("extensions/hippo.ts"))?;
            remove_mcp_servers_key(&agent.join("mcp.json"))?;
            remove_hippo_skills(&agent.join("skills"))?;
        }
        "opencode" => {
            let dir = opencode_user_dir()?;
            remove_opencode_hippo_mcp(&dir.join("opencode.json"))?;
            remove_path_if_exists(&dir.join("plugins").join("hippo"))?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn remove_path_if_exists(path: &Path) -> Result<()> {
    if !path.exists() {
        eprintln!("skip {}: not present", path.display());
        return Ok(());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    println!("removed {}", path.display());
    Ok(())
}

fn remove_mcp_servers_key(path: &Path) -> Result<()> {
    if !path.exists() {
        eprintln!("skip {}: not present", path.display());
        return Ok(());
    }
    let mut root: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)
        .with_context(|| format!("parse {}", path.display()))?;
    let Some(map) = root.get_mut("mcpServers").and_then(|v| v.as_object_mut()) else {
        eprintln!("skip {}: no mcpServers", path.display());
        return Ok(());
    };
    if map.remove("hippo").is_none() {
        eprintln!("skip {}: hippo MCP not present", path.display());
        return Ok(());
    }
    std::fs::write(path, serde_json::to_string_pretty(&root)? + "\n")?;
    println!("removed hippo from {}", path.display());
    Ok(())
}

fn remove_cursor_user_hooks(path: &Path) -> Result<()> {
    if !path.exists() {
        eprintln!("skip {}: not present", path.display());
        return Ok(());
    }
    let mut root: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)
        .with_context(|| format!("parse {}", path.display()))?;
    let Some(hooks) = root.get_mut("hooks").and_then(|v| v.as_object_mut()) else {
        eprintln!("skip {}: no hooks", path.display());
        return Ok(());
    };
    let mut changed = false;
    for key in ["sessionStart", "sessionEnd"] {
        let Some(list) = hooks.get_mut(key).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        let before = list.len();
        list.retain(|entry| {
            !entry
                .get("command")
                .and_then(|c| c.as_str())
                .is_some_and(|c| c.contains("hippo hook"))
        });
        if list.len() != before {
            changed = true;
        }
        if list.is_empty() {
            hooks.remove(key);
        }
    }
    if !changed {
        eprintln!("skip {}: no hippo hooks", path.display());
        return Ok(());
    }
    std::fs::write(path, serde_json::to_string_pretty(&root)? + "\n")?;
    println!("removed hippo hooks from {}", path.display());
    Ok(())
}

fn remove_codex_hippo_mcp(path: &Path) -> Result<()> {
    if !path.exists() {
        eprintln!("skip {}: not present", path.display());
        return Ok(());
    }
    let existing = std::fs::read_to_string(path)?;
    if !existing.contains("[mcp_servers.hippo]") {
        eprintln!("skip {}: hippo MCP not present", path.display());
        return Ok(());
    }
    let mut out = String::new();
    let mut skipping = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed == "[mcp_servers.hippo]" {
            skipping = true;
            continue;
        }
        if skipping {
            if trimmed.starts_with('[') {
                skipping = false;
            } else {
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    std::fs::write(path, out)?;
    println!("removed hippo from {}", path.display());
    Ok(())
}

fn remove_opencode_hippo_mcp(path: &Path) -> Result<()> {
    if !path.exists() {
        eprintln!("skip {}: not present", path.display());
        return Ok(());
    }
    let mut root: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)
        .with_context(|| format!("parse {}", path.display()))?;
    let Some(map) = root
        .pointer_mut("/mcp/servers")
        .and_then(|v| v.as_object_mut())
    else {
        eprintln!("skip {}: no mcp.servers", path.display());
        return Ok(());
    };
    if map.remove("hippo").is_none() {
        eprintln!("skip {}: hippo MCP not present", path.display());
        return Ok(());
    }
    std::fs::write(path, serde_json::to_string_pretty(&root)? + "\n")?;
    println!("removed hippo from {}", path.display());
    Ok(())
}

fn remove_hippo_skills(skills_dir: &Path) -> Result<()> {
    for name in ["hippo-record", "hippo-retrieval", "status"] {
        let path = skills_dir.join(name);
        // Only remove status if it looks like ours (Hippo status skill).
        if name == "status" && path.is_dir() {
            let skill = path.join("SKILL.md");
            if skill.exists() {
                let body = std::fs::read_to_string(&skill).unwrap_or_default();
                if !body.to_ascii_lowercase().contains("hippo") {
                    continue;
                }
            }
        }
        remove_path_if_exists(&path)?;
    }
    Ok(())
}

/// Plugin hook runner: prefer soft failures so agents are never blocked.
async fn hook_run(
    event: &str,
    agent: Option<&str>,
    url: &str,
    project: Option<String>,
) -> Result<()> {
    let mut stdin_buf = String::new();
    let _ = io::stdin().read_to_string(&mut stdin_buf);
    let agent = agent.unwrap_or("unknown");
    let event = event.trim().to_ascii_lowercase().replace('_', "-");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()?;

    match event.as_str() {
        "session-start" => {
            let project = project.or_else(|| infer_project_from_payload(&stdin_buf));
            let endpoint = format!("{url}/api/v1/hooks/session-start");
            let body = serde_json::json!({ "project": project });
            match with_bearer(client.post(&endpoint).json(&body)).send().await {
                Ok(resp) if resp.status().is_success() => {
                    tracing::debug!(%event, %agent, status = 200u16, "hook request ok");
                    let brief: serde_json::Value =
                        resp.json().await.unwrap_or(serde_json::json!({}));
                    let text = format_brief_text(&brief);
                    if agent.contains("cursor") || agent.contains("grok") {
                        println!("{}", serde_json::json!({ "additional_context": text }));
                    } else {
                        println!(
                            "{}",
                            serde_json::json!({
                                "systemMessage": text,
                                "hookSpecificOutput": {
                                    "hookEventName": "SessionStart",
                                    "additionalContext": text
                                }
                            })
                        );
                    }
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    tracing::debug!(%event, %agent, status, "hook request failed");
                    eprintln!("hippo hook: session-start HTTP {status}");
                    println!("{{}}");
                }
                Err(e) => {
                    tracing::debug!(%event, %agent, error = %e, "hook request failed");
                    eprintln!("hippo hook: session-start failed ({e}) — is `hippo serve` running?");
                    let ep = hook_episode(agent, &stdin_buf, project.as_deref(), "session-start");
                    if let Err(err) = spool_episode(&ep) {
                        eprintln!("hippo hook: spool failed ({err})");
                    }
                    let msg = "hippo: daemon unreachable — start with `hippo serve`.";
                    if agent.contains("cursor") || agent.contains("grok") {
                        println!("{}", serde_json::json!({ "additional_context": msg }));
                    } else {
                        println!("{}", serde_json::json!({ "systemMessage": msg }));
                    }
                }
            }
        }
        "session-end" => {
            let project = project.or_else(|| infer_project_from_payload(&stdin_buf));
            let ep = hook_episode(agent, &stdin_buf, project.as_deref(), "session-end");
            let endpoint = format!("{url}/api/v1/hooks/session-end");
            match with_bearer(client.post(&endpoint).json(&ep)).send().await {
                Ok(resp) if resp.status().is_success() => {
                    tracing::debug!(%event, %agent, status = 200u16, "hook request ok");
                    let v: serde_json::Value = resp.json().await.unwrap_or(serde_json::json!({}));
                    println!("{v}");
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    tracing::debug!(%event, %agent, status, "hook request failed");
                    eprintln!("hippo hook: session-end HTTP {status}");
                    println!("{{}}");
                }
                Err(e) => {
                    tracing::debug!(%event, %agent, error = %e, "hook request failed");
                    eprintln!("hippo hook: session-end failed ({e})");
                    if let Err(err) = spool_episode(&ep) {
                        eprintln!("hippo hook: spool failed ({err})");
                    }
                    println!("{{}}");
                }
            }
        }
        _ => {
            tracing::debug!(%event, %agent, "hook ignored");
            println!("{{}}");
        }
    }
    Ok(())
}

fn infer_project_from_payload(raw: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    v.get("cwd")
        .or_else(|| v.pointer("/session/cwd"))
        .or_else(|| v.get("workspace_roots").and_then(|a| a.get(0)))
        .and_then(|c| c.as_str())
        .map(|p| {
            std::path::Path::new(p)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(p)
                .to_string()
        })
}

fn summarize_payload(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) {
        if let Some(s) = v
            .get("transcript")
            .or_else(|| v.get("message"))
            .or_else(|| v.get("prompt"))
            .and_then(|x| x.as_str())
        {
            return s.chars().take(8000).collect();
        }
        return v.to_string().chars().take(8000).collect();
    }
    raw.chars().take(8000).collect()
}

fn format_brief_text(brief: &serde_json::Value) -> String {
    let mut parts = vec!["# Hippo session brief".to_string()];
    for key in ["standards", "recent_decisions", "gotchas", "notes"] {
        if let Some(arr) = brief.get(key).and_then(|v| v.as_array()) {
            if arr.is_empty() {
                continue;
            }
            parts.push(format!("\n## {key}"));
            for item in arr.iter().take(8) {
                let title = item
                    .get("title")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("(item)");
                let body = item
                    .get("body")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(240)
                    .collect::<String>();
                if body.is_empty() {
                    parts.push(format!("- {title}"));
                } else {
                    parts.push(format!("- **{title}**: {body}"));
                }
            }
        }
    }
    if parts.len() == 1 {
        parts.push(
            "\n(No active standards/decisions/gotchas yet — use memory_record as you learn.)"
                .into(),
        );
    }
    parts.join("\n")
}

fn hook_episode(agent: &str, raw: &str, project: Option<&str>, event: &str) -> EpisodeInput {
    let cwd = payload_cwd(raw);
    let scope = cwd.as_deref().and_then(coding_scope);
    let (segments, transcript) = transcript_segments(raw);
    let summary = summarize_payload(raw);
    let body = if !transcript.is_empty() {
        String::new()
    } else if summary.is_empty() {
        raw.to_string()
    } else {
        summary
    };
    let summary = if transcript.starts_with("transcript truncated") {
        format!("{agent} {event}; {transcript}")
    } else {
        format!("{agent} {event}")
    };
    EpisodeInput {
        idempotency_key: session_key(agent, raw),
        source: EpisodeSource::CodingAgent,
        body,
        summary: Some(summary),
        agent: Some(agent.into()),
        channel: None,
        thread_ts: None,
        permalink: None,
        author: None,
        project: project.map(str::to_string),
        mentions: vec![],
        topics: vec![],
        started_at: None,
        ended_at: None,
        extract_now: false,
        external_id: None,
        scope,
        source_ref: None,
        segments,
        mode: Default::default(),
        sensitivity: None,
        audience: vec![],
    }
}

fn session_key(agent: &str, raw: &str) -> String {
    let value = serde_json::from_str::<serde_json::Value>(raw).unwrap_or(serde_json::json!({}));
    let id = value
        .get("session_id")
        .or_else(|| value.get("sessionId"))
        .or_else(|| value.get("conversation_id"))
        .and_then(|item| item.as_str());
    if let Some(id) = id {
        return format!("hook-{agent}-{id}");
    }
    let cwd = value
        .get("cwd")
        .and_then(|item| item.as_str())
        .unwrap_or(agent);
    format!(
        "hook-{agent}-{}",
        &memory_core::content_hash(&[cwd, agent])[..12]
    )
}

fn payload_cwd(raw: &str) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    value
        .get("cwd")
        .or_else(|| value.pointer("/session/cwd"))
        .or_else(|| value.get("workspace_roots").and_then(|items| items.get(0)))
        .and_then(|item| item.as_str())
        .map(str::to_string)
}

const SEGMENT_TEXT_CAP: usize = 8_000;
const EPISODE_TEXT_CAP: usize = 120_000;

fn transcript_segments(raw: &str) -> (Vec<SegmentInput>, String) {
    let value = serde_json::from_str::<serde_json::Value>(raw).unwrap_or(serde_json::json!({}));
    let path = value
        .get("transcript_path")
        .or_else(|| value.get("transcriptPath"))
        .and_then(|item| item.as_str());
    let Some(text) = path.and_then(|path| std::fs::read_to_string(path).ok()) else {
        return (Vec::new(), String::new());
    };
    let mut all = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let Ok(row) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let role = row
            .pointer("/message/role")
            .or_else(|| row.get("role"))
            .or_else(|| row.get("type"))
            .and_then(|item| item.as_str())
            .unwrap_or("note");
        let content = transcript_line_text(&row);
        if content.trim().is_empty() {
            continue;
        }
        let capped = cap_chars(&content, SEGMENT_TEXT_CAP);
        all.push(SegmentInput {
            segment_key: format!("{role}-{index}"),
            at: None,
            author: Some(role.to_string()),
            text: capped,
            op: Default::default(),
            sensitivity: None,
            audience: vec![],
        });
    }
    let (segments, dropped) = window_transcript_segments(all, EPISODE_TEXT_CAP);
    let marker = if dropped > 0 {
        format!("transcript truncated_segments={dropped}")
    } else {
        "transcript".into()
    };
    // Never fall back to the raw JSONL — that dumps tool outputs and secrets.
    (segments, marker)
}

/// Keep the first user prompt and the most recent turns that fit under `cap` chars.
fn window_transcript_segments(all: Vec<SegmentInput>, cap: usize) -> (Vec<SegmentInput>, usize) {
    let total: usize = all.iter().map(|s| s.text.len()).sum();
    if total <= cap || all.is_empty() {
        return (all, 0);
    }
    let first_user = all.iter().position(|s| {
        s.author
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("user") || a.eq_ignore_ascii_case("human"))
    });
    let mut kept_tail = Vec::new();
    let mut used = 0usize;
    for seg in all.iter().rev() {
        let next = used.saturating_add(seg.text.len());
        if next > cap {
            break;
        }
        used = next;
        kept_tail.push(seg.clone());
    }
    kept_tail.reverse();
    let mut kept = Vec::new();
    if let Some(idx) = first_user {
        let head = &all[idx];
        if !kept_tail.iter().any(|s| s.segment_key == head.segment_key) {
            let head_len = head.text.len();
            while used.saturating_add(head_len) > cap {
                if let Some(removed) = kept_tail.first().cloned() {
                    used = used.saturating_sub(removed.text.len());
                    kept_tail.remove(0);
                } else {
                    break;
                }
            }
            if used.saturating_add(head_len) <= cap {
                kept.push(head.clone());
                used = used.saturating_add(head_len);
            }
        }
    }
    let before = all.len();
    kept.extend(kept_tail);
    let dropped = before.saturating_sub(kept.len());
    let _ = used;
    (kept, dropped)
}

fn transcript_line_text(row: &serde_json::Value) -> String {
    if let Some(text) = row
        .get("text")
        .and_then(|item| item.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        return text.to_string();
    }
    if let Some(text) = row
        .get("content")
        .and_then(|item| item.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        return text.to_string();
    }
    let message = row.get("message").unwrap_or(row);
    if let Some(text) = message.get("content").and_then(|item| item.as_str()) {
        return text.to_string();
    }
    let Some(blocks) = message
        .get("content")
        .or_else(|| row.get("content"))
        .and_then(|item| item.as_array())
    else {
        return String::new();
    };
    let mut parts = Vec::new();
    for block in blocks {
        match block
            .get("type")
            .and_then(|item| item.as_str())
            .unwrap_or("")
        {
            "text" => {
                if let Some(text) = block.get("text").and_then(|item| item.as_str()) {
                    if !text.trim().is_empty() {
                        parts.push(text.to_string());
                    }
                }
            }
            "tool_use" | "tool_call" => {
                let name = block
                    .get("name")
                    .and_then(|item| item.as_str())
                    .unwrap_or("tool");
                parts.push(format!("[tool_use:{name}]"));
            }
            "tool_result" => {
                let text = block
                    .get("content")
                    .and_then(|item| {
                        item.as_str().map(str::to_string).or_else(|| {
                            item.as_array().map(|chunks| {
                                chunks
                                    .iter()
                                    .filter_map(|chunk| chunk.get("text")?.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                        })
                    })
                    .unwrap_or_default();
                let summary = cap_chars(text.trim(), 500);
                if !summary.is_empty() {
                    parts.push(format!("[tool_result] {summary}"));
                }
            }
            _ => {}
        }
    }
    parts.join("\n")
}

fn cap_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn coding_scope(cwd: &str) -> Option<String> {
    let cwd = Path::new(cwd);
    if let Some(scope) = repo_scope_override(cwd) {
        return Some(scope);
    }
    if let Some(remote) = git_line(cwd, &["remote", "get-url", "origin"]) {
        if let Some(scope) = memory_core::code_scope_from_remote(&remote) {
            return Some(scope);
        }
    }
    if let Some(root) = git_line(cwd, &["rev-parse", "--show-toplevel"]) {
        let root = root.trim();
        let name = Path::new(root).file_name()?.to_str()?;
        let hash = memory_core::content_hash(&[root]);
        return memory_core::normalize_scope(&format!("code/local/{}/{}", &hash[..8], name)).ok();
    }
    let name = cwd.file_name()?.to_str()?;
    memory_core::normalize_scope(&format!("code/local/{name}")).ok()
}

fn repo_scope_override(start: &Path) -> Option<String> {
    let mut dir = Some(start);
    while let Some(current) = dir {
        let file = current.join(".hippo.toml");
        if let Ok(text) = std::fs::read_to_string(&file) {
            for line in text.lines() {
                let line = line.trim();
                let Some(rest) = line.strip_prefix("scope") else {
                    continue;
                };
                let rest = rest
                    .trim()
                    .strip_prefix('=')?
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'');
                return memory_core::normalize_scope(rest).ok();
            }
        }
        dir = current.parent();
    }
    None
}

fn git_line(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let line = String::from_utf8(output.stdout).ok()?;
    let line = line.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

fn hook_doctor(config: Option<&Path>, transcript: Option<&Path>) -> Result<()> {
    let mut failed = false;
    let token = std::env::var("HIPPO_TOKEN")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            std::env::var_os("HOME").and_then(|home| {
                let path = PathBuf::from(home).join(".hippo").join("hook-token");
                std::fs::read_to_string(path).ok()
            })
        })
        .or_else(|| std::env::var("HIPPO_AUTH_TOKEN").ok());
    if token
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
    {
        println!("token: present");
    } else {
        println!("token: missing (set HIPPO_TOKEN or ~/.hippo/hook-token)");
        failed = true;
    }
    match load_config(config, None) {
        Ok(cfg) if cfg.vault.path.join("relate.yaml").is_file() => {
            println!("vault: {}", cfg.vault.path.display());
        }
        Ok(cfg) => {
            println!("vault: {} is not initialized", cfg.vault.path.display());
            failed = true;
        }
        Err(err) => {
            println!("vault: config failed ({err})");
            failed = true;
        }
    }
    if let Some(path) = transcript {
        if path.is_file() {
            println!("transcript: {}", path.display());
        } else {
            println!("transcript: {} is not a file", path.display());
            failed = true;
        }
    }
    if failed {
        std::process::exit(1);
    }
    Ok(())
}

fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    if dest.starts_with(src) {
        bail!("backup destination is inside the vault");
    }
    std::fs::create_dir_all(dest)?;
    copy_children(src, dest)
}

fn copy_children(src: &Path, dest: &Path) -> Result<()> {
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let name = entry.file_name();
        if name == ".relate.lock" || name == ".relate.writer" {
            continue;
        }
        let to = dest.join(name);
        if entry.file_type()?.is_dir() {
            std::fs::create_dir_all(&to)?;
            copy_children(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn spool_episode(ep: &EpisodeInput) -> Result<()> {
    let dir = dirs_spool();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", ep.idempotency_key));
    std::fs::write(path, serde_json::to_vec_pretty(ep)?)?;
    Ok(())
}

fn dirs_spool() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".hippo").join("spool");
    }
    PathBuf::from(".hippo-spool")
}

async fn mcp_bridge(url: &str) -> Result<()> {
    let endpoint = format!("{}/mcp", url.trim_end_matches('/'));
    let client = reqwest::Client::new();
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let body: serde_json::Value =
            serde_json::from_str(line).context("invalid JSON-RPC on stdin")?;
        let method = body.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let resp = with_bearer(client.post(&endpoint).json(&body))
            .send()
            .await
            .with_context(|| format!("POST {endpoint}"))?;
        let status = resp.status();
        let text = resp.text().await?;
        tracing::debug!(%method, status = status.as_u16(), "mcp-bridge");
        if !status.is_success() {
            eprintln!("mcp-bridge: upstream {status}: {text}");
        }
        if text.trim().is_empty() {
            continue;
        }
        writeln!(stdout, "{text}")?;
        stdout.flush()?;
    }
    Ok(())
}

/// Bearer for hook and MCP-bridge calls.
/// `HIPPO_TOKEN`, then `~/.hippo/hook-token`, then `HIPPO_AUTH_TOKEN`.
fn client_bearer() -> Option<String> {
    resolve_bearer(
        env_nonempty("HIPPO_TOKEN"),
        hook_token_file(),
        env_nonempty("HIPPO_AUTH_TOKEN"),
    )
}

fn with_bearer(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    match client_bearer() {
        Some(token) => req.bearer_auth(token),
        None => req,
    }
}

fn resolve_bearer(
    token: Option<String>,
    file: Option<String>,
    auth: Option<String>,
) -> Option<String> {
    [token, file, auth].into_iter().find_map(|value| {
        value
            .filter(|v| !v.trim().is_empty())
            .map(|v| v.trim().to_string())
    })
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn hook_token_file() -> Option<String> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    let text =
        std::fs::read_to_string(PathBuf::from(home).join(".hippo").join("hook-token")).ok()?;
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

fn uuid_like() -> String {
    // 128 bits from the OS CSPRNG (UUID v4). Do not use wall-clock time.
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod transcript_tests {
    use super::{transcript_line_text, window_transcript_segments};
    use memory_core::SegmentInput;

    #[test]
    fn claude_code_message_content_blocks_are_parsed() {
        let row = serde_json::json!({
            "type": "assistant",
            "message": {
                "role": "assistant",
                "content": [
                    {"type": "text", "text": "remember the blue deploy window"},
                    {"type": "tool_use", "name": "Bash", "input": {"command": "ls"}},
                    {"type": "tool_result", "content": [{"type": "text", "text": "ok"}]}
                ]
            }
        });
        let text = transcript_line_text(&row);
        assert!(text.contains("remember the blue deploy window"), "{text}");
        assert!(text.contains("[tool_use:Bash]"), "{text}");
        assert!(text.contains("[tool_result]"), "{text}");
        assert!(!text.contains("\"command\""), "{text}");
    }

    #[test]
    fn long_transcript_keeps_first_user_and_final_turns() {
        let mut all = vec![SegmentInput {
            segment_key: "user-0".into(),
            at: None,
            author: Some("user".into()),
            text: "fix the deploy window".into(),
            op: Default::default(),
            sensitivity: None,
            audience: vec![],
        }];
        for i in 1..40 {
            all.push(SegmentInput {
                segment_key: format!("assistant-{i}"),
                at: None,
                author: Some("assistant".into()),
                text: "x".repeat(5_000),
                op: Default::default(),
                sensitivity: None,
                audience: vec![],
            });
        }
        all.push(SegmentInput {
            segment_key: "assistant-final".into(),
            at: None,
            author: Some("assistant".into()),
            text: "the fix that worked".into(),
            op: Default::default(),
            sensitivity: None,
            audience: vec![],
        });
        let (kept, dropped) = window_transcript_segments(all, 20_000);
        assert!(dropped > 0, "expected truncation");
        assert!(
            kept.iter().any(|s| s.segment_key == "user-0"),
            "missing first user: {:?}",
            kept.iter().map(|s| &s.segment_key).collect::<Vec<_>>()
        );
        assert!(
            kept.iter().any(|s| s.text.contains("the fix that worked")),
            "missing final turn"
        );
        let total: usize = kept.iter().map(|s| s.text.len()).sum();
        assert!(total <= 20_000, "window exceeded cap: {total}");
    }
}

#[cfg(test)]
mod bearer_tests {
    use super::resolve_bearer;

    #[test]
    fn hippo_token_wins_then_hook_file_then_auth_token() {
        assert_eq!(
            resolve_bearer(Some("  a ".into()), Some("b".into()), Some("c".into())).as_deref(),
            Some("a")
        );
        assert_eq!(
            resolve_bearer(None, Some(" file ".into()), Some("c".into())).as_deref(),
            Some("file")
        );
        assert_eq!(
            resolve_bearer(Some("   ".into()), None, Some("c".into())).as_deref(),
            Some("c")
        );
        assert_eq!(resolve_bearer(None, None, None), None);
    }
}

#[cfg(test)]
mod docs_tests {
    use super::Cli;
    use clap_markdown::MarkdownOptions;
    use std::path::{Path, PathBuf};

    fn workspace_root() -> PathBuf {
        let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        loop {
            let candidate = dir.join("Cargo.toml");
            if candidate.is_file() {
                if let Ok(text) = std::fs::read_to_string(&candidate) {
                    if text.contains("[workspace]") {
                        return dir;
                    }
                }
            }
            if !dir.pop() {
                break;
            }
        }
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn render_cli_md() -> String {
        let options = MarkdownOptions::new()
            .title("CLI reference".into())
            .show_footer(false);
        let body = clap_markdown::help_markdown_custom::<Cli>(&options);
        format!("<!-- Generated by memory-cli docs — do not edit by hand. -->\n\n{body}")
    }

    #[test]
    fn generated_cli_docs_fresh() {
        let path = workspace_root().join("docs/reference/cli.md");
        let content = render_cli_md();
        let update = std::env::var("UPDATE_DOCS").ok().as_deref() == Some("1");
        if update {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, &content).unwrap();
            return;
        }
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            existing, content,
            "generated CLI docs out of date — run: UPDATE_DOCS=1 cargo test -p memory-cli docs_tests::generated_cli_docs_fresh"
        );
    }
}
