# Hippo

**Long-term memory for coding agents** — short-term context becomes durable, Git-synced Markdown memory.

Hippo turns decisions, gotchas, architecture notes, and standards into a shared vault that survives sessions. Agents recall with hybrid search, supersede outdated facts without deleting history, and consolidate with non-destructive dreaming.

[Get started](quickstart.md){ .md-button .md-button--primary }
[Concepts](concepts.md){ .md-button }
[API reference](reference/api.md){ .md-button }

## Why Hippo?

- **Markdown vault as source of truth** — every decision, gotcha, and standard is a Git-friendly `.md` note
- **Hybrid recall** — BM25 + vector search fused for “what did we decide?” questions
- **Bi-temporal graph** — supersede outdated facts without deleting history
- **Dreaming** — idle LLM consolidation that distills episodes into sharper memories
- **Agent-native** — REST, Streamable HTTP MCP, stdio bridge, and session hooks

Built on [RelateDB](https://relatedb.ai) — one compiled Rust binary, no external database server.

## Install

On macOS and Linux, Homebrew creates the vault at `~/.hippo/vault` and runs Hippo in the background. Optional settings go in `~/.hippo/hippo.toml`. It listens on `127.0.0.1:8765` and starts again at login.

```bash
brew tap d-a-n/hippo https://github.com/d-a-n/hippo
brew trust d-a-n/hippo
brew install hippo
```

Details, source installs, and a custom vault path: [Quick start](quickstart.md).
