# Agent notes — documentation

Keep the manual honest when you change Hippo’s public surface.

## Generated reference (never hand-edit)

Do **not** edit these by hand, and never commit `site/`:

- `docs/reference/openapi.json`
- `docs/reference/mcp.md`
- `docs/reference/cli.md`
- `docs/reference/config.md`

After changing a route, MCP tool, CLI flag, config field, or a `///` doc comment on those types:

```bash
UPDATE_DOCS=1 cargo test --workspace
```

Commit the regenerated files. New public fields need a `///` line — that text is what users see in Scalar and the MCP pages.

Preview the site with `mkdocs serve` (see `docs/requirements.txt`). The live site updates only when `main` builds.

## Hand-written guides

| If you change… | Update… |
|----------------|---------|
| Install or first-run steps | `README.md` quick start **and** `docs/quickstart.md` |
| Recall, dreaming, supersede, vault layout, or hook behavior | `docs/concepts.md` (and its Mermaid diagrams) |
| Plugin wiring, auth, or MCP transport | `docs/guides/integration.md`; also `plugins/README.md` when install steps change |
| Day-to-day CLI workflows | `docs/guides/usage.md` |
| Discoverable settings | `hippo.example.toml` **and** the config field’s `///` doc |

`docs/reference/api.md` only embeds Scalar; leave it alone unless the embed itself breaks.

## Contract catalogue

Public REST + MCP operations live in `crates/memory-server/src/catalogue.rs`. Adding an endpoint or tool means adding a catalogue row (and the handler / `call_tool` arm). Schemas come from the shared Rust types in `memory-core` and `memory-server::api`.
