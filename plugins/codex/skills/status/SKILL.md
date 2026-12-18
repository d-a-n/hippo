---
name: status
description: Check whether Hippo is reachable and healthy. Run after install or when memory tools fail.
disable-model-invocation: true
---

# Hippo status

Report only — do not change files or settings.

1. Run `hippo --version`. If missing, say the binary is not installed / not on `PATH` and point to https://github.com/d-a-n/hippo.
2. Run `hippo doctor`.
3. Optionally `curl -s http://127.0.0.1:8765/healthz` (or the configured server URL).

Summarize: binary present, vault open, LLM/embed configured, daemon health.
