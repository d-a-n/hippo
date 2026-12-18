# Hippo for Oh My Pi (OMP)

Long-term agent memory for [OMP](https://omp.sh).

## Requirements

`hippo` on `PATH` and the daemon on `http://127.0.0.1:8765` (`brew install hippo` starts it; otherwise `hippo serve`). Vault: `~/.hippo/vault`.

## Install

```bash
omp plugin marketplace add d-a-n/hippo
omp plugin install hippo@hippo
```

Or:

```bash
hippo install-agent omp --apply
# or link a checkout:
omp plugin install ./plugins/omp
```

## What you get

| Piece | Role |
|-------|------|
| Extension | Session brief + episode capture |
| MCP | `hippo mcp-bridge` memory tools |
| Skills | Retrieval / record routing + status |
