# Quick start

Install the binary, create a vault, start the daemon, then recall or record through REST or MCP.

## Install

### Homebrew (macOS / Linux)

```bash
brew tap d-a-n/hippo https://github.com/d-a-n/hippo
brew trust d-a-n/hippo   # required on Homebrew with tap trust enabled
brew install hippo
```

### From source

```bash
# requires Rust 1.99+
cargo install --locked --path crates/memory-cli
```

## Create a vault and serve

```bash
hippo init ./memory-vault
hippo serve --vault ./memory-vault
```

The daemon listens on `127.0.0.1:8765` by default (REST under `/api/v1`, MCP at `/mcp`).

Optional config:

```bash
cp hippo.example.toml hippo.toml
# edit vault path, LLM keys, auth_token, …
```

Environment overrides use the `HIPPO_*` prefix (see [Configuration](reference/config.md)).

## First recall

With the daemon running:

```bash
curl -s http://127.0.0.1:8765/healthz
curl -s -X POST http://127.0.0.1:8765/api/v1/recall \
  -H 'content-type: application/json' \
  -d '{"query":"what did we decide about auth?","k":5}'
```

Record a decision:

```bash
curl -s -X POST http://127.0.0.1:8765/api/v1/memories \
  -H 'content-type: application/json' \
  -d '{
    "label":"decision",
    "name":"use-bearer-auth",
    "title":"Use bearer tokens for the daemon",
    "body":"Local agents send Authorization: Bearer … when auth_token is set.",
    "project":"hippo"
  }'
```

## Wire an agent

Install a marketplace plugin or run `hippo install-agent <name> --apply`, then keep `hippo serve` running. See [Integration](guides/integration.md) and the [plugins README](https://github.com/d-a-n/hippo/blob/main/plugins/README.md).

## Where the vault lives

By default notes live under `./memory-vault` (or `vault.path` in `hippo.toml`). RelateDB’s sidecar index is under `.relate/` inside that directory. Treat the Markdown files as the source of truth and commit them with Git when you enable `[git]`.
