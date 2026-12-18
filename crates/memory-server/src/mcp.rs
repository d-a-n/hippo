//! Minimal hand-rolled MCP (streamable HTTP, JSON responses only).
//!
//! `POST /mcp` accepts a single JSON-RPC 2.0 message (or a batch) and supports
//! `initialize`, `ping`, `tools/list` and `tools/call`. Tools map to the same
//! operations as the REST API.
//!
//! Tools: memory_recall, memory_decisions, memory_timeline, memory_architecture,
//! memory_gotchas, memory_standards, memory_record, memory_ingest_episode,
//! memory_get_node, memory_dream, memory_sync, memory_cypher_read.

use crate::ops::default_since;
use crate::AppState;
use axum::{extract::State, http::StatusCode, response::IntoResponse, response::Response, Json};
use memory_core::{
    DreamRequest, EpisodeInput, Error, MemoryWrite, NodeLabel, RecallQuery, Result, TimelineQuery,
};
use serde_json::{json, Value};

pub const PROTOCOL_VERSION: &str = "2025-03-26";

/// Static tool catalogue returned by `tools/list`.
pub fn tools() -> Value {
    let project = json!({"type": "string", "description": "Project slug"});
    let limit = json!({"type": "integer", "minimum": 1, "maximum": 200});
    json!([
        {
            "name": "memory_recall",
            "description": "Hybrid (full-text + vector) recall over decisions, architecture, gotchas, standards and facts.",
            "inputSchema": {"type": "object", "required": ["query"], "properties": {
                "query": {"type": "string"},
                "k": {"type": "integer", "default": 8},
                "project": project,
                "labels": {"type": "array", "items": {"type": "string", "enum": ["decision","architecture","gotcha","standard","fact","episode"]}},
                "include_superseded": {"type": "boolean"},
                "answer": {"type": "boolean", "description": "Synthesize an answer with the chat model"}
            }}
        },
        {
            "name": "memory_decisions",
            "description": "List active decisions, newest first.",
            "inputSchema": {"type": "object", "properties": {"project": project, "limit": limit}}
        },
        {
            "name": "memory_timeline",
            "description": "Chronological episodes, decisions, gotchas and architecture changes.",
            "inputSchema": {"type": "object", "properties": {
                "since": {"type": "string", "format": "date-time"},
                "until": {"type": "string", "format": "date-time"},
                "project": project, "limit": limit
            }}
        },
        {
            "name": "memory_architecture",
            "description": "Active architecture notes for a project.",
            "inputSchema": {"type": "object", "required": ["project"], "properties": {"project": project}}
        },
        {
            "name": "memory_gotchas",
            "description": "Known pitfalls (symptom, root cause, fix).",
            "inputSchema": {"type": "object", "properties": {"project": project, "limit": limit}}
        },
        {
            "name": "memory_standards",
            "description": "Team standards and conventions that must be followed.",
            "inputSchema": {"type": "object", "properties": {"project": project, "limit": limit}}
        },
        {
            "name": "memory_record",
            "description": "Record a Decision, Architecture, Gotcha, Standard or Fact. Use `supersedes` to replace an older memory.",
            "inputSchema": {"type": "object", "required": ["label", "name"], "properties": {
                "label": {"type": "string", "enum": ["decision","architecture","gotcha","standard","fact"]},
                "name": {"type": "string"}, "title": {"type": "string"}, "body": {"type": "string"},
                "sections": {"type": "object", "additionalProperties": {"type": "string"}},
                "project": project,
                "topics": {"type": "array", "items": {"type": "string"}},
                "from_episode": {"type": "string"},
                "supersedes": {"type": "string"},
                "supersede_reason": {"type": "string"},
                "pinned": {"type": "boolean"}
            }}
        },
        {
            "name": "memory_ingest_episode",
            "description": "Store a raw episode (session transcript, summary, chat thread). Idempotent on idempotency_key.",
            "inputSchema": {"type": "object", "required": ["idempotency_key", "body"], "properties": {
                "idempotency_key": {"type": "string"},
                "source": {"type": "string", "enum": ["coding_agent","slack","manual"], "default": "coding_agent"},
                "body": {"type": "string"}, "summary": {"type": "string"},
                "agent": {"type": "string"}, "project": project, "author": {"type": "string"},
                "topics": {"type": "array", "items": {"type": "string"}}
            }}
        },
        {
            "name": "memory_get_node",
            "description": "Fetch a single node by label and name.",
            "inputSchema": {"type": "object", "required": ["label", "name"], "properties": {
                "label": {"type": "string"}, "name": {"type": "string"}
            }}
        },
        {
            "name": "memory_dream",
            "description": "Run a consolidation (dream) pass. Use dry_run to preview.",
            "inputSchema": {"type": "object", "properties": {
                "dry_run": {"type": "boolean"}, "max_clusters": {"type": "integer"}
            }}
        },
        {
            "name": "memory_sync",
            "description": "Checkpoint the vault and sync with the git remote.",
            "inputSchema": {"type": "object", "properties": {"message": {"type": "string"}}}
        },
        {
            "name": "memory_cypher_read",
            "description": "Run a read-only Cypher query against the memory graph.",
            "inputSchema": {"type": "object", "required": ["statement"], "properties": {
                "statement": {"type": "string"},
                "parameters": {"type": "object"}
            }}
        }
    ])
}

fn parse_label(v: &Value) -> Result<NodeLabel> {
    let s = v
        .as_str()
        .ok_or_else(|| Error::Validation("label must be a string".into()))?;
    let mut c = s.chars();
    let cap = c
        .next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default();
    NodeLabel::parse(&cap).ok_or_else(|| Error::Validation(format!("unknown label: {s}")))
}

fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

fn arg_limit(args: &Value, default: usize) -> usize {
    args.get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(default)
}

/// Execute a tool; the result is any JSON value (rendered as text content).
pub async fn call_tool(state: &AppState, name: &str, args: Value) -> Result<Value> {
    let args = if args.is_null() { json!({}) } else { args };
    match name {
        "memory_recall" => {
            let mut a = args.clone();
            if let Some(labels) = a.get("labels").and_then(|l| l.as_array()) {
                let parsed: Result<Vec<NodeLabel>> = labels.iter().map(parse_label).collect();
                let parsed = parsed?;
                a["labels"] = serde_json::to_value(parsed)?;
            }
            let q: RecallQuery = serde_json::from_value(a)?;
            Ok(serde_json::to_value(state.recall(q).await?)?)
        }
        "memory_decisions" => Ok(serde_json::to_value(
            state
                .list_label(
                    NodeLabel::Decision,
                    arg_str(&args, "project"),
                    arg_limit(&args, 20),
                )
                .await?,
        )?),
        "memory_gotchas" => Ok(serde_json::to_value(
            state
                .list_label(
                    NodeLabel::Gotcha,
                    arg_str(&args, "project"),
                    arg_limit(&args, 50),
                )
                .await?,
        )?),
        "memory_standards" => Ok(serde_json::to_value(
            state
                .list_label(
                    NodeLabel::Standard,
                    arg_str(&args, "project"),
                    arg_limit(&args, 50),
                )
                .await?,
        )?),
        "memory_timeline" => {
            let mut a = args.clone();
            if a.get("since").is_none_or(Value::is_null) {
                a["since"] = json!(default_since());
            }
            let q: TimelineQuery = serde_json::from_value(a)?;
            Ok(serde_json::to_value(state.timeline(q).await?)?)
        }
        "memory_architecture" => {
            let project = arg_str(&args, "project")
                .ok_or_else(|| Error::Validation("project is required".into()))?;
            Ok(serde_json::to_value(state.architecture(project).await?)?)
        }
        "memory_record" => {
            let mut a = args.clone();
            a["label"] = serde_json::to_value(parse_label(&args["label"])?)?;
            let mem: MemoryWrite = serde_json::from_value(a)?;
            let name = state.write_memory(mem).await?;
            Ok(json!({"name": name}))
        }
        "memory_ingest_episode" => {
            let mut a = args.clone();
            if a.get("source").is_none() {
                a["source"] = json!("coding_agent");
            }
            let ep: EpisodeInput = serde_json::from_value(a)?;
            let name = state.ingest_episode(ep).await?;
            Ok(json!({"episode": name}))
        }
        "memory_get_node" => {
            let label = arg_str(&args, "label")
                .ok_or_else(|| Error::Validation("label is required".into()))?;
            let label = parse_label(&json!(label))?.as_str().to_string();
            let name = arg_str(&args, "name")
                .ok_or_else(|| Error::Validation("name is required".into()))?;
            state.get_node(label, name).await
        }
        "memory_dream" => {
            let req: DreamRequest = serde_json::from_value(args)?;
            Ok(serde_json::to_value(state.dream(req).await?)?)
        }
        "memory_sync" => state.sync(arg_str(&args, "message")).await,
        "memory_cypher_read" => {
            let statement = arg_str(&args, "statement")
                .ok_or_else(|| Error::Validation("statement is required".into()))?;
            let params = args
                .get("parameters")
                .and_then(|p| p.as_object())
                .cloned()
                .unwrap_or_default();
            state.cypher_read(statement, params).await
        }
        other => Err(Error::NotFound(format!("unknown tool: {other}"))),
    }
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// Handle one JSON-RPC message. Returns `None` for notifications.
pub async fn handle_message(state: &AppState, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    // Notifications carry no id.
    let Some(id) = id else {
        tracing::debug!(%method, "mcp notification");
        return None;
    };
    if msg.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") || method.is_empty() {
        return Some(rpc_error(id, -32600, "invalid request"));
    }
    let out = match method.as_str() {
        "initialize" => rpc_ok(
            id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "hippo", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Long-term memory: recall before deciding, record decisions/gotchas/standards after."
            }),
        ),
        "ping" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, json!({"tools": tools()})),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            if name.is_empty() {
                rpc_error(id, -32602, "missing tool name")
            } else {
                match call_tool(state, name, args).await {
                    Ok(v) => {
                        let text =
                            serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string());
                        rpc_ok(
                            id,
                            json!({"content": [{"type": "text", "text": text}], "isError": false}),
                        )
                    }
                    Err(Error::NotFound(m)) if m.starts_with("unknown tool") => {
                        rpc_error(id, -32602, m)
                    }
                    Err(e) => rpc_ok(
                        id,
                        json!({"content": [{"type": "text", "text": e.to_string()}], "isError": true}),
                    ),
                }
            }
        }
        _ => rpc_error(id, -32601, format!("method not found: {method}")),
    };
    Some(out)
}

/// `POST /mcp`
pub async fn mcp_handler(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    if !state.coordinator.config().server.mcp_enabled {
        return (StatusCode::NOT_FOUND, "mcp disabled").into_response();
    }
    match body {
        Value::Array(items) => {
            let mut out = Vec::new();
            for m in items {
                if let Some(r) = handle_message(&state, m).await {
                    out.push(r);
                }
            }
            if out.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                Json(Value::Array(out)).into_response()
            }
        }
        other => match handle_message(&state, other).await {
            Some(r) => Json(r).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

/// `GET /mcp` — SSE stream is not supported by this stub.
pub async fn mcp_get() -> impl IntoResponse {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [("allow", "POST")],
        "SSE not supported; use POST",
    )
}
