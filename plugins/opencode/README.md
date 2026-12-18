# Hippo for OpenCode

Long-term agent memory for [OpenCode](https://opencode.ai).

## Requirements

`hippo` on `PATH` and the daemon on `http://127.0.0.1:8765` (`brew install hippo` starts it; otherwise `hippo serve`). Vault: `~/.hippo/vault`.

## Install

User-wide (all projects):

```bash
hippo agent-plugins install opencode
```

Merges MCP into `~/.config/opencode/opencode.json` and copies the plugin under
`~/.config/opencode/plugins/hippo`.

Or add the plugin from a checkout:

```bash
opencode plugin add "$(pwd)/plugins/opencode"
```

Or merge MCP only into your global `opencode.json`:

```json
{
  "mcp": {
    "servers": {
      "hippo": {
        "type": "local",
        "command": ["hippo", "mcp-bridge", "--url", "http://127.0.0.1:8765"]
      }
    }
  }
}
```

## What you get

| Piece | Role |
|-------|------|
| Plugin | MCP injection + session start brief / end capture |
| Skills | Retrieval / record routing + status |

Override with `HIPPO_URL` / `HIPPO_BIN`.
