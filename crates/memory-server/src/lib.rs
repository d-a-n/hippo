//! REST + MCP + hooks server for Hippo.

pub mod api;
pub mod catalogue;
pub mod docs;
pub mod mcp;
pub mod ops;

use api::{
    split_scopes, ChangePage, ChangeParams, CypherBody, EpisodeLookup, ExportPage, ExportParams,
    FeedbackBody, GetNodeQuery, ImportBody, ImportDocumentsBody, LinkBody, LintQuery, LintReport,
    MergeBody, NeighborPage, NeighborQuery, ProjectLimitQuery, PurgeBody, ScopeQuery,
    SessionStartBody, SyncBody, TimelineParams,
};
use axum::{
    extract::{Path, Query, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use memory_core::{
    host_allowed, DocumentImportReport, DreamReport, DreamRequest, EpisodeInput, EpisodeRecord,
    EpisodeWriteResult, Error, ImportReport, MemoryWrite, NodeLabel, RecallQuery, RecordedMemory,
    Result, ScopeInfo, ScopeUpdate, TimelineQuery,
};
use memory_dream::{ActivityClock, DreamCancel, DreamEngine};
use memory_llm::LlmClient;
use memory_store::VaultCoordinator;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    trace::TraceLayer,
};

#[derive(Clone)]
pub struct AppState {
    pub coordinator: Arc<VaultCoordinator>,
    pub llm: LlmClient,
    pub activity: Arc<ActivityClock>,
    pub dream: Arc<DreamEngine>,
    pub cancel: Arc<DreamCancel>,
    config_path: Option<PathBuf>,
    auth_cache: Arc<Mutex<(Option<SystemTime>, memory_core::ServerConfig)>>,
}

impl AppState {
    /// Build state with a default dream engine wired to the coordinator and LLM.
    pub fn new(coordinator: Arc<VaultCoordinator>, llm: LlmClient) -> Self {
        let activity = Arc::new(ActivityClock::new());
        let cancel = Arc::new(DreamCancel::new());
        let dream = Arc::new(DreamEngine::new(coordinator.config().clone(), llm.clone()));
        let server = coordinator.config().server.clone();
        Self {
            coordinator,
            llm,
            activity,
            dream,
            cancel,
            config_path: None,
            auth_cache: Arc::new(Mutex::new((None, server))),
        }
    }

    /// Config file to re-read when its modification time changes. Tokens pick that up without a restart.
    pub fn set_config_path(&mut self, path: Option<PathBuf>) {
        self.config_path = path;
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
            Error::Forbidden(_) | Error::NotOwner(_) => StatusCode::FORBIDDEN,
            Error::Locked => StatusCode::SERVICE_UNAVAILABLE,
            Error::Llm(_) => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        if status.is_server_error() {
            tracing::error!(error = %self.0, "request failed");
        }
        (
            status,
            Json(json!({"error": self.0.to_string(), "code": self.0.code()})),
        )
            .into_response()
    }
}

type ApiResult<T> = std::result::Result<Json<T>, ApiError>;

// ---------------------------------------------------------------- handlers

async fn healthz() -> Json<Value> {
    Json(json!({"ok": true}))
}

async fn readyz(State(s): State<AppState>) -> Response {
    match s.ready().await {
        Ok(true) => (StatusCode::OK, Json(json!({"ready": true}))).into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"ready": false})),
        )
            .into_response(),
    }
}

async fn status(State(s): State<AppState>) -> ApiResult<memory_core::StatusResponse> {
    Ok(Json(s.status().await?))
}

async fn get_changes(
    State(s): State<AppState>,
    Query(q): Query<ChangeParams>,
) -> ApiResult<ChangePage> {
    let changes = s
        .changes(
            q.since.unwrap_or(0),
            split_scopes(q.scopes),
            q.limit.unwrap_or(200),
        )
        .await?;
    Ok(Json(ChangePage { changes }))
}

async fn get_export(
    State(s): State<AppState>,
    Query(q): Query<ExportParams>,
) -> ApiResult<ExportPage> {
    let notes = s
        .export_notes(
            q.since.unwrap_or(0),
            split_scopes(q.scopes),
            q.limit.unwrap_or(200),
        )
        .await?;
    Ok(Json(ExportPage { notes }))
}

async fn post_import(
    State(s): State<AppState>,
    Json(body): Json<ImportBody>,
) -> ApiResult<ImportReport> {
    Ok(Json(s.import_notes(body.notes, body.dry_run).await?))
}

async fn post_import_documents(
    State(s): State<AppState>,
    Json(body): Json<ImportDocumentsBody>,
) -> ApiResult<DocumentImportReport> {
    Ok(Json(
        s.import_documents(body.source, body.documents, body.dry_run)
            .await?,
    ))
}

async fn get_neighbors(
    State(s): State<AppState>,
    Query(q): Query<NeighborQuery>,
) -> ApiResult<NeighborPage> {
    let neighbors = s.neighbors(q.id, q.depth.unwrap_or(1) as usize).await?;
    Ok(Json(NeighborPage { neighbors }))
}

async fn post_feedback(
    State(s): State<AppState>,
    Json(body): Json<FeedbackBody>,
) -> ApiResult<Value> {
    s.feedback(body.id, body.signal).await?;
    Ok(Json(json!({"ok": true})))
}

async fn post_purge(State(s): State<AppState>, Json(body): Json<PurgeBody>) -> ApiResult<Value> {
    s.purge(body.id).await?;
    Ok(Json(json!({"ok": true})))
}

async fn get_lint(State(s): State<AppState>, Query(q): Query<LintQuery>) -> ApiResult<LintReport> {
    Ok(Json(LintReport {
        notes: s.lint(q.scope).await?,
    }))
}

async fn post_merge(State(s): State<AppState>, Json(body): Json<MergeBody>) -> ApiResult<Value> {
    s.merge_people(body.from, body.into).await?;
    Ok(Json(json!({"ok": true})))
}

async fn post_reindex(State(s): State<AppState>) -> ApiResult<Value> {
    let chunks = s.reindex().await?;
    Ok(Json(json!({"chunks": chunks})))
}

async fn get_scope(State(s): State<AppState>, Query(q): Query<ScopeQuery>) -> ApiResult<ScopeInfo> {
    Ok(Json(s.read_scope(q.scope).await?))
}

async fn post_scope(
    State(s): State<AppState>,
    Json(body): Json<ScopeUpdate>,
) -> ApiResult<ScopeInfo> {
    Ok(Json(s.update_scope(body).await?))
}

async fn post_episode(
    State(s): State<AppState>,
    Json(ep): Json<EpisodeInput>,
) -> ApiResult<EpisodeWriteResult> {
    Ok(Json(s.ingest_episode(ep).await?))
}

async fn post_memory(
    State(s): State<AppState>,
    Json(m): Json<MemoryWrite>,
) -> ApiResult<RecordedMemory> {
    Ok(Json(s.write_memory(m).await?))
}

async fn get_node(State(s): State<AppState>, Query(q): Query<GetNodeQuery>) -> ApiResult<Value> {
    Ok(Json(
        s.get_node(q.id, q.label, q.name, q.scope, q.revision)
            .await?,
    ))
}

async fn get_episode(
    State(s): State<AppState>,
    Query(q): Query<EpisodeLookup>,
) -> ApiResult<EpisodeRecord> {
    Ok(Json(s.read_episode(q.id, q.scope, q.external_id).await?))
}

async fn post_link(State(s): State<AppState>, Json(body): Json<LinkBody>) -> ApiResult<Value> {
    s.link_nodes(body.from, body.to, body.rel, body.segment_keys, body.url)
        .await?;
    Ok(Json(json!({"ok": true})))
}

async fn post_recall(
    State(s): State<AppState>,
    Json(q): Json<RecallQuery>,
) -> ApiResult<memory_core::RecallResponse> {
    Ok(Json(s.recall(q).await?))
}

async fn get_decisions(
    State(s): State<AppState>,
    Query(p): Query<ProjectLimitQuery>,
) -> ApiResult<Vec<memory_core::RecallHit>> {
    Ok(Json(
        s.list_label(
            NodeLabel::Decision,
            p.project,
            split_scopes(p.scopes),
            p.limit.unwrap_or(20),
        )
        .await?,
    ))
}

async fn get_gotchas(
    State(s): State<AppState>,
    Query(p): Query<ProjectLimitQuery>,
) -> ApiResult<Vec<memory_core::RecallHit>> {
    Ok(Json(
        s.list_label(
            NodeLabel::Gotcha,
            p.project,
            split_scopes(p.scopes),
            p.limit.unwrap_or(50),
        )
        .await?,
    ))
}

async fn get_standards(
    State(s): State<AppState>,
    Query(p): Query<ProjectLimitQuery>,
) -> ApiResult<Vec<memory_core::RecallHit>> {
    Ok(Json(
        s.list_label(
            NodeLabel::Standard,
            p.project,
            split_scopes(p.scopes),
            p.limit.unwrap_or(50),
        )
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
        scopes: split_scopes(p.scopes),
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
    if req.uri().path() == "/healthz" || req.uri().path() == "/readyz" {
        return next.run(req).await;
    }
    let server = current_server(&s);
    let presented = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .map(str::to_string);
    let required = server.auth_token.as_ref().is_some_and(|t| !t.is_empty())
        || !server.tokens.is_empty()
        || !memory_core::bind_is_loopback(&server.bind);
    let header_audience = req
        .headers()
        .get("x-hippo-audience")
        .and_then(|v| v.to_str().ok())
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let access = match presented.as_deref() {
        None if !required => Some(memory_core::Access::unrestricted()),
        Some(secret) => access_for(&server, secret),
        _ => None,
    };
    if let Some(mut access) = access {
        if !header_audience.is_empty() {
            access.request_audience = header_audience;
        }
        crate::ops::with_access(access, next.run(req)).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({"error": "unauthorized", "code": "unauthorized"})),
        )
            .into_response()
    }
}

fn current_server(state: &AppState) -> memory_core::ServerConfig {
    let Some(path) = state.config_path.clone() else {
        return state.coordinator.config().server.clone();
    };
    let mtime = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok();
    let Ok(mut cache) = state.auth_cache.lock() else {
        return state.coordinator.config().server.clone();
    };
    if cache.0 == mtime {
        return cache.1.clone();
    }
    if let Ok(cfg) = memory_core::Config::load(Some(&path)) {
        cache.0 = mtime;
        cache.1 = cfg.server;
    }
    cache.1.clone()
}

fn access_for(server: &memory_core::ServerConfig, secret: &str) -> Option<memory_core::Access> {
    if let Some(admin) = server.auth_token.as_deref().filter(|t| !t.is_empty()) {
        if memory_core::constant_time_eq(secret.as_bytes(), admin.as_bytes()) {
            let mut access = memory_core::Access::unrestricted();
            access.name = "default".into();
            return Some(access);
        }
    }
    server.tokens.iter().find_map(|token| {
        if memory_core::token_hash_eq(secret, &token.hash) {
            Some(memory_core::Access {
                name: token.name.clone(),
                caps: if token.caps.is_empty() {
                    vec![memory_core::Capability::Read]
                } else {
                    token.caps.clone()
                },
                read_scopes: token.read_scopes.clone(),
                write_scopes: token.write_scopes.clone(),
                max_sensitivity: token.max_sensitivity,
                require_audience: token.require_audience,
                request_audience: Vec::new(),
            })
        } else {
            None
        }
    })
}

async fn check_host(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let allowed = {
        let cfg = s.coordinator.config();
        let host = req
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        host_allowed(host, &cfg.server.bind, &cfg.server.allowed_hosts)
    };
    if allowed {
        next.run(req).await
    } else {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "forbidden_host"})),
        )
            .into_response()
    }
}

fn cors_layer(origins: &[String]) -> CorsLayer {
    if origins.is_empty() {
        return CorsLayer::new();
    }
    let values = origins
        .iter()
        .filter_map(|origin| origin.parse::<HeaderValue>().ok())
        .collect::<Vec<_>>();
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(values))
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, header::ACCEPT])
}

// ---------------------------------------------------------------- router

/// HTTP router. Routes mirror [`catalogue::operations`]; keep both in sync when adding endpoints.
pub fn router(state: AppState) -> Router {
    let cors = cors_layer(&state.coordinator.config().server.cors_origins);
    let api = Router::new()
        .route("/status", get(status))
        .route("/episodes", post(post_episode))
        .route("/episodes/lookup", get(get_episode))
        .route("/memories", post(post_memory))
        .route("/nodes", get(get_node))
        .route("/links", post(post_link))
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
        .route("/hooks/session-end", post(hook_session_end))
        .route("/changes", get(get_changes))
        .route("/export", get(get_export))
        .route("/import", post(post_import))
        .route("/import/documents", post(post_import_documents))
        .route("/scopes", get(get_scope).post(post_scope))
        .route("/neighbors", get(get_neighbors))
        .route("/feedback", post(post_feedback))
        .route("/purge", post(post_purge))
        .route("/lint", get(get_lint))
        .route("/people/merge", post(post_merge))
        .route("/reindex", post(post_reindex));

    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .nest("/api/v1", api)
        .route("/mcp", post(mcp::mcp_handler).get(mcp::mcp_get))
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .layer(middleware::from_fn_with_state(state.clone(), check_host))
        .layer(cors)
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
