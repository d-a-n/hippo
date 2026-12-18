# Hippo

**Hippo** (hippocampus) converts short-term agent context into durable long-term memory.

Built on [RelateDB](https://relatedb.ai) v1.7: a Git-synced Markdown vault with REST + MCP, coding-agent hooks, Slack-aware ingestion, LLM dreaming, and an offline eval harness.

## Quick start

```bash
# requires Rust 1.99+
cargo build --release

# create a Markdown vault
./target/release/hippo init ./memory-vault

# run the daemon (REST + MCP)
./target/release/hippo serve --vault ./memory-vault

# offline eval / regression gate
./target/release/hippo eval --compare evals/baseline.json
```

## Layout

| Path | Role |
|------|------|
| `crates/memory-core` | Domain types, config, slugs, prompt fencing |
| `crates/memory-store` | RelateDB Markdown vault + Cypher repository |
| `crates/memory-llm` | OpenAI-compatible LLM + embeddings client |
| `crates/memory-dream` | Non-destructive dreaming / consolidation |
| `crates/memory-server` | REST + MCP + hooks |
| `crates/memory-eval` | Two-tier eval & regression harness |
| `crates/memory-cli` | `hippo` binary |
| `evals/` | Golden datasets, cases, baseline |

## Config

Copy `hippo.example.toml` to `hippo.toml`, or set env vars (`HIPPO_*`). LLM and embeddings use OpenAI-compatible HTTP APIs.

## Commands

`init` · `serve` · `mcp-bridge` · `hook` · `dream` · `sync` · `install-agent` · `status` · `doctor` · `eval`

## CI / release / Dependabot

- PRs and pushes to `main` run fmt, clippy, tests, offline eval, and a release build (no publish).
- Pushes to `main` also run release-please (conventional commits). When a release is cut, multi-arch `hippo` binaries are attached to the GitHub Release.
- Dependabot updates Cargo and GitHub Actions weekly with a **7-day cooldown** so newly published versions are not auto-adopted until they've aged (security updates are not delayed).
