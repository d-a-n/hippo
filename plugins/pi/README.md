# Hippo for Pi

Long-term agent memory for the [Pi](https://docs.pi.dev) coding agent.

## Requirements

`hippo` on `PATH` and the daemon on `http://127.0.0.1:8765` (`brew install hippo` starts it; otherwise `hippo serve`). Vault: `~/.hippo/vault`.

## Install

```bash
hippo install-agent pi --apply
```

This copies the extension into `~/.pi/agent/extensions/hippo.ts` (or
`$PI_CODING_AGENT_DIR/extensions/`), merges MCP into `mcp.json`, and adds skills.

Or manually:

```bash
cp plugins/pi/extensions/hippo.ts ~/.pi/agent/extensions/
# merge plugins/pi/mcp.json into ~/.pi/agent/mcp.json
# copy plugins/pi/skills/* into ~/.pi/agent/skills/
```

Override the daemon with `HIPPO_URL` / `HIPPO_BIN`.

## What you get

| Piece | Role |
|-------|------|
| Extension | Session brief on first turn + episode capture on shutdown |
| MCP | `hippo mcp-bridge` memory tools |
| Skills | Retrieval / record routing + status |
