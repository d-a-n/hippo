# Usage guide

Day-to-day CLI workflows once Hippo is installed. Full flag reference: [CLI](../reference/cli.md).

## Service and serve

A Homebrew install runs Hippo as a login service against `~/.hippo/vault`:

```bash
brew services restart hippo
brew services stop hippo
```

Logs: `$(brew --prefix)/var/log/hippo.log`.

From a source install, or to run in the foreground:

```bash
hippo serve
# or: hippo serve --bind 127.0.0.1:8765
# custom directory: hippo init ./memory-vault && hippo serve --vault ./memory-vault
```

With no `--vault` and no `HIPPO_VAULT`, the daemon uses `~/.hippo/vault` and creates it when it is missing. `hippo status` and `hippo doctor` inspect the vault, config, and LLM wiring without starting a long-lived process.

## Configuration

Hippo reads `~/.hippo/hippo.toml` when that file exists. It sits beside the default vault, so the same file is used no matter where you start the process.

```bash
mkdir -p ~/.hippo
cp hippo.example.toml ~/.hippo/hippo.toml
```

Pass `--config /path/to/hippo.toml` or `HIPPO_CONFIG` to use another file. Common env overrides: `HIPPO_VAULT`, `HIPPO_BIND`, `HIPPO_AUTH_TOKEN`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `HIPPO_VERBOSE`. See [Configuration](../reference/config.md).

## Verbose logs

To verify that Hippo and its LLM / vault / git calls are working, turn on verbose logging:

```toml
# in ~/.hippo/hippo.toml
[log]
verbose = true
```

Or set `HIPPO_VERBOSE=1`. Debug logs go to stderr and to `~/.hippo/logs/hippo.YYYY-MM-DD` (daily rotation, last 7 days kept). `RUST_LOG` still overrides the filter when set.

## Record and recall

Prefer MCP tools from an agent, or call REST while the daemon runs:

```bash
# recall
curl -s -X POST http://127.0.0.1:8765/api/v1/recall \
  -H 'content-type: application/json' \
  -d '{"query":"auth token","project":"hippo","k":8}'
# `project` returns only notes in that project.
# `as_of` is valid time; `as_of_recorded` is when the vault wrote the note.

# list decisions
curl -s 'http://127.0.0.1:8765/api/v1/decisions?project=hippo&limit=20'
```

Without the daemon, you can still run local vault ops:

```bash
hippo hook session-start --project hippo
hippo dream --dry-run
hippo sync --message "checkpoint"
```

Those commands use `~/.hippo/vault` unless you pass `--vault` or `HIPPO_VAULT`.

## Dream and sync

```bash
hippo dream --dry-run
hippo dream --max-clusters 4
hippo sync --message "after dream"
```

Enable `[git]` in config before expecting remote push. Dreaming with `auto_git_commit` commits after a successful pass when git is enabled.

## Agent plugins

```bash
# User-wide installs (every project on this machine):
hippo agent-plugins install cursor        # ~/.cursor
hippo agent-plugins install claude-code   # ~/.claude.json
hippo agent-plugins install all           # every supported agent
hippo agent-plugins uninstall cursor
hippo agent-plugins uninstall all
# marketplace installers: see plugins/README.md
```

Plugins expect the daemon on `127.0.0.1:8765` (`brew services` after a Homebrew install, or `hippo serve`). Details: [Integration](integration.md).

## Vault operations

```bash
hippo check
hippo hook doctor --transcript /path/to/session.jsonl
hippo reindex
hippo lint default
hippo purge hippo://default/decision/old-note
hippo merge ada grace
hippo backup ~/Backups/hippo-vault
hippo restore ~/Backups/hippo-vault
```

`purge` removes the note and leaves a tombstone on the change feed. The git history of the vault still contains the old text; rewriting that history is a manual git operation. `reindex` rebuilds gitignored `Chunk/` notes from episode segments. `lint` exits non-zero when a scope has a memory with no episode provenance or a contradiction link. `backup` and `restore` need the daemon stopped, because they open the vault.

A repo can pin its coding-agent scope with a `.hippo.toml` at the root:

```toml
scope = "code/github-com/acme/api"
```

Without that file, session hooks derive `code/<host>/<owner>/<repo>` from `origin`.

## Import from another project

Map that project's pages onto Hippo labels first, then post one NDJSON line per document:

```bash
hippo import documents pages.ndjson --source eve
```

Each line needs `scope`, `label`, `external_id`, and a `body` (or `segments` for an episode). Hippo upserts episodes on `(scope, external_id)` and revises memories when the body changes. `hippo import notes` and `POST /api/v1/import` stay the Hippo-to-Hippo change feed.

## Container

The repo `Dockerfile` builds the `hippo` binary and serves on `0.0.0.0:8765`. A non-loopback bind needs a token:

```bash
docker build -t hippo .
docker run --rm -p 8765:8765 -v hippo-vault:/data -e HIPPO_AUTH_TOKEN=secret hippo
```

## Offline eval

```bash
hippo eval --compare evals/baseline.json
```

CI runs the same offline harness. Use it as a regression gate when changing retrieval or vault templates.
