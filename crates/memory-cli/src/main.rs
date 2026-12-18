//! `hippo` command-line interface.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use memory_core::{Config, DreamRequest, EpisodeInput, EpisodeSource};
use memory_eval::{default_baseline_path, default_cases_path, run_offline};
use memory_llm::LlmClient;
use memory_server::AppState;
use memory_store::{init_vault, VaultCoordinator};
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Parser)]
#[command(
    name = "hippo",
    version,
    about = "Hippo — long-term agent memory on RelateDB"
)]
struct Cli {
    /// Path to hippo.toml
    #[arg(long, global = true, env = "HIPPO_CONFIG")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Create a new Markdown vault at <path>
    Init { path: PathBuf },
    /// Run the REST + MCP daemon
    Serve {
        #[arg(long)]
        vault: Option<PathBuf>,
        #[arg(long)]
        bind: Option<String>,
    },
    /// Forward stdio JSON-RPC to the server's POST /mcp endpoint
    McpBridge {
        #[arg(long, default_value = "http://127.0.0.1:8765")]
        url: String,
        /// Print setup instructions instead of bridging
        #[arg(long)]
        instructions: bool,
    },
    /// Coding-agent session hooks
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
    /// Print a sample MCP config snippet for an agent
    InstallAgent {
        name: String,
        #[arg(long)]
        write: bool,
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
}

#[derive(Debug, Subcommand)]
enum HookCmd {
    /// Emit a session brief for the given project
    SessionStart {
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        vault: Option<PathBuf>,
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

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();

    let cli = Cli::parse();
    match cli.cmd {
        Commands::Init { path } => {
            init_vault(&path).map_err(anyhow::Error::msg)?;
            println!("initialized vault at {}", path.display());
        }
        Commands::Serve { vault, bind } => {
            let (cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
            let bind = bind.unwrap_or_else(|| cfg.server.bind.clone());
            memory_server::serve(state, &bind)
                .await
                .map_err(anyhow::Error::msg)?;
        }
        Commands::McpBridge { url, instructions } => {
            if instructions {
                print_mcp_instructions(&url);
            } else {
                mcp_bridge(&url).await?;
            }
        }
        Commands::Hook { hook } => match hook {
            HookCmd::SessionStart { project, vault } => {
                let (_cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
                let brief = state
                    .session_start(project)
                    .await
                    .map_err(anyhow::Error::msg)?;
                println!("{}", serde_json::to_string_pretty(&brief)?);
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
                };
                let name = state.ingest_episode(ep).await.map_err(anyhow::Error::msg)?;
                println!("{}", serde_json::json!({"episode": name}));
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
        Commands::InstallAgent { name, write } => {
            let snippet = mcp_snippet(&name);
            if write {
                let dir = PathBuf::from(".cursor");
                std::fs::create_dir_all(&dir)?;
                let path = dir.join("mcp.json");
                std::fs::write(&path, &snippet)?;
                println!("wrote {}", path.display());
            } else {
                print!("{snippet}");
            }
        }
        Commands::Status { vault } => {
            let (_cfg, state) = build_state(cli.config.as_deref(), vault.as_deref())?;
            let st = state.status().await.map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&st)?);
        }
        Commands::Doctor { vault } => {
            doctor(cli.config.as_deref(), vault.as_deref())?;
        }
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
    }
    Ok(())
}

fn load_config(path: Option<&std::path::Path>, vault: Option<&std::path::Path>) -> Result<Config> {
    let mut cfg = Config::load(path).map_err(anyhow::Error::msg)?;
    if let Some(v) = vault {
        cfg.vault.path = v.to_path_buf();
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
    let state = AppState::new(coordinator, llm);
    Ok((cfg, state))
}

fn doctor(config: Option<&std::path::Path>, vault: Option<&std::path::Path>) -> Result<()> {
    let mut ok = true;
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
    if !ok {
        bail!("doctor found problems");
    }
    println!("doctor: all checks passed");
    Ok(())
}

fn mcp_snippet(name: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "{name}": {{
      "command": "hippo",
      "args": ["mcp-bridge", "--url", "http://127.0.0.1:8765"]
    }}
  }}
}}
"#
    )
}

fn print_mcp_instructions(url: &str) {
    println!(
        r#"hippo MCP bridge
================
1. Start the server:  hippo serve
2. Point your agent at this bridge, e.g. .cursor/mcp.json:

{}

Or POST JSON-RPC directly to {}/mcp
(tools/list, tools/call — see memory_server::mcp::tools).
"#,
        mcp_snippet("hippo"),
        url.trim_end_matches('/')
    );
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
        let resp = client
            .post(&endpoint)
            .json(&body)
            .send()
            .await
            .with_context(|| format!("POST {endpoint}"))?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            eprintln!("mcp-bridge: upstream {status}: {text}");
        }
        // Notifications may return empty / 202.
        if text.trim().is_empty() {
            continue;
        }
        writeln!(stdout, "{text}")?;
        stdout.flush()?;
    }
    Ok(())
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{t:x}")
}
