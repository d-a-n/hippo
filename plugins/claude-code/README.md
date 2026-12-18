# Hippo for Claude Code

Long-term agent memory backed by your own [Hippo](https://github.com/d-a-n/hippo) daemon
(RelateDB Markdown vault · REST · MCP · dreaming).

## Requirements

```bash
# install binary, init vault, start daemon
cargo install --path crates/memory-cli   # or use a release binary
hippo init ./memory-vault
hippo serve --vault ./memory-vault
```

## Install

```sh
claude plugin marketplace add d-a-n/hippo
claude plugin install hippo@hippo
```

Or inside Claude Code: `/plugin marketplace add d-a-n/hippo` then `/plugin install hippo@hippo`.

## What you get

| Piece | Role |
|-------|------|
| Hooks | `SessionStart` briefing + `SessionEnd` episode capture via `scripts/hippo-hook` |
| MCP | `hippo mcp-bridge` → memory tools on `/mcp` |
| Skills | Retrieval / record routing + `/status` (`hippo doctor`) |

No telemetry. Traffic stays on your machine (default `http://127.0.0.1:8765`).

## Options

`/plugin configure hippo@hippo`

| Option | Default | Use |
|--------|---------|-----|
| `server_url` | empty → `http://127.0.0.1:8765` | Point at another Hippo daemon |
| `hippo_bin` | `hippo` on PATH | Absolute path if the GUI app cannot see PATH |

## Uninstall

```sh
claude plugin uninstall hippo@hippo
```
