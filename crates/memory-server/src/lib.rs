//! REST + MCP + hooks server for Hippo.

pub mod mcp;
pub mod ops;

use axum::{
    extract::{Path, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use memory_core::{
    DreamReport, DreamRequest, EpisodeInput, Error, MemoryWrite, NodeLabel, RecallQuery, Result,
    TimelineQuery,
};
use memory_dream::{ActivityClock, DreamCancel, DreamEngine};
use memory_llm::LlmClient;
use memory_store::VaultCoordinator;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tower_http::{cors::CorsLayer, trace::TraceLayer};

#[derive(Clone)]
pub struct AppState {
    pub coordinator: Arc<VaultCoordinator>,
    pub llm: LlmClient,
    pub activity: Arc<ActivityClock>,
    pub dream: Arc<DreamEngine>,
    pub cancel: Arc<DreamCancel>,
}

impl AppState {
    /// Build state with a default dream engine wired to the coordinator and LLM.
    pub fn new(coordinator: Arc<VaultCoordinator>, llm: LlmClient) -> Self {
        let activity = Arc::new(ActivityClock::new());
        let cancel = Arc::new(DreamCancel::new());
        let dream = Arc::new(DreamEngine::new(coordinator.config().clone(), llm.clone()));
        Self {
            coordinator,
            llm,
            activity,
            dream,
            cancel,
        }
    }

    /// Record user/agent activity so background dreaming stays out of the way.
    pub(crate) fn touch(&self) {
        self.activity.touch();
    }

    pub(crate) async fn run_dream(&self, req: DreamRequest) -> Result<DreamReport> {
        self.cancel.reset();
        self.dream
            .run_coordinated(self.coordinator.as_ref(), req, self.cancel.as_ref())
            .await
    }
}

// ---------------------------------------------------------------- errors

pub struct ApiError(pub Error);

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        Self(e)
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        Self(Error::Validation(e.to_string()))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::Validation(_) | Error::Json(_) => StatusCode::BAD_REQUEST,
            Error::Conflict(_) => StatusCode::CONFLICT,
            Error::Locked => StatusCode::SERVICE_UNAVAILABLE,
            Error::Llm(_) => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        if status.is_server_error() {
            tracing::error!(error = %self.0, "request failed");
        }
        (status, Json(json!({"error": self.0.to_string()}))).into_response()
    }
}

type ApiResult<T> = std::result::Result<Json<T>, ApiError>;

// ---------------------------------------------------------------- query types

#[derive(Debug, Deserialize)]
struct ProjectLimit {
    project: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct TimelineParams {
    since: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
    project: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct CypherBody {
    statement: String,
    #[serde(default)]
    parameters: serde_json::Map<String, Value>,
}

#[derive(Debug, Default, Deserialize)]
struct SessionStartBody {
    #[serde(default)]
    project: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SyncBody {
    #[serde(default)]
    message: Option<String>,
}

// ---------------------------------------------------------------- handlers

async fn healthz() -> Json<Value> {
    Json(json!({"ok": true}))
}

async fn status(State(s): State<AppState>) -> ApiResult<memory_core::StatusResponse> {
    Ok(Json(s.status().await?))
}

async fn post_episode(State(s): State<AppState>, Json(ep): Json<EpisodeInput>) -> ApiResult<Value> {
    let name = s.ingest_episode(ep).await?;
    Ok(Json(json!({"episode": name})))
}

async fn post_memory(State(s): State<AppState>, Json(m): Json<MemoryWrite>) -> ApiResult<Value> {
    let name = s.write_memory(m).await?;
    Ok(Json(json!({"name": name})))
}

async fn post_recall(
    State(s): State<AppState>,
    Json(q): Json<RecallQuery>,
) -> ApiResult<memory_core::RecallResponse> {
    Ok(Json(s.recall(q).await?))
}

async fn get_decisions(
    State(s): State<AppState>,
    Query(p): Query<ProjectLimit>,
) -> ApiResult<Vec<memory_core::RecallHit>> {
    Ok(Json(
        s.list_label(NodeLabel::Decision, p.project, p.limit.unwrap_or(20))
            .await?,
    ))
}

async fn get_gotchas(
    State(s): State<AppState>,
    Query(p): Query<ProjectLimit>,
) -> ApiResult<Vec<memory_core::RecallHit>> {
    Ok(Json(
        s.list_label(NodeLabel::Gotcha, p.project, p.limit.unwrap_or(50))
            .await?,
    ))
}

async fn get_standards(
    State(s): State<AppState>,
    Query(p): Query<ProjectLimit>,
) -> ApiResult<Vec<memory_core::RecallHit>> {
    Ok(Json(
        s.list_label(NodeLabel::Standard, p.project, p.limit.unwrap_or(50))
            .await?,
    ))
}

async fn get_timeline(
    State(s): State<AppState>,
    Query(p): Query<TimelineParams>,
) -> ApiResult<Vec<memory_core::TimelineItem>> {
    let q = TimelineQuery {
        since: p.since.unwrap_or_else(ops::default_since),
        until: p.until,
        project: p.project,
        limit: p.limit.unwrap_or(50),
    };
    Ok(Json(s.timeline(q).await?))
}

async fn get_architecture(
    State(s): State<AppState>,
    Path(project): Path<String>,
) -> ApiResult<Vec<memory_core::RecallHit>> {
    Ok(Json(s.architecture(project).await?))
}

async fn post_cypher(State(s): State<AppState>, Json(b): Json<CypherBody>) -> ApiResult<Value> {
    Ok(Json(s.cypher_read(b.statement, b.parameters).await?))
}

async fn post_dream(
    State(s): State<AppState>,
    body: Option<Json<DreamRequest>>,
) -> ApiResult<DreamReport> {
    let req = body.map(|b| b.0).unwrap_or(DreamRequest {
        dry_run: false,
        max_clusters: None,
    });
    Ok(Json(s.dream(req).await?))
}

async fn post_sync(State(s): State<AppState>, body: Option<Json<SyncBody>>) -> ApiResult<Value> {
    let msg = body.and_then(|b| b.0.message);
    Ok(Json(s.sync(msg).await?))
}

async fn hook_session_start(
    State(s): State<AppState>,
    body: Option<Json<SessionStartBody>>,
) -> ApiResult<memory_core::SessionBrief> {
    let project = body.and_then(|b| b.0.project);
    Ok(Json(s.session_start(project).await?))
}

async fn hook_session_end(State(s): State<AppState>, Json(body): Json<Value>) -> ApiResult<Value> {
    Ok(Json(s.session_end(body).await?))
}

// ---------------------------------------------------------------- auth

async fn auth(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let Some(token) = s
        .coordinator
        .config()
        .server
        .auth_token
        .clone()
        .filter(|t| !t.is_empty())
    else {
        return next.run(req).await;
    };
    if req.uri().path() == "/healthz" {
        return next.run(req).await;
    }
    let supplied = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    if supplied.is_some_and(|t| constant_time_eq(t.as_bytes(), token.as_bytes())) {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({"error": "unauthorized"})),
        )
            .into_response()
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------------------------------------------------------------- router

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/status", get(status))
        .route("/episodes", post(post_episode))
        .route("/memories", post(post_memory))
        .route("/recall", post(post_recall))
        .route("/decisions", get(get_decisions))
        .route("/timeline", get(get_timeline))
        .route("/projects/{project}/architecture", get(get_architecture))
        .route("/gotchas", get(get_gotchas))
        .route("/standards", get(get_standards))
        .route("/query/cypher", post(post_cypher))
        .route("/dream", post(post_dream))
        .route("/sync", post(post_sync))
        .route("/hooks/session-start", post(hook_session_start))
        .route("/hooks/session-end", post(hook_session_end));

    Router::new()
        .route("/healthz", get(healthz))
        .nest("/api/v1", api)
        .route("/mcp", post(mcp::mcp_handler).get(mcp::mcp_get))
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Bind and serve until ctrl-c.
pub async fn serve(state: AppState, bind: &str) -> Result<()> {
    let app = router(state.clone());
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|e| Error::Other(format!("bind {bind}: {e}")))?;
    tracing::info!(%bind, "hippo listening");
    let cancel = state.cancel.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("shutdown requested");
            cancel.cancel();
        })
        .await
        .map_err(|e| Error::Other(format!("server error: {e}")))?;
    Ok(())
}
