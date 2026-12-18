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
    /// Install / print coding-agent plugin wiring (claude-code | cursor)
    InstallAgent {
        /// Agent id: claude-code | cursor | grok | opencode | omi
        name: String,
        /// Write local project config (mcp / hooks) when supported
        #[arg(long)]
        apply: bool,
        /// Deprecated alias for --apply
        #[arg(long, hide = true)]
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
        Commands::InstallAgent { name, apply, write } => {
            install_agent(&name, apply || write)?;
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
        mcp_snippet(),
        url.trim_end_matches('/')
    );
}

fn install_agent(name: &str, apply: bool) -> Result<()> {
    let key = name.to_ascii_lowercase();
    match key.as_str() {
        "claude-code" | "claude" => {
            println!(
                r#"# Hippo × Claude Code

claude plugin marketplace add d-a-n/hippo
claude plugin install hippo@hippo

# or inside Claude Code:
#   /plugin marketplace add d-a-n/hippo
#   /plugin install hippo@hippo

Requires: hippo on PATH + `hippo serve` (default http://127.0.0.1:8765).
Plugin sources: plugins/claude-code/ in the hippo repo.
"#
            );
            if apply {
                eprintln!(
                    "note: Claude Code installs via its marketplace; --apply is a no-op here."
                );
            }
        }
        "cursor" | "grok" | "grok-code" | "grok-build" => {
            println!(
                r#"# Hippo × Grok Build / Cursor

Marketplace: add github.com/d-a-n/hippo (see .cursor-plugin/marketplace.json)
then install the `hippo` plugin.

Or write a project MCP entry with:
  hippo install-agent cursor --apply
"#
            );
            if apply {
                let dir = PathBuf::from(".cursor");
                std::fs::create_dir_all(&dir)?;
                let mcp_path = dir.join("mcp.json");
                if mcp_path.exists() {
                    eprintln!(
                        "skip {}: already exists (merge hippo mcpServers manually)",
                        mcp_path.display()
                    );
                } else {
                    std::fs::write(&mcp_path, mcp_snippet())?;
                    println!("wrote {}", mcp_path.display());
                }
                let hooks_path = dir.join("hooks.json");
                if hooks_path.exists() {
                    eprintln!(
                        "skip {}: already exists (add sessionStart/sessionEnd from plugins/cursor/hooks/hooks.json)",
                        hooks_path.display()
                    );
                } else {
                    let plugin_hooks = PathBuf::from("plugins/cursor/hooks/hooks.json");
                    let body = if plugin_hooks.exists() {
                        std::fs::read_to_string(&plugin_hooks)?
                    } else {
                        r#"{
  "version": 1,
  "hooks": {
    "sessionStart": [{ "command": "hippo hook run --agent cursor --event session-start" }],
    "sessionEnd": [{ "command": "hippo hook run --agent cursor --event session-end" }]
  }
}
"#
                        .into()
                    };
                    std::fs::write(&hooks_path, body)?;
                    println!("wrote {}", hooks_path.display());
                }
            } else {
                print!("{}", mcp_snippet());
            }
        }
        "opencode" | "omi" => {
            println!(
                "# Hippo MCP for {key}\n\n{}\n# Start with: hippo serve\n",
                mcp_snippet()
            );
            if apply {
                eprintln!("--apply for {key}: write the JSON above into your agent's MCP config.");
            }
        }
        other => bail!("unknown agent '{other}' (try: claude-code, cursor, grok, opencode, omi)"),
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
            match client.post(&endpoint).json(&body).send().await {
                Ok(resp) if resp.status().is_success() => {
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
                    eprintln!("hippo hook: session-start HTTP {}", resp.status());
                    println!("{{}}");
                }
                Err(e) => {
                    eprintln!("hippo hook: session-start failed ({e}) — is `hippo serve` running?");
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
            let summary = summarize_payload(&stdin_buf);
            let ep = EpisodeInput {
                idempotency_key: format!("hook-{}-{}", agent, uuid_like()),
                source: EpisodeSource::CodingAgent,
                body: if summary.is_empty() {
                    stdin_buf.clone()
                } else {
                    summary
                },
                summary: Some(format!("{agent} session-end")),
                agent: Some(agent.into()),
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
            let endpoint = format!("{url}/api/v1/hooks/session-end");
            match client.post(&endpoint).json(&ep).send().await {
                Ok(resp) if resp.status().is_success() => {
                    let v: serde_json::Value = resp.json().await.unwrap_or(serde_json::json!({}));
                    println!("{v}");
                }
                Ok(resp) => {
                    eprintln!("hippo hook: session-end HTTP {}", resp.status());
                    println!("{{}}");
                }
                Err(e) => {
                    eprintln!("hippo hook: session-end failed ({e})");
                    if let Err(err) = spool_episode(&ep) {
                        eprintln!("hippo hook: spool failed ({err})");
                    }
                    println!("{{}}");
                }
            }
        }
        _ => {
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
