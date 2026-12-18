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
  <a href="https://d-a-n.github.io/hippo/"><img alt="Docs" src="https://img.shields.io/badge/docs-GitHub%20Pages-0A7EA4.svg" /></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-Apache%202.0-blue.svg" /></a>
  <a href="https://www.rust-lang.org/"><img alt="Rust" src="https://img.shields.io/badge/rust-1.99%2B-orange.svg" /></a>
  <a href="https://relatedb.ai"><img alt="RelateDB" src="https://img.shields.io/badge/storage-RelateDB%201.7-0A7EA4.svg" /></a>
</p>

<p align="center">
  <a href="https://d-a-n.github.io/hippo/">Docs</a> ·
  <a href="#why-hippo">Why</a> ·
  <a href="#install">Install</a> ·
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

## Install

### Homebrew (macOS / Linux)

```bash
brew tap d-a-n/hippo https://github.com/d-a-n/hippo
brew trust d-a-n/hippo   # required on Homebrew with tap trust enabled
brew install hippo
```

`brew install` creates a vault at `~/.hippo/vault` and starts Hippo in the background. Optional settings go in `~/.hippo/hippo.toml`. The service listens on `127.0.0.1:8765` and restarts at login. Logs are in `$(brew --prefix)/var/log/hippo.log`. Stop or restart it with `brew services stop hippo` / `brew services restart hippo`.

Update later with:

```bash
brew update && brew upgrade hippo
```

Prebuilt binaries ship for Apple Silicon, Linux x86_64, and Linux ARM64. Homebrew only installs those archives (Intel Mac is not supported). Each GitHub Release refreshes [`Formula/hippo.rb`](Formula/hippo.rb) automatically.

### From source

```bash
# requires Rust 1.99+
cargo install --locked --path crates/memory-cli
```

## Quick start

Homebrew already starts the daemon. From a source install, or to run it in the foreground:

```bash
# creates ~/.hippo/vault if needed, then serves REST + MCP on 127.0.0.1:8765
hippo serve

# offline eval / regression gate
hippo eval --compare evals/baseline.json
```

Use another directory with `hippo init ./memory-vault` and `hippo serve --vault ./memory-vault`.

Full walkthrough, concepts, integration, and generated API / MCP / CLI reference: **[d-a-n.github.io/hippo](https://d-a-n.github.io/hippo/)**.

## Agent plugins

Hippo ships marketplace / installable plugins (same idea as [ai-memory](https://github.com/akitaonrails/ai-memory)): hooks + MCP + routing skills. The daemon must be running (`brew install` starts it, or run `hippo serve`).

| Agent | Install |
|-------|---------|
| **Claude Code** | `claude plugin marketplace add d-a-n/hippo && claude plugin install hippo@hippo` |
| **Grok Build / Cursor** | Add this repo as a marketplace, or `hippo agent-plugins install cursor` |
| **Codex** | `codex plugin marketplace add d-a-n/hippo && codex plugin add hippo@hippo` (then trust hooks in `/hooks`) |
| **Pi** | `hippo agent-plugins install pi` |
| **OMP** | `omp plugin marketplace add d-a-n/hippo && omp plugin install hippo@hippo` |
| **OpenCode** | `hippo agent-plugins install opencode` |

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
      agent-plugins install|uninstall (claude-code|cursor|codex|pi|omp|opencode|all)
      status | doctor | eval
```

### REST (`/api/v1`)

Health, episodes, memories, recall, decisions, timeline, architecture, gotchas, standards, read-only Cypher, dream, sync, and session hooks.

### MCP

Twelve focused tools over Streamable HTTP (`/mcp`) or `hippo mcp-bridge` for stdio hosts — `memory_recall`, `memory_decisions`, `memory_timeline`, `memory_record`, `memory_dream`, and more.

## Configuration

Settings live in `~/.hippo/hippo.toml`, next to the default vault. Create that file from the example when you want to change paths, auth, or models:

```bash
mkdir -p ~/.hippo
cp hippo.example.toml ~/.hippo/hippo.toml
```

`--config` / `HIPPO_CONFIG` select another file. `HIPPO_*` environment variables override fields in the file (including `HIPPO_VERBOSE` for debug logs under `~/.hippo/logs`). Chat and embeddings use OpenAI-compatible HTTP APIs (optional Anthropic chat adapter).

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

Enable the pre-commit hook (fmt check, clippy, workspace tests) once per clone:

```bash
./scripts/install-git-hooks
```

Skip a single commit with `SKIP_PRECOMMIT=1` or `git commit --no-verify`.

Regenerate API / MCP / CLI / config docs after contract changes:

```bash
UPDATE_DOCS=1 cargo test --workspace
pip install -r docs/requirements.txt
mkdocs serve   # http://127.0.0.1:8000
```

See [AGENTS.md](AGENTS.md) for which hand-written pages to update.

**CI** runs lint/test, a release build, and `mkdocs build --strict` in parallel on every PR (no publish).

**Releases** bump versions from conventional commits on `main`, attach multi-arch `hippo` binaries to GitHub Releases, and refresh [`Formula/hippo.rb`](Formula/hippo.rb) for Homebrew.

**Dependabot** updates Cargo + Actions weekly with a **7-day cooldown** so freshly published packages are not auto-adopted (security updates are not delayed).

## License

Apache-2.0 — see [LICENSE](LICENSE).
