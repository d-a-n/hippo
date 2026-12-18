# Hippo coding-agent plugins

Marketplace / installable plugins that wire coding agents to a local
[Hippo](https://github.com/d-a-n/hippo) daemon.

| Directory | Harness | Install |
| --- | --- | --- |
| `claude-code/` | Claude Code | `claude plugin marketplace add d-a-n/hippo` → `claude plugin install hippo@hippo` |
| `cursor/` | Grok Build / Cursor | Add this repo as a Cursor marketplace, or `hippo install-agent cursor --apply` |
| `codex/` | OpenAI Codex | `codex plugin marketplace add d-a-n/hippo` → `codex plugin add hippo@hippo` (trust hooks in `/hooks`) |
| `pi/` | Pi | `hippo install-agent pi --apply` |
| `omp/` | Oh My Pi (OMP) | `omp plugin marketplace add d-a-n/hippo` → `omp plugin install hippo@hippo` |
| `opencode/` | OpenCode | `hippo install-agent opencode --apply` |

Catalogs at the repo root:

- `.claude-plugin/marketplace.json` — Claude Code
- `.cursor-plugin/marketplace.json` — Grok Build / Cursor
- `.agents/plugins/marketplace.json` — Codex
- `.omp-plugin/marketplace.json` — OMP

## Requirements

`brew install hippo` serves `~/.hippo/vault` in the background on `http://127.0.0.1:8765`. From source, run `hippo serve`.

Without the binary/daemon, hooks print a one-line hint and never block the agent.
MCP tools need that daemon (or `hippo mcp-bridge` pointed at it).

## What each plugin includes

- **MCP** — `hippo mcp-bridge` → Streamable HTTP `/mcp`
- **Hooks / extensions** — session start brief + session end episode capture
- **Skills** — retrieval / record routing; status runs `hippo doctor`
