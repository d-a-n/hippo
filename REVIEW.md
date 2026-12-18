# Review rubric

CodeRabbit applies this file to the whole repository. `AGENTS.md` is the docs workflow. This file is what to flag in a pull request.

CI already enforces `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`. Do not repeat formatting or Clippy findings.

## Public contract

- A new or renamed REST route or MCP tool has a row in `crates/memory-server/src/catalogue.rs`. Schemas stay in `memory-core` and `memory-server::api`.
- A new or renamed route, MCP tool, CLI flag, config field, or `///` doc on those types regenerates `docs/reference/openapi.json`, `mcp.md`, `cli.md`, and `config.md` via `UPDATE_DOCS=1 cargo test --workspace`. Those files are not hand-edited.
- `site/` is build output and is not committed.

## Crate boundaries

Allowed workspace edges:

| Crate | May depend on |
| --- | --- |
| `memory-core` | nothing else in this workspace |
| `memory-store` | `memory-core` |
| `memory-llm` | `memory-core` |
| `memory-dream` | `memory-core`, `memory-store`, `memory-llm` |
| `memory-server` | `memory-core`, `memory-store`, `memory-llm`, `memory-dream` |
| `memory-eval` | `memory-core`, `memory-store`, `memory-llm`, `memory-dream` |
| `memory-cli` | any of the above |

Flag these moves:

- Axum, tower, or MCP server handling outside `crates/memory-server`. The CLI may start the server. It does not grow a second router.
- An LLM provider HTTP client outside `crates/memory-llm`. The CLI may call the local Hippo server.
- Vault or Cypher access outside `crates/memory-store`, except through the store API.
- Dream consolidation writes outside `crates/memory-dream`.
- A plugin under `plugins/` that reimplements recall, storage, or dreaming. Plugins call the local daemon.

## Slop in the diff

Flag changed code that:

- Comments by restating the next line.
- Adds a trait, wrapper, or error type with one implementor or one call site.
- Extracts a helper for a single caller.
- Refactors, renames, or edits code outside the pull request's purpose.
- Duplicates a function that already exists in the crate.
- Adds a feature flag, config knob, or public API with no caller.

Leave a comment that names the existing function or the smaller shape to use instead.
