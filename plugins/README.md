# Hippo coding-agent plugins

Marketplace plugins that wire Claude Code and Grok Build (Cursor) to a
[Hippo](https://github.com/d-a-n/hippo) daemon you run locally.

| Directory | Harness | Install |
| --- | --- | --- |
| `claude-code/` | Claude Code | `claude plugin marketplace add d-a-n/hippo` then `claude plugin install hippo@hippo` |
| `cursor/` | Grok Build / Cursor | Add this repo as a plugin marketplace, or `hippo install-agent cursor --apply` |

Catalogs at the repo root:

- `.claude-plugin/marketplace.json` — Claude Code marketplace
- `.cursor-plugin/marketplace.json` — Grok Build / Cursor marketplace

## Requirements

Install the `hippo` binary and start the daemon first:

```bash
cargo install --path crates/memory-cli
# or: cargo build --release && export PATH="$PWD/target/release:$PATH"

hippo init ./memory-vault
hippo serve --vault ./memory-vault
```

Without the binary/daemon, hooks print a one-line hint at session start and
never block the agent. MCP tools need `hippo serve` (or `hippo mcp-bridge`).

## What each plugin includes

- **MCP** — `hippo mcp-bridge` → Streamable HTTP `/mcp` (recall, decisions, timeline, record, dream, …)
- **Hooks** — `SessionStart` / `sessionStart` briefs + `SessionEnd` / `sessionEnd` episode capture
- **Skills** — routing guidance for retrieval and recording; `/status` runs `hippo doctor`
