---
name: hippo-record
description: "Write durable Hippo memories — decisions, architecture notes, gotchas, standards, facts — or ingest a session episode. Use when the user asks to remember something or after an important decision."
---

# Hippo record

Persist durable knowledge into the Hippo Markdown vault (Git-friendly).

## Tools

| Tool | When |
|------|------|
| `memory_record` | Create/update a Decision, Architecture, Gotcha, Standard, or Fact |
| `memory_ingest_episode` | Store a raw session / Slack / note episode |
| `memory_dream` | Trigger consolidation (dry-run first if unsure) |
| `memory_sync` | Checkpoint + optional git sync |

## Guidance

1. Prefer typed memories (`Decision` with grounds, `Gotcha` with symptom/fix) over dumping raw chat.
2. Use `supersedes` when replacing an older memory of the same slot — never delete history.
3. Link `project` and short `topics` so recall stays scoped.
4. Do not store secrets, tokens, or credentials in memory bodies.
