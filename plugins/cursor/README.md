# Hippo for Grok Build / Cursor

Long-term agent memory for Cursor (Grok Code) via a [Hippo](https://github.com/d-a-n/hippo) daemon.

## Requirements

`brew install hippo` starts the daemon on `http://127.0.0.1:8765` with vault `~/.hippo/vault`. From source, run `hippo serve`.

## Install

### Marketplace (recommended)

Add this repository as a plugin marketplace in Cursor / Grok Build, then install **hippo**.

Catalog: `.cursor-plugin/marketplace.json` → `plugins/cursor`.

### CLI (user-wide)

```bash
hippo agent-plugins install cursor
hippo agent-plugins uninstall cursor
```

Install merges Hippo into `~/.cursor/mcp.json` and `~/.cursor/hooks.json` so every project gets the MCP bridge and session hooks. Existing servers/hooks are kept. Prefer the marketplace plugin when available so skills + rules ship together.

### Manual MCP

`.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "hippo": {
      "command": "hippo",
      "args": ["mcp-bridge", "--url", "http://127.0.0.1:8765"]
    }
  }
}
```

Or HTTP transport: `"url": "http://127.0.0.1:8765/mcp"`.

## What you get

| Piece | Role |
|-------|------|
| Hooks | `sessionStart` brief + `sessionEnd` capture |
| MCP | recall / decisions / timeline / record / dream / … |
| Skills | retrieval + record routing + status |
| Rules | always-on reminder to consult Hippo before reinventing prior work |

Configure `HIPPO_URL` / `HIPPO_BIN` in the plugin dashboard when the defaults do not fit.
