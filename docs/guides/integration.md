# Integration guide

How agents and services talk to Hippo: REST, MCP transports, session hooks, and per-agent plugins.

## REST

Base URL defaults to `http://127.0.0.1:8765`. JSON API under `/api/v1`. Interactive reference: [REST API](../reference/api.md).

When `server.auth_token` (or `HIPPO_AUTH_TOKEN`) is set, send:

```http
Authorization: Bearer <token>
```

`/healthz` stays open without a token.

## MCP

Hippo exposes twelve tools (`memory_recall`, `memory_record`, …). Schemas: [MCP tools](../reference/mcp.md).

### Streamable HTTP

Point MCP hosts that support HTTP at:

```text
http://127.0.0.1:8765/mcp
```

`POST` JSON-RPC 2.0 (`initialize`, `tools/list`, `tools/call`). SSE `GET` is not supported.

### Stdio bridge

Hosts that only speak stdio:

```bash
hippo mcp-bridge --url http://127.0.0.1:8765
```

The bridge forwards stdin JSON-RPC to `POST /mcp` on the daemon. The daemon must already be running. `brew install hippo` starts it as a background service; a source install uses `hippo serve`. Both default to `~/.hippo/vault`.

## Session hooks

```mermaid
sequenceDiagram
  participant Agent
  participant Hook as hippo hook
  participant Daemon as hippo serve
  participant Vault
  Agent->>Hook: SessionStart
  Hook->>Daemon: POST /api/v1/hooks/session-start
  Daemon->>Vault: load standards / decisions / gotchas
  Daemon-->>Hook: SessionBrief
  Hook-->>Agent: inject brief
  Note over Agent: work session
  Agent->>Hook: SessionEnd + transcript
  Hook->>Daemon: POST /api/v1/hooks/session-end
  Daemon->>Vault: ingest episode
```

Plugins wire SessionStart / SessionEnd (or equivalent) to `hippo hook run --event …`. If the daemon is down, hooks print a one-line hint and do not block the agent.

## Agent install matrix

| Agent | Typical install |
|-------|-----------------|
| Claude Code | `hippo agent-plugins install claude-code` (`~/.claude.json`); marketplace for hooks/skills |
| Grok Build / Cursor | `hippo agent-plugins install cursor` (`~/.cursor`); or marketplace |
| Codex | `hippo agent-plugins install codex` (`~/.codex`); or marketplace (trust hooks) |
| Pi | `hippo agent-plugins install pi` (`~/.pi/agent`) |
| OMP | `hippo agent-plugins install omp` (`~/.omp/agent`); or marketplace |
| OpenCode | `hippo agent-plugins install opencode` (`~/.config/opencode`) |

Plugin layout, MCP snippets, and skills: [plugins/README.md](https://github.com/d-a-n/hippo/blob/main/plugins/README.md).
