# Concepts

Hippo turns short-lived agent context into durable memory. The building blocks are the Markdown vault, episodes vs distilled memories, bi-temporal supersede, hybrid recall, and dreaming.

## Architecture

```mermaid
flowchart TB
  agents["Coding agents / hooks / bots"]
  daemon["hippo daemon<br/>REST · MCP · dream"]
  vault["RelateDB Markdown vault<br/>Git-tracked .md + .relate/ sidecar"]
  agents --> daemon
  daemon --> vault
```

| Layer | Role |
|-------|------|
| **Episodes** | Raw Slack threads, coding sessions, manual notes |
| **Memories** | Distilled `Decision`, `Architecture`, `Gotcha`, `Standard`, `Fact` nodes |
| **Dreaming** | Distill → merge → staleness cleanup while idle |
| **Recall** | Hybrid WRRF search with authority boosts and `as_of` time-travel |

## Vault as source of truth

Every durable fact is a Markdown note in the vault. The default directory is `~/.hippo/vault` (override with `vault.path`, `HIPPO_VAULT`, or `--vault`). Settings live in `~/.hippo/hippo.toml` next to that vault (`--config`, `HIPPO_CONFIG`, or `HIPPO_*` environment variables override them). The graph index is a sidecar; if you rebuild or migrate, the `.md` files remain authoritative. Enable `[git]` to checkpoint and sync the vault like any other repo.

## Episodes vs memories

```mermaid
flowchart LR
  episode["Episode<br/>raw transcript"]
  memory["Memory<br/>Decision / Gotcha / …"]
  episode -->|"distill / record"| memory
  memory -->|"supersedes"| older["Older memory"]
```

- **Episodes** capture what happened (session end hooks, Slack, manual ingest). They are idempotent on `idempotency_key`.
- **Memories** are the curated layer agents should prefer on recall. Record them explicitly via REST/MCP, or let dreaming distill episodes when LLM credentials are configured.

## Labels

Common memory labels:

- `decision` — choices and their grounds
- `architecture` — structure and data flow for a project
- `gotcha` — symptom, root cause, fix
- `standard` — team conventions that must be followed
- `fact` — durable facts that are not decisions

Supporting labels (`person`, `project`, `topic`, `episode`) organize the graph.

## Bi-temporal supersede

Memories are not deleted when they go stale. A newer write sets `supersedes` (and optional `supersede_reason`); the older node becomes `superseded` but remains queryable with `include_superseded` or `as_of` time-travel on recall.

## Hybrid recall

```mermaid
flowchart LR
  q["Query"]
  ft["Full-text BM25"]
  vec["Vector search"]
  fuse["WRRF fusion<br/>+ authority boost"]
  hits["Ranked hits<br/>optional LLM answer"]
  q --> ft
  q --> vec
  ft --> fuse
  vec --> fuse
  fuse --> hits
```

Weights live under `[retrieval]` in config. Pinned memories get an authority boost. Set `answer: true` to synthesize a short reply from the chat model.

## Dreaming

```mermaid
flowchart TB
  idle["Daemon idle window"]
  cluster["Cluster related episodes / memories"]
  distill["Distill episodes"]
  merge["Merge near-duplicates"]
  clean["Supersede contradictions<br/>compact old episodes"]
  idle --> cluster --> distill --> merge --> clean
```

Dreaming is non-destructive: it writes new memories and supersessions rather than rewriting history silently. Run `hippo dream --dry-run` to preview. Background dreaming is off until `dream.enabled = true` and an LLM is configured.
