<p align="center">
  <img src="assets/logo.png" alt="Hippo" width="220" />
</p>

<h1 align="center">Hippo</h1>

<p align="center">
  <strong>Long-term memory for coding agents</strong><br />
  Short-term context → durable, Git-synced Markdown memory.
</p>

<p align="center">
  <a href="https://github.com/d-a-n/hippo/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/d-a-n/hippo/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="https://github.com/d-a-n/hippo/releases"><img alt="Release" src="https://img.shields.io/github/v/release/d-a-n/hippo?display_name=tag&sort=semver" /></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-Apache%202.0-blue.svg" /></a>
  <a href="https://www.rust-lang.org/"><img alt="Rust" src="https://img.shields.io/badge/rust-1.99%2B-orange.svg" /></a>
  <a href="https://relatedb.ai"><img alt="RelateDB" src="https://img.shields.io/badge/storage-RelateDB%201.7-0A7EA4.svg" /></a>
</p>

<p align="center">
  <a href="#why-hippo">Why</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#interfaces">Interfaces</a> ·
  <a href="#configuration">Config</a> ·
  <a href="#development">Development</a>
</p>

---

## Why Hippo?

Named after the **hippocampus** — the part of the brain that turns short-term experience into long-term memory.

Hippo gives your agents a shared, reviewable memory that survives sessions:

- **Markdown vault as source of truth** — every decision, gotcha, and standard is a Git-friendly `.md` note
- **Hybrid recall** — BM25 + vector search fused for “what did we decide?” questions
- **Bi-temporal graph** — supersede outdated facts without deleting history
- **Dreaming** — idle LLM consolidation that distills episodes into sharper memories (non-destructive)
- **Agent-native** — REST, Streamable HTTP MCP, stdio bridge, and SessionStart / SessionEnd hooks

Built on [RelateDB](https://relatedb.ai) v1.7 — one compiled Rust binary, no external database server.

## Quick start

```bash
# requires Rust 1.99+
cargo build --release

# create a Markdown vault
./target/release/hippo init ./memory-vault

# run the daemon (REST + MCP on 127.0.0.1:8765)
./target/release/hippo serve --vault ./memory-vault

# offline eval / regression gate
./target/release/hippo eval --compare evals/baseline.json
```

## Agent plugins

Hippo ships marketplace plugins (same idea as [ai-memory](https://github.com/akitaonrails/ai-memory)): hooks + MCP + routing skills. Install the binary and start `hippo serve` first.

### Claude Code

```bash
claude plugin marketplace add d-a-n/hippo
claude plugin install hippo@hippo
```

### Grok Build / Cursor

Add this repo as a plugin marketplace (`.cursor-plugin/marketplace.json`), install **hippo**, or:

```bash
hippo install-agent cursor --apply
```

See [`plugins/README.md`](plugins/README.md) for layout and options.
## How it works

```text
  Coding agents / Slack bots / hooks
                 │
                 ▼
     ┌───────────────────────┐
     │  hippo daemon         │
     │  REST · MCP · dream   │
     └───────────┬───────────┘
                 │
                 ▼
     ┌───────────────────────┐
     │  RelateDB Markdown    │
     │  vault (Git-tracked)  │
     │  + .relate/ sidecar   │
     └───────────────────────┘
```

| Layer | What it does |
|-------|----------------|
| **Episodes** | Raw Slack threads, coding sessions, manual notes |
| **Memories** | Distilled `Decision`, `Architecture`, `Gotcha`, `Standard`, `Fact` nodes |
| **Dreaming** | Distill → merge → staleness cleanup while idle |
| **Recall** | Hybrid WRRF search with authority boosts & `as_of` time-travel |

## Interfaces

### CLI

```text
hippo init | serve | mcp-bridge | hook | dream | sync
      install-agent | status | doctor | eval
```

### REST (`/api/v1`)

Health, episodes, memories, recall, decisions, timeline, architecture, gotchas, standards, read-only Cypher, dream, sync, and session hooks.

### MCP

Twelve focused tools over Streamable HTTP (`/mcp`) or `hippo mcp-bridge` for stdio hosts — `memory_recall`, `memory_decisions`, `memory_timeline`, `memory_record`, `memory_dream`, and more.

## Configuration

Copy the example config and edit paths / LLM settings:

```bash
cp hippo.example.toml hippo.toml
```

Or configure via environment (`HIPPO_*`). Chat and embeddings use OpenAI-compatible HTTP APIs (optional Anthropic chat adapter).

## Project layout

```text
crates/
  memory-core/     domain types, config, slugs, prompt fencing
  memory-store/    RelateDB Markdown vault + Cypher repository
  memory-llm/      OpenAI-compatible LLM + embeddings client
  memory-dream/    non-destructive dreaming / consolidation
  memory-server/   REST + MCP + hooks
  memory-eval/     offline eval & regression harness
  memory-cli/      hippo binary
evals/             golden cases + baseline.json
```

## Development

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p memory-eval --test offline_eval
```

**CI** runs fmt, clippy, tests, offline eval, and a release build on every PR (no publish).

**Releases** bump versions from conventional commits on `main` and attach multi-arch `hippo` binaries to GitHub Releases.

**Dependabot** updates Cargo + Actions weekly with a **7-day cooldown** so freshly published packages are not auto-adopted (security updates are not delayed).

## License

Apache-2.0 — see [LICENSE](LICENSE).
