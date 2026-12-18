# Hippo for Codex

Long-term agent memory backed by your own [Hippo](https://github.com/d-a-n/hippo) daemon.

## Requirements

`brew install hippo` starts the daemon on `http://127.0.0.1:8765` with vault `~/.hippo/vault`. From source, run `hippo serve`.

## Install

```sh
codex plugin marketplace add d-a-n/hippo
codex plugin add hippo@hippo
```

Then open Codex, run `/hooks`, and **trust** the Hippo hooks. Codex skips untrusted plugin hooks silently.

User-wide MCP only (`~/.codex/config.toml`):

```sh
hippo agent-plugins install codex
```

## What you get

| Piece | Role |
|-------|------|
| Hooks | `SessionStart` briefing + `SessionEnd` episode capture |
| MCP | `hippo mcp-bridge` → memory tools |
| Skills | Retrieval / record routing + `/status` |

## Uninstall

```sh
codex plugin remove hippo@hippo
```
