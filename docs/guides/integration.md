# Integration guide

How agents and services talk to Hippo: REST, MCP transports, session hooks, and per-agent plugins.

## REST

Base URL defaults to `http://127.0.0.1:8765`. JSON API under `/api/v1`. Interactive reference: [REST API](../reference/api.md).

When `server.auth_token` (or `HIPPO_AUTH_TOKEN`) is set, or any `[[server.tokens]]` entry exists, send:

```http
Authorization: Bearer <token>
```

`server.auth_token` is a plaintext admin bearer. Named tokens are stored as SHA-256 hashes and carry capabilities, scope globs, and a sensitivity ceiling. Create one with `hippo token create`. The daemon re-reads that list when the config file changes. A missing capability or a scope outside the grant is `403` with `"code": "forbidden"`. An unknown bearer is `401` with `"code": "unauthorized"`.

`/healthz` and `/readyz` stay open without a token. `/readyz` returns 503 when the vault does not answer. Binding to anything other than loopback (`127.0.0.1`, `localhost`, `::1`) requires `server.auth_token` or at least one named token; `hippo serve` refuses to start without one. On loopback, with neither configured, requests run as admin.

Browser calls are same-origin only unless `server.cors_origins` lists explicit `http://` or `https://` origins. Every request must send a `Host` of loopback, the bind address, or a name in `server.allowed_hosts`. That blocks a page on another site from talking to the daemon through DNS rebinding.

`hippo hook` and `hippo mcp-bridge` attach a bearer token when one is available. The value is `HIPPO_TOKEN`, otherwise the contents of `~/.hippo/hook-token`, otherwise `HIPPO_AUTH_TOKEN`. Issue the hook token with `read` and `ingest` (`hippo token create --name hooks --caps read,ingest`) and save the secret to `~/.hippo/hook-token`. An existing admin secret in that file keeps working.

## MCP

Hippo exposes eighteen tools (`memory_status`, `memory_recall`, `memory_neighbors`, `memory_record`, `memory_feedback`, `memory_get`, `memory_episode_get`, `memory_link`, …). `tools/list` returns only the tools the bearer can call: `read` for recall, neighbors, and lookup, `ingest` for episodes, `record` for memories and links, `feedback` for `memory_feedback`, `admin` for dream, sync, and cypher. Schemas: [MCP tools](../reference/mcp.md).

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

Plugins wire SessionStart / SessionEnd (or equivalent) to `hippo hook run --event …`. One session is one episode. The hook reads `transcript_path` into segments and sets the scope from the repo's `.hippo.toml` or from the git remote (`code/<host>/<owner>/<repo>`). If the daemon is down, the hook spools the episode under `~/.hippo/spool` and does not block the agent. `hippo hook doctor` checks the token, the vault, and a transcript path.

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
