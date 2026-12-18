# Quick start

Install Hippo, then recall or record through REST or MCP. A Homebrew install creates `~/.hippo/vault` and starts the daemon for you.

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

## Daemon

`brew install hippo` creates `~/.hippo/vault` and starts the daemon in the background. It restarts at login. Logs are in `$(brew --prefix)/var/log/hippo.log`.

```bash
brew services restart hippo
brew services stop hippo
```

From a source install, or to run it in the foreground:

```bash
hippo serve
```

That uses `~/.hippo/vault` and creates the directory when it is missing. Configuration is read from `~/.hippo/hippo.toml` when that file exists. The daemon listens on `127.0.0.1:8765` by default (REST under `/api/v1`, MCP at `/mcp`).

A different directory:

```bash
hippo init ./memory-vault
hippo serve --vault ./memory-vault
```

Optional config lives at `~/.hippo/hippo.toml`, beside the vault:

```bash
mkdir -p ~/.hippo
cp hippo.example.toml ~/.hippo/hippo.toml
# edit LLM keys, auth_token, …
```

`--config` / `HIPPO_CONFIG` select another file. Other `HIPPO_*` variables override fields in the file (see [Configuration](reference/config.md)). Set `HIPPO_VERBOSE=1` or `[log] verbose = true` to write debug logs to `~/.hippo/logs` (daily files, 7-day retention).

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

Install a marketplace plugin or run `hippo agent-plugins install <name>`. Plugins talk to the daemon on `127.0.0.1:8765` (already running after `brew install`, or start it with `hippo serve`). See [Integration](guides/integration.md) and the [plugins README](https://github.com/d-a-n/hippo/blob/main/plugins/README.md).

## Where the vault lives

By default notes live under `~/.hippo/vault` (or `vault.path` / `HIPPO_VAULT`). Configuration, when you add it, is `~/.hippo/hippo.toml` in that same directory. RelateDB’s sidecar index is under `.relate/` inside the vault. Treat the Markdown files as the source of truth and commit them with Git when you enable `[git]`.
