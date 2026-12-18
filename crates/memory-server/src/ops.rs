//! Transport-independent operations shared by the REST and MCP layers.

use crate::AppState;
use chrono::{DateTime, Duration, Utc};
use memory_core::{
    fence_untrusted, note_visible, redact_owned, resolve_scope, Access, Capability, ChangeRecord,
    DreamReport, DreamRequest, EpisodeInput, EpisodeRecord, EpisodeSource, EpisodeWriteResult,
    Error, ExportedNote, ImportReport, MemoryWrite, NodeLabel, NodeRef, RecallHit, RecallQuery,
    RecallResponse, RecordedMemory, Result, ScopeInfo, ScopeUpdate, Sensitivity, SessionBrief,
    StatusResponse, TimelineItem, TimelineQuery,
};
use memory_store::{MemoryRepository, Vault};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

tokio::task_local! {
    static CURRENT_ACCESS: Access;
}

/// Run `fut` as `access`. Repository calls outside a request stay unrestricted.
pub async fn with_access<T>(access: Access, fut: impl std::future::Future<Output = T>) -> T {
    CURRENT_ACCESS.scope(access, fut).await
}

fn caller() -> Access {
    CURRENT_ACCESS
        .try_with(|access| access.clone())
        .unwrap_or_else(|_| Access::unrestricted())
}

pub fn tool_allowed(name: &str) -> bool {
    let cap = match name {
        "memory_ingest_episode" => Capability::Ingest,
        "memory_record" | "memory_link" => Capability::Record,
        "memory_dream" | "memory_sync" | "memory_cypher_read" => Capability::Admin,
        "memory_feedback" => Capability::Feedback,
        _ => Capability::Read,
    };
    caller().allows(cap)
}

fn guard(cap: Capability) -> Result<Access> {
    let access = caller();
    access.authorize(cap)?;
    Ok(access)
}

impl AppState {
    /// Run a blocking vault operation off the async runtime.
    pub async fn blocking<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Vault) -> Result<T> + Send + 'static,
    {
        let c = self.coordinator.clone();
        tokio::task::spawn_blocking(move || c.with_vault(f))
            .await
            .map_err(|e| Error::Other(format!("blocking task failed: {e}")))?
    }

    pub async fn status(&self) -> Result<StatusResponse> {
        let started = Instant::now();
        let counts = self.blocking(MemoryRepository::node_counts).await?;
        let cfg = self.coordinator.config();
        let access = caller();
        let resp = StatusResponse {
            version: env!("CARGO_PKG_VERSION").to_string(),
            vault_path: access
                .allows(Capability::Admin)
                .then(|| cfg.vault.path.display().to_string()),
            node_counts: counts,
            llm_configured: self.llm.chat_configured(),
            embedder_configured: self.llm.embed_configured(),
            dream_enabled: cfg.dream.enabled,
            replica: cfg.server.replica.clone(),
            token: access.name.clone(),
            caps: access.cap_names(),
        };
        tracing::debug!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op status ok"
        );
        Ok(resp)
    }

    /// Best-effort embedding; never fails the caller.
    async fn try_embed(&self, text: &str) -> Option<Vec<f32>> {
        if !self.llm.embed_configured() || text.trim().is_empty() {
            return None;
        }
        match self.llm.embed(&[text.to_string()]).await {
            Ok(mut v) => v.pop(),
            Err(e) => {
                tracing::warn!(error = %e, "embedding failed; continuing without vector");
                None
            }
        }
    }

    pub async fn ingest_episode(&self, ep: EpisodeInput) -> Result<EpisodeWriteResult> {
        let started = Instant::now();
        let access = guard(Capability::Ingest)?;
        let scope = resolve_scope(ep.scope.as_deref(), ep.project.as_deref())?;
        access.constrain_scopes(std::slice::from_ref(&scope), true)?;
        self.touch();
        let key = ep
            .external_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| ep.idempotency_key.clone());
        if key.trim().is_empty() {
            return Err(Error::Validation(
                "external_id or idempotency_key is required".into(),
            ));
        }
        if ep.body.trim().is_empty() && ep.segments.is_empty() {
            return Err(Error::Validation(
                "episode body or segments are required".into(),
            ));
        }
        let redaction = self.coordinator.config().redaction.clone();
        let replica = self.coordinator.config().server.replica.clone();
        let scope_claim = scope.clone();
        let allow_lower = access.allows(Capability::Curate);
        let written = {
            let ep = ep.clone();
            self.blocking(move |v| {
                MemoryRepository::claim_scope(v, &scope_claim, &replica)?;
                MemoryRepository::ingest_episode_with(v, &ep, &redaction, allow_lower)
            })
            .await?
        };
        self.audit(
            &access,
            "ingest_episode",
            std::slice::from_ref(&written.id),
            Some(&scope),
            "ok",
        );
        if let Some(emb) = self.try_embed(&written.index_text).await {
            let n = written.episode.clone();
            let _ = self
                .blocking(move |v| MemoryRepository::set_embedding(v, NodeLabel::Episode, &n, &emb))
                .await;
        }
        tracing::debug!(
            episode = %written.episode,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op ingest_episode ok"
        );
        Ok(written)
    }

    pub async fn write_memory(&self, mut mem: MemoryWrite) -> Result<RecordedMemory> {
        let started = Instant::now();
        let access = guard(Capability::Record)?;
        let scope = resolve_scope(mem.scope.as_deref(), mem.project.as_deref())?;
        access.constrain_scopes(std::slice::from_ref(&scope), true)?;
        let label = mem.label;
        self.touch();
        if mem.name.trim().is_empty() {
            return Err(Error::Validation("name must not be empty".into()));
        }
        let redaction = self.coordinator.config().redaction.clone();
        if mem.embedding.is_none() {
            let mut title = mem.title.clone().unwrap_or_default();
            let mut body = mem.body.clone();
            redact_owned(&mut title, &redaction);
            redact_owned(&mut body, &redaction);
            mem.embedding = self.try_embed(&format!("{title} {body}")).await;
        }
        let allow_lower = access.allows(Capability::Curate);
        let replica = self.coordinator.config().server.replica.clone();
        let access_check = access.clone();
        let recorded = self
            .blocking(move |v| {
                MemoryRepository::apply_inherited_trust(v, &mut mem, allow_lower)?;
                let final_scope = resolve_scope(mem.scope.as_deref(), mem.project.as_deref())?;
                access_check.constrain_scopes(std::slice::from_ref(&final_scope), true)?;
                MemoryRepository::claim_scope(v, &final_scope, &replica)?;
                MemoryRepository::write_memory_with(v, &mem, &redaction, allow_lower)
            })
            .await?;
        self.audit(
            &access,
            "write_memory",
            std::slice::from_ref(&recorded.id),
            Some(&scope),
            "ok",
        );
        tracing::debug!(
            %label,
            name = %recorded.storage_name,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op write_memory ok"
        );
        Ok(recorded)
    }

    pub async fn recall(&self, mut q: RecallQuery) -> Result<RecallResponse> {
        let access = guard(Capability::Read)?;
        q.for_audience = access.effective_audience(&q.for_audience);
        access.require_for_audience(&q.for_audience)?;
        q.scopes = access.constrain_scopes(&q.scopes, false)?;
        q.max_sensitivity = Some(access.read_ceiling(q.max_sensitivity, &q.for_audience));
        let started = Instant::now();
        self.touch();
        if q.query.trim().is_empty() {
            return Err(Error::Validation("query must not be empty".into()));
        }
        let emb = self.try_embed(&q.query).await;
        let want_answer = q.answer;
        let query_text = q.query.clone();
        let q2 = q.clone();
        let retrieval = self.coordinator.config().retrieval.clone();
        let mut resp = self
            .blocking(move |v| MemoryRepository::recall(v, &q2, emb, &retrieval))
            .await?;
        if want_answer {
            resp.citations = resp.hits.iter().flat_map(|h| h.citations.clone()).collect();
            if !self.llm.chat_configured() || resp.hits.is_empty() {
                resp.reason = Some("insufficient_evidence".into());
            } else {
                let context = resp
                    .hits
                    .iter()
                    .map(|h| {
                        format!(
                            "[{}/{}] {}\n{}",
                            h.label,
                            h.name,
                            h.title.clone().unwrap_or_default(),
                            h.body.clone().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let system = format!(
                    "{}\nAnswer the question using only the memory excerpts. Cite names in brackets. \
                     If the excerpts do not support an answer, reply with exactly insufficient_evidence.",
                    memory_llm::trust_boundary_preamble()
                );
                let user = format!(
                    "Question: {query_text}\n\n{}",
                    fence_untrusted("memory-recall", &context)
                );
                match self.llm.chat_text(&system, &user).await {
                    Ok(a)
                        if a.trim().eq_ignore_ascii_case("insufficient_evidence")
                            || a.trim().is_empty() =>
                    {
                        resp.reason = Some("insufficient_evidence".into());
                    }
                    Ok(a) => resp.answer = Some(a),
                    Err(e) => {
                        tracing::warn!(error = %e, "answer synthesis failed");
                        resp.reason = Some("insufficient_evidence".into());
                    }
                }
            }
        }
        tracing::debug!(
            hits = resp.hits.len(),
            answered = resp.answer.is_some(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op recall ok"
        );
        Ok(resp)
    }

    pub async fn list_label(
        &self,
        label: NodeLabel,
        project: Option<String>,
        scopes: Vec<String>,
        limit: usize,
    ) -> Result<Vec<RecallHit>> {
        let access = guard(Capability::Read)?;
        let started = Instant::now();
        self.touch();
        let limit = limit.clamp(1, 200);
        let scopes = access.constrain_scopes(&scopes, false)?;
        let hits = self
            .blocking(move |v| {
                MemoryRepository::list_by_label(v, label, project.as_deref(), &scopes, limit)
            })
            .await?;
        let hits = visible_hits(hits, &access);
        tracing::debug!(
            %label,
            hits = hits.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op list_label ok"
        );
        Ok(hits)
    }

    pub async fn timeline(&self, mut q: TimelineQuery) -> Result<Vec<TimelineItem>> {
        let access = guard(Capability::Read)?;
        let started = Instant::now();
        self.touch();
        q.scopes = access.constrain_scopes(&q.scopes, false)?;
        let items = self
            .blocking(move |v| MemoryRepository::timeline(v, &q))
            .await?;
        let items: Vec<_> = items
            .into_iter()
            .filter(|item| {
                visible_note(
                    item.scope.as_deref(),
                    item.sensitivity,
                    &item.audience,
                    &access,
                )
            })
            .collect();
        tracing::debug!(
            items = items.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op timeline ok"
        );
        Ok(items)
    }

    pub async fn architecture(&self, project: String) -> Result<Vec<RecallHit>> {
        let access = guard(Capability::Read)?;
        let started = Instant::now();
        self.touch();
        let hits = self
            .blocking(move |v| MemoryRepository::architecture(v, &project))
            .await?;
        let hits = visible_hits(hits, &access);
        tracing::debug!(
            hits = hits.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op architecture ok"
        );
        Ok(hits)
    }

    pub async fn get_node(
        &self,
        id: Option<String>,
        label: Option<String>,
        name: Option<String>,
        scope: Option<String>,
        revision: Option<u32>,
    ) -> Result<Json> {
        let access = guard(Capability::Read)?;
        let started = Instant::now();
        self.touch();
        if id.is_none() && name.as_deref().unwrap_or("").is_empty() {
            return Err(Error::Validation("id or name is required".into()));
        }
        if let Some(label) = label.as_deref() {
            if !label.is_empty() && NodeLabel::parse(label).is_none() && label != "Scope" {
                return Err(Error::Validation(format!("unknown label: {label}")));
            }
        }
        let node = self
            .blocking(move |v| {
                MemoryRepository::read_node(
                    v,
                    id.as_deref(),
                    label.as_deref(),
                    name.as_deref(),
                    scope.as_deref(),
                    revision,
                )
            })
            .await?;
        ensure_visible(&access, &node)?;
        tracing::debug!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op get_node ok"
        );
        Ok(node)
    }

    pub async fn read_episode(
        &self,
        id: Option<String>,
        scope: Option<String>,
        external_id: Option<String>,
    ) -> Result<EpisodeRecord> {
        let access = guard(Capability::Read)?;
        self.touch();
        let record = self
            .blocking(move |v| {
                MemoryRepository::read_episode(
                    v,
                    id.as_deref(),
                    scope.as_deref(),
                    external_id.as_deref(),
                )
            })
            .await?;
        if !visible_note(
            Some(&record.scope),
            Some(record.sensitivity),
            &record.audience,
            &access,
        ) {
            return Err(Error::NotFound("episode".into()));
        }
        Ok(record)
    }

    pub async fn link_nodes(
        &self,
        from: String,
        to: String,
        rel: String,
        segment_keys: Vec<String>,
        url: Option<String>,
    ) -> Result<()> {
        let access = guard(Capability::Record)?;
        let replica = self.coordinator.config().server.replica.clone();
        let from_ref = from.clone();
        let to_ref = to.clone();
        let scopes = self
            .blocking(move |v| {
                let mut scopes = Vec::new();
                for reference in [&from_ref, &to_ref] {
                    if let Some(scope) = MemoryRepository::endpoint_scope(v, reference)? {
                        if !scopes.iter().any(|s| s == &scope) {
                            scopes.push(scope);
                        }
                    }
                }
                Ok(scopes)
            })
            .await?;
        for scope in &scopes {
            access.constrain_scopes(std::slice::from_ref(scope), true)?;
        }
        self.touch();
        self.blocking(move |v| {
            for scope in &scopes {
                MemoryRepository::claim_scope(v, scope, &replica)?;
            }
            MemoryRepository::link_nodes(v, &from, &to, &rel, &segment_keys, url.as_deref())
        })
        .await
    }

    pub async fn cypher_read(
        &self,
        statement: String,
        parameters: serde_json::Map<String, Json>,
    ) -> Result<Json> {
        guard(Capability::Admin)?;
        let started = Instant::now();
        self.touch();
        let params: BTreeMap<String, relate::Value> = parameters
            .iter()
            .map(|(k, v)| (k.clone(), json_to_value(v)))
            .collect();
        let out = self
            .blocking(move |v| MemoryRepository::read_cypher(v, &statement, params))
            .await?;
        tracing::debug!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op cypher_read ok"
        );
        Ok(out)
    }

    pub async fn dream(&self, req: DreamRequest) -> Result<DreamReport> {
        guard(Capability::Admin)?;
        let started = Instant::now();
        let dry_run = req.dry_run;
        let report = self.run_dream(req).await?;
        tracing::debug!(
            dry_run,
            distilled = report.episodes_distilled,
            merges = report.merges,
            supersessions = report.supersessions,
            cancelled = report.cancelled,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op dream ok"
        );
        Ok(report)
    }

    pub async fn sync(&self, message: Option<String>) -> Result<Json> {
        guard(Capability::Admin)?;
        let started = Instant::now();
        let c = self.coordinator.clone();
        tokio::task::spawn_blocking(move || c.sync(message.as_deref()))
            .await
            .map_err(|e| Error::Other(format!("sync task failed: {e}")))??;
        let filled = self.backfill_embeddings().await.unwrap_or(0);
        tracing::debug!(
            embeddings_backfilled = filled,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op sync ok"
        );
        Ok(json!({"ok": true, "embeddings_backfilled": filled}))
    }

    /// Embed nodes that lack vectors. No-op when embeddings aren't configured.
    pub async fn backfill_embeddings(&self) -> Result<usize> {
        if !self.llm.embed_configured() {
            return Ok(0);
        }
        let missing = self
            .blocking(MemoryRepository::nodes_missing_embeddings)
            .await?;
        let mut done = 0;
        for chunk in missing.chunks(32) {
            let texts: Vec<String> = chunk.iter().map(|(_, _, t)| t.clone()).collect();
            let embs = self.llm.embed(&texts).await?;
            let items: Vec<(NodeLabel, String, Vec<f32>)> = chunk
                .iter()
                .zip(embs)
                .map(|((l, n, _), e)| (*l, n.clone(), e))
                .collect();
            done += items.len();
            self.blocking(move |v| {
                for (l, n, e) in &items {
                    MemoryRepository::set_embedding(v, *l, n, e)?;
                }
                Ok(())
            })
            .await?;
        }
        Ok(done)
    }

    pub async fn session_start(&self, project: Option<String>) -> Result<SessionBrief> {
        let access = guard(Capability::Read)?;
        let started = Instant::now();
        self.touch();
        let max = self.coordinator.config().server.session_brief_max_chars;
        let mut brief = self
            .blocking(move |v| MemoryRepository::session_brief(v, project.as_deref(), max))
            .await?;
        brief.standards = visible_hits(brief.standards, &access);
        brief.recent_decisions = visible_hits(brief.recent_decisions, &access);
        brief.gotchas = visible_hits(brief.gotchas, &access);
        tracing::debug!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op session_start ok"
        );
        Ok(brief)
    }

    /// Accepts a loose JSON object: `idempotency_key` and `source` get defaults.
    pub async fn session_end(&self, mut body: Json) -> Result<Json> {
        let started = Instant::now();
        let obj = body
            .as_object_mut()
            .ok_or_else(|| Error::Validation("body must be a JSON object".into()))?;
        if obj
            .get("idempotency_key")
            .and_then(|v| v.as_str())
            .is_none_or(str::is_empty)
        {
            obj.insert(
                "idempotency_key".into(),
                json!(format!("session-{}", uuid::Uuid::new_v4())),
            );
        }
        if !obj.contains_key("source") {
            obj.insert("source".into(), json!(EpisodeSource::CodingAgent.as_str()));
        }
        let ep: EpisodeInput = serde_json::from_value(body)?;
        let written = self.ingest_episode(ep).await?;
        tracing::debug!(
            episode = %written.episode,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op session_end ok"
        );
        Ok(serde_json::to_value(&written)?)
    }

    pub async fn changes(
        &self,
        since: u64,
        scopes: Vec<String>,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        let access = guard(Capability::Read)?;
        let scopes = access.constrain_scopes(&scopes, false)?;
        let ceiling = access.ceiling(None, false);
        self.blocking(move |v| {
            MemoryRepository::changes_filtered(v, since, &scopes, limit, Some(ceiling))
        })
        .await
    }

    pub async fn export_notes(
        &self,
        since: u64,
        scopes: Vec<String>,
        limit: usize,
    ) -> Result<Vec<ExportedNote>> {
        let access = guard(Capability::Read)?;
        let scopes = access.constrain_scopes(&scopes, false)?;
        let ceiling = access.ceiling(None, false);
        self.blocking(move |v| {
            MemoryRepository::export_notes_filtered(v, since, &scopes, limit, Some(ceiling))
        })
        .await
    }

    pub async fn import_notes(
        &self,
        notes: Vec<ExportedNote>,
        dry_run: bool,
    ) -> Result<ImportReport> {
        guard(Capability::Admin)?;
        self.blocking(move |v| MemoryRepository::import_notes(v, &notes, dry_run))
            .await
    }

    pub async fn import_documents(
        &self,
        source: String,
        documents: Vec<memory_core::ImportDocument>,
        dry_run: bool,
    ) -> Result<memory_core::DocumentImportReport> {
        guard(Capability::Admin)?;
        let redaction = self.coordinator.config().redaction.clone();
        let replica = self.coordinator.config().server.replica.clone();
        self.blocking(move |v| {
            MemoryRepository::import_documents(
                v, &source, &documents, dry_run, &redaction, &replica,
            )
        })
        .await
    }

    pub async fn read_scope(&self, scope: String) -> Result<ScopeInfo> {
        let access = guard(Capability::Read)?;
        access.constrain_scopes(std::slice::from_ref(&scope), false)?;
        self.blocking(move |v| MemoryRepository::read_scope(v, &scope))
            .await
    }

    pub async fn update_scope(&self, update: ScopeUpdate) -> Result<ScopeInfo> {
        guard(Capability::Admin)?;
        self.blocking(move |v| MemoryRepository::update_scope(v, &update))
            .await
    }

    pub async fn neighbors(&self, id: String, depth: usize) -> Result<Vec<memory_core::Neighbor>> {
        let access = guard(Capability::Read)?;
        let hops = self
            .blocking(move |v| MemoryRepository::neighbors(v, &id, depth))
            .await?;
        Ok(hops
            .into_iter()
            .filter(|hop| {
                visible_note(
                    Some(&hop.scope),
                    hop.sensitivity.as_deref().and_then(Sensitivity::parse),
                    &hop.audience,
                    &access,
                )
            })
            .collect())
    }

    pub async fn feedback(&self, id: String, signal: String) -> Result<()> {
        let access = guard(Capability::Feedback)?;
        let NodeRef::Node(parsed) = memory_core::parse_public_id(&id)? else {
            return Err(Error::Validation("feedback expects a note id".into()));
        };
        access.constrain_scopes(std::slice::from_ref(&parsed.scope), true)?;
        let id2 = id.clone();
        let signal2 = signal.clone();
        let res = self
            .blocking(move |v| MemoryRepository::feedback(v, &id2, &signal2))
            .await;
        self.audit(
            &access,
            "feedback",
            &[id],
            None,
            if res.is_ok() { "ok" } else { "error" },
        );
        res
    }

    pub async fn purge(&self, id: String) -> Result<()> {
        let access = guard(Capability::Admin)?;
        let id2 = id.clone();
        let res = self
            .blocking(move |v| MemoryRepository::purge(v, &id2))
            .await;
        self.audit(
            &access,
            "purge",
            &[id],
            None,
            if res.is_ok() { "ok" } else { "error" },
        );
        res
    }

    pub async fn lint(&self, scope: String) -> Result<Vec<String>> {
        let access = guard(Capability::Read)?;
        access.constrain_scopes(std::slice::from_ref(&scope), false)?;
        self.blocking(move |v| MemoryRepository::lint(v, &scope))
            .await
    }

    pub async fn merge_people(&self, from: String, into: String) -> Result<()> {
        let access = guard(Capability::Curate)?;
        access.constrain_scopes(&["*".into()], true)?;
        self.blocking(move |v| MemoryRepository::merge_people(v, &from, &into))
            .await
    }

    pub async fn reindex(&self) -> Result<usize> {
        guard(Capability::Admin)?;
        self.blocking(MemoryRepository::reindex_chunks).await
    }

    pub async fn ready(&self) -> Result<bool> {
        self.blocking(MemoryRepository::node_counts)
            .await
            .map(|_| true)
    }

    fn audit(&self, access: &Access, op: &str, ids: &[String], scope: Option<&str>, result: &str) {
        let Some(dir) = memory_core::default_logs_dir() else {
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("audit-{}.jsonl", Utc::now().format("%Y-%m-%d")));
        let line = serde_json::json!({
            "ts": Utc::now().to_rfc3339(),
            "token": access.name,
            "op": op,
            "ids": ids,
            "scope": scope,
            "result": result,
        });
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let _ = writeln!(file, "{line}");
        }
    }
}

/// Default `since` for timeline queries when none is supplied.
pub fn default_since() -> DateTime<Utc> {
    Utc::now() - Duration::days(30)
}

pub fn json_to_value(v: &Json) -> relate::Value {
    use relate::Value;
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(s) => Value::String(Arc::from(s.as_str())),
        Json::Array(a) => Value::List(Arc::new(a.iter().map(json_to_value).collect())),
        Json::Object(_) => Value::String(Arc::from(v.to_string())),
    }
}

fn visible_hits(hits: Vec<RecallHit>, access: &Access) -> Vec<RecallHit> {
    hits.into_iter()
        .filter(|hit| visible_note(hit.scope.as_deref(), hit.sensitivity, &hit.audience, access))
        .collect()
}

fn visible_note(
    scope: Option<&str>,
    sensitivity: Option<Sensitivity>,
    audience: &[String],
    access: &Access,
) -> bool {
    if let Some(scope) = scope {
        if access
            .constrain_scopes(&[scope.to_string()], false)
            .is_err()
        {
            return false;
        }
    }
    let for_audience = access.effective_audience(&[]);
    note_visible(
        sensitivity,
        audience,
        Some(access.read_ceiling(None, &for_audience)),
        &for_audience,
    )
}

fn ensure_visible(access: &Access, node: &Json) -> Result<()> {
    let scope = node.get("scope").and_then(|v| v.as_str());
    let sensitivity = node
        .get("sensitivity")
        .and_then(|v| v.as_str())
        .and_then(Sensitivity::parse);
    let audience = node
        .get("audience")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if visible_note(scope, sensitivity, &audience, access) {
        Ok(())
    } else {
        Err(Error::NotFound("node".into()))
    }
}
