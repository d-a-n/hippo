# Hippo coding-agent plugins

Marketplace / installable plugins that wire coding agents to a local
[Hippo](https://github.com/d-a-n/hippo) daemon.

| Directory | Harness | Install |
| --- | --- | --- |
| `claude-code/` | Claude Code | `hippo agent-plugins install claude-code` (`~/.claude.json`) + marketplace for hooks/skills |
| `cursor/` | Grok Build / Cursor | `hippo agent-plugins install cursor` (`~/.cursor`) or marketplace |
| `codex/` | OpenAI Codex | `hippo agent-plugins install codex` (`~/.codex`) or marketplace (trust hooks) |
| `pi/` | Pi | `hippo agent-plugins install pi` (`~/.pi/agent`) |
| `omp/` | Oh My Pi (OMP) | `hippo agent-plugins install omp` (`~/.omp/agent`) or marketplace |
| `opencode/` | OpenCode | `hippo agent-plugins install opencode` (`~/.config/opencode`) |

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
