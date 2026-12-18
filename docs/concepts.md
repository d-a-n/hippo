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

- **Episodes** capture what happened (session end hooks, Slack, manual ingest). One episode is one note. Slack threads and session turns are segment anchors inside that note, upserted on `(scope, external_id)`. Appending a segment key that is already there does nothing. Episodes update in place; they are evidence, not a belief chain.
- **Memories** are the curated layer agents should prefer on recall. Record them explicitly via REST/MCP, or let dreaming distill episodes when LLM credentials are configured. A content change writes the next revision, closes the previous note, and links `SUPERSEDES`. The same text is idempotent. `expected_revision` is a compare-and-swap.

## Scopes

A scope is a node, not a directory. Notes keep Relate's `Label/<file>.md` layout. The file key includes the scope (`default__hippo__retry-policy`) because a name is unique per label. The public id does not:

`hippo://default/hippo/decision/retry-policy`

A closed revision adds `@3`. The scope note itself is `hippo://scopes/default/hippo`. Scope paths are slash-separated. `slack/*` matches one trailing segment. `code/**` matches zero or more segments under `code` (including `code` itself and `code/github-com/acme/api`). `*` matches every scope. Prefer `/**` for grants over trees whose depth varies (coding scopes from git remotes are four segments). A scoped recall does not return notes that have no scope.

Two scopes may use the same slug. Recall takes `scopes`, `sources`, and `tags` in addition to the project filter. Hits carry `id`, `scope`, `revision`, and citations back to episode segments.

## Sensitivity and audience

Every episode and memory has a sensitivity (`public`, `internal`, `private`, `restricted`) and an audience of identity strings. A missing sensitivity is `internal`. A new scope starts at `internal`. Extraction copies the most restrictive sensitivity and the union of the audiences. Lowering that rank requires the `curate` capability.

Recall takes `for_audience` and `max_sensitivity`. Public and internal notes pass when they are at or under the ceiling. Private and restricted notes also require every requested identity to be in the note's audience. When `for_audience` is set and `max_sensitivity` is omitted, the ceiling is `private`, so restricted notes stay out. A token's own `max_sensitivity` clamps the request. A get of a note the caller cannot see is a not-found.

Responses carry `trust: "untrusted"`. The stored text stays plain. Fence markers belong at the model boundary, not in the API body.

## Redaction and tokens

Before text is stored, embedded, or sent to a model, Hippo replaces common token shapes with `<redacted:kind>`. The write result reports how many replacements it made. Extra patterns live in `[redaction]`.

Named tokens live in `[[server.tokens]]` as SHA-256 hashes. Each token has capabilities (`read`, `ingest`, `record`, `feedback`, `curate`, `admin`), read and write scope globs, and a sensitivity ceiling. Set `require_audience = true` on a colleague-facing token so recall rejects calls without `for_audience` (or an `X-Hippo-Audience` header from a trusted client). The header intersects with any model-supplied audience and never widens it. `server.auth_token` remains a plaintext admin bearer. The daemon re-reads the token list when the config file changes. `tools/list` hides tools the token cannot call. Loopback with no token configured stays an admin session. `hippo token create` prints a secret once and the config block that stores its hash.

## Change feed and replicas

Each write takes the next `changeSeq` from a vault meta note and copies it onto the note. `GET /api/v1/changes?since=` returns that order: `upsert`, `close`, or `delete`. A delete stays on the feed as a tombstone with no body. `GET /api/v1/export` returns the same order with the note bodies. `POST /api/v1/import` skips a note that is already stored at the same id, revision, and op. `hippo export` writes NDJSON. `hippo import notes` reads it.

`server.replica` is this vault's id. A scope's `owner` is the replica allowed to write it. A different replica gets `not_owner`. An empty owner, or an empty replica id, leaves local writes open. `hippo replicate --from <url> --scopes 'slack/*'` pulls the remote export and applies it. Git sync remains the backup path for a single vault.

Another project imports through `POST /api/v1/import/documents` or `hippo import documents`. The caller maps its own kinds onto Hippo labels and posts `scope`, `label`, `external_id`, and a body. Hippo does not learn that project's folder names. Episodes upsert on `(scope, external_id)`. Memories use the external id as the slug and write a new revision when the body changes. The batch `source` string is stored on each note as provenance.

## Labels

Common memory labels:

- `decision` — choices and their grounds
- `architecture` — structure and data flow for a project
- `gotcha` — symptom, root cause, fix
- `standard` — team conventions that must be followed
- `fact` — durable facts that are not decisions
- `concept` — a named idea, including pages imported from another project

Supporting labels (`person`, `project`, `topic`, `episode`) organize the graph. `Chunk` notes are derived from episode segments by `hippo reindex`. The `Chunk/` folder is gitignored. Recall of new segment text uses full-text search on the episode body.

## Bi-temporal supersede

Memories are not deleted when they go stale. A newer write sets `supersedes` (and optional `supersede_reason`); the older node becomes `superseded` and keeps its place in the graph.

Recall without a time argument returns what the vault currently believes (`closedAt` is empty, `status` is not `archived`, and `expiresAt` is empty or still in the future). `archived` hides a note from that view and is distinct from closing it. `as_of` selects the version whose valid time contains that instant (`validFrom` ≤ T < `validTo`). `as_of_recorded` selects what had been written by then (`recordedAt` ≤ T and `closedAt` is empty or later than T). `include_superseded` returns every version when neither time is set.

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

Weights live under `[retrieval]` in config. Full-text hits are merged across labels by BM25 score, vector hits by cosine, then combined with weighted reciprocal rank fusion (`rrf_constant`, `fulltext_weight`, `vector_weight`). Pinned memories and the labels in `authority_labels` (default: standard) are multiplied by `authority_boost`. An active note is not boosted on its own. When the query names a person linked to a hit, that hit gets a small extra multiplier. A `project` filter returns only notes in that project.

A write stores the note first and marks it unindexed. The embedding runs in the same process and flips `indexed` when it lands. `answer: true` asks the chat model to reply from the hits and copies their citations onto the response. When there are no hits, no chat model, or the excerpts do not support a reply, `answer` stays empty and `reason` is `insufficient_evidence`.

`memory_neighbors` walks ontology relationships from one note, at most three hops. `GET /api/v1/neighbors` is the same walk.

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

A scope's `extraction` is `server`, `client`, or `none`. The default is `server`. Dream distils only `server` scopes, copies the episode's scope onto the new memories, and never merges decisions across scopes. `client` and `none` episodes are marked consolidated so the queue drains, and the dream report says they were left for the caller. Eve sets `client` on `slack/*`.

## Coding sessions

A session hook upserts one episode. The idempotency key is the payload's session id, so a later session-end updates that same note. When the payload includes `transcript_path` (or `transcriptPath`), the hook reads that file and stores each JSONL turn as a segment. Scope comes from a repo `.hippo.toml` (`scope = "code/github-com/acme/api"`), then from `git remote get-url origin` normalized to `code/<host>/<owner>/<repo>`, then from a hash of the repo root, then from the directory name.

If the daemon is unreachable, every hook event — including session-start — writes the episode JSON under `~/.hippo/spool`. `hippo hook doctor` checks that a hook token is present, the vault is initialized, and an optional `--transcript` path exists.

## Lifecycle

`POST /api/v1/feedback` takes `useful`, `wrong`, or `stale` and needs the `feedback` capability. `wrong` and `stale` set `needsReview`. `memory_feedback` is the same call. `hippo lint <scope>` reports memories in that scope with no episode provenance, and contradiction links inside the scope.

`hippo purge <id>` deletes the note and writes a tombstone with no body, so the change feed still records the delete. The vault's git history still holds the previous text. Rewriting that history is a manual git operation.

`POST /api/v1/people/merge` archives the source person and sets `mergedInto`. The entity page is an ordinary `memory_get` of that person.

`/healthz` is a liveness probe. `/readyz` answers 200 when the vault can be queried and 503 when it cannot. Both are open. `hippo check` loads the config and runs the same validation as `hippo serve`. `hippo backup <dir>` checkpoints the vault and copies it. `hippo restore <dir>` copies a backup onto the vault path. Stop `hippo serve` before either command opens the vault.

A container runs the same binary. Build with `docker build -t hippo .` and start it with a token, because the image binds `0.0.0.0:8765`:

```bash
docker run --rm -p 8765:8765 -v hippo-vault:/data -e HIPPO_AUTH_TOKEN=secret hippo
```
