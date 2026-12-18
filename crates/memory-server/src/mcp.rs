//! Minimal hand-rolled MCP (streamable HTTP, JSON responses only).
//!
//! `POST /mcp` accepts a single JSON-RPC 2.0 message (or a batch) and supports
//! `initialize`, `ping`, `tools/list` and `tools/call`. Tools map to the same
//! operations as the REST API via [`crate::catalogue`].

use crate::api::{
    split_scopes, CypherBody, EpisodeLookup, FeedbackBody, GetNodeQuery, LinkBody, NeighborQuery,
    ProjectLimitQuery, SyncBody, TimelineParams,
};
use crate::catalogue;
use crate::ops::{default_since, tool_allowed};
use crate::AppState;
use axum::{extract::State, http::StatusCode, response::IntoResponse, response::Response, Json};
use memory_core::{
    DreamRequest, EpisodeInput, Error, MemoryWrite, NodeLabel, RecallQuery, Result, TimelineQuery,
};
use serde_json::{json, Value};
use std::time::Instant;

pub const PROTOCOL_VERSION: &str = "2025-03-26";

/// Tool catalogue returned by `tools/list` (generated from [`catalogue::operations`]).
pub fn tools() -> Value {
    catalogue::mcp_tools()
}

fn visible_tools() -> Value {
    match tools() {
        Value::Array(tools) => Value::Array(
            tools
                .into_iter()
                .filter(|tool| {
                    tool.get("name")
                        .and_then(|name| name.as_str())
                        .is_some_and(crate::ops::tool_allowed)
                })
                .collect(),
        ),
        other => other,
    }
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
        "memory_decisions" => {
            let q: ProjectLimitQuery = serde_json::from_value(args)?;
            Ok(serde_json::to_value(
                state
                    .list_label(
                        NodeLabel::Decision,
                        q.project,
                        split_scopes(q.scopes),
                        q.limit.unwrap_or(20),
                    )
                    .await?,
            )?)
        }
        "memory_gotchas" => {
            let q: ProjectLimitQuery = serde_json::from_value(args)?;
            Ok(serde_json::to_value(
                state
                    .list_label(
                        NodeLabel::Gotcha,
                        q.project,
                        split_scopes(q.scopes),
                        q.limit.unwrap_or(50),
                    )
                    .await?,
            )?)
        }
        "memory_standards" => {
            let q: ProjectLimitQuery = serde_json::from_value(args)?;
            Ok(serde_json::to_value(
                state
                    .list_label(
                        NodeLabel::Standard,
                        q.project,
                        split_scopes(q.scopes),
                        q.limit.unwrap_or(50),
                    )
                    .await?,
            )?)
        }
        "memory_timeline" => {
            let p: TimelineParams = serde_json::from_value(args)?;
            let q = TimelineQuery {
                since: p.since.unwrap_or_else(default_since),
                until: p.until,
                project: p.project,
                scopes: split_scopes(p.scopes),
                limit: p.limit.unwrap_or(50),
            };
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
            Ok(serde_json::to_value(state.write_memory(mem).await?)?)
        }
        "memory_ingest_episode" => {
            let mut a = args.clone();
            if a.get("source").is_none() {
                a["source"] = json!("coding_agent");
            }
            let ep: EpisodeInput = serde_json::from_value(a)?;
            Ok(serde_json::to_value(state.ingest_episode(ep).await?)?)
        }
        "memory_get_node" | "memory_get" => {
            let q: GetNodeQuery = serde_json::from_value(args)?;
            let label = match q.label.as_deref() {
                Some(label) if !label.is_empty() => {
                    Some(parse_label(&json!(label))?.as_str().to_string())
                }
                _ => None,
            };
            state
                .get_node(q.id, label, q.name, q.scope, q.revision)
                .await
        }
        "memory_episode_get" => {
            let q: EpisodeLookup = serde_json::from_value(args)?;
            Ok(serde_json::to_value(
                state.read_episode(q.id, q.scope, q.external_id).await?,
            )?)
        }
        "memory_link" => {
            let body: LinkBody = serde_json::from_value(args)?;
            state
                .link_nodes(body.from, body.to, body.rel, body.segment_keys, body.url)
                .await?;
            Ok(json!({"ok": true}))
        }
        "memory_dream" => {
            let req: DreamRequest = serde_json::from_value(args)?;
            Ok(serde_json::to_value(state.dream(req).await?)?)
        }
        "memory_sync" => {
            let body: SyncBody = serde_json::from_value(args)?;
            state.sync(body.message).await
        }
        "memory_status" => Ok(serde_json::to_value(state.status().await?)?),
        "memory_neighbors" => {
            let q: NeighborQuery = serde_json::from_value(args)?;
            let depth = q.depth.unwrap_or(1) as usize;
            let neighbors = state.neighbors(q.id, depth).await?;
            Ok(json!({"neighbors": neighbors}))
        }
        "memory_feedback" => {
            let body: FeedbackBody = serde_json::from_value(args)?;
            state.feedback(body.id, body.signal).await?;
            Ok(json!({"ok": true}))
        }
        "memory_cypher_read" => {
            let body: CypherBody = serde_json::from_value(args)?;
            state.cypher_read(body.statement, body.parameters).await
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
    let started = Instant::now();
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
    let mut tool_name: Option<String> = None;
    let mut is_error = false;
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
        "tools/list" => rpc_ok(id, json!({"tools": visible_tools()})),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            tool_name = Some(name.to_string());
            if name.is_empty() {
                is_error = true;
                rpc_error(id, -32602, "missing tool name")
            } else if !tool_allowed(name) {
                is_error = true;
                rpc_error(id, -32602, "forbidden")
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
                        is_error = true;
                        rpc_error(id, -32602, m)
                    }
                    Err(e) => {
                        is_error = true;
                        rpc_ok(
                            id,
                            json!({
                                "content": [{"type": "text", "text": e.to_string()}],
                                "isError": true,
                                "code": e.code(),
                            }),
                        )
                    }
                }
            }
        }
        _ => {
            is_error = true;
            rpc_error(id, -32601, format!("method not found: {method}"))
        }
    };
    tracing::debug!(
        %method,
        tool = tool_name.as_deref().unwrap_or(""),
        is_error,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "mcp request"
    );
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
