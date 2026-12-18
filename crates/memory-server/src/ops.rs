//! Transport-independent operations shared by the REST and MCP layers.

use crate::AppState;
use chrono::{DateTime, Duration, Utc};
use memory_core::{
    fence_untrusted, DreamReport, DreamRequest, EpisodeInput, EpisodeSource, Error, MemoryWrite,
    NodeLabel, RecallHit, RecallQuery, RecallResponse, Result, SessionBrief, StatusResponse,
    TimelineItem, TimelineQuery,
};
use memory_store::{MemoryRepository, Vault};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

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
        let resp = StatusResponse {
            version: env!("CARGO_PKG_VERSION").to_string(),
            vault_path: cfg.vault.path.display().to_string(),
            node_counts: counts,
            llm_configured: self.llm.chat_configured(),
            embedder_configured: self.llm.embed_configured(),
            dream_enabled: cfg.dream.enabled,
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

    pub async fn ingest_episode(&self, ep: EpisodeInput) -> Result<String> {
        let started = Instant::now();
        self.touch();
        if ep.body.trim().is_empty() {
            return Err(Error::Validation("episode body must not be empty".into()));
        }
        if ep.idempotency_key.trim().is_empty() {
            return Err(Error::Validation(
                "idempotency_key must not be empty".into(),
            ));
        }
        let text = ep.summary.clone().unwrap_or_else(|| ep.body.clone());
        let name = {
            let ep = ep.clone();
            self.blocking(move |v| MemoryRepository::ingest_episode(v, &ep))
                .await?
        };
        if let Some(emb) = self.try_embed(&text).await {
            let n = name.clone();
            let _ = self
                .blocking(move |v| MemoryRepository::set_embedding(v, NodeLabel::Episode, &n, &emb))
                .await;
        }
        tracing::debug!(
            episode = %name,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op ingest_episode ok"
        );
        Ok(name)
    }

    pub async fn write_memory(&self, mut mem: MemoryWrite) -> Result<String> {
        let started = Instant::now();
        let label = mem.label;
        self.touch();
        if mem.name.trim().is_empty() {
            return Err(Error::Validation("name must not be empty".into()));
        }
        if mem.embedding.is_none() {
            let text = format!("{} {}", mem.title.clone().unwrap_or_default(), mem.body);
            mem.embedding = self.try_embed(&text).await;
        }
        let name = self
            .blocking(move |v| MemoryRepository::write_memory(v, &mem))
            .await?;
        tracing::debug!(
            %label,
            %name,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op write_memory ok"
        );
        Ok(name)
    }

    pub async fn recall(&self, q: RecallQuery) -> Result<RecallResponse> {
        let started = Instant::now();
        self.touch();
        if q.query.trim().is_empty() {
            return Err(Error::Validation("query must not be empty".into()));
        }
        let emb = self.try_embed(&q.query).await;
        let want_answer = q.answer;
        let query_text = q.query.clone();
        let q2 = q.clone();
        let mut resp = self
            .blocking(move |v| MemoryRepository::recall(v, &q2, emb))
            .await?;
        if want_answer && self.llm.chat_configured() && !resp.hits.is_empty() {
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
                "{}\nAnswer the question using only the memory excerpts. Cite names in brackets.",
                memory_llm::trust_boundary_preamble()
            );
            let user = format!(
                "Question: {query_text}\n\n{}",
                fence_untrusted("memory-recall", &context)
            );
            match self.llm.chat_text(&system, &user).await {
                Ok(a) => resp.answer = Some(a),
                Err(e) => tracing::warn!(error = %e, "answer synthesis failed"),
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
        limit: usize,
    ) -> Result<Vec<RecallHit>> {
        let started = Instant::now();
        self.touch();
        let limit = limit.clamp(1, 200);
        let hits = self
            .blocking(move |v| MemoryRepository::list_by_label(v, label, project.as_deref(), limit))
            .await?;
        tracing::debug!(
            %label,
            hits = hits.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op list_label ok"
        );
        Ok(hits)
    }

    pub async fn timeline(&self, q: TimelineQuery) -> Result<Vec<TimelineItem>> {
        let started = Instant::now();
        self.touch();
        let items = self
            .blocking(move |v| MemoryRepository::timeline(v, &q))
            .await?;
        tracing::debug!(
            items = items.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op timeline ok"
        );
        Ok(items)
    }

    pub async fn architecture(&self, project: String) -> Result<Vec<RecallHit>> {
        let started = Instant::now();
        self.touch();
        let hits = self
            .blocking(move |v| MemoryRepository::architecture(v, &project))
            .await?;
        tracing::debug!(
            hits = hits.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op architecture ok"
        );
        Ok(hits)
    }

    pub async fn get_node(&self, label: String, name: String) -> Result<Json> {
        let started = Instant::now();
        self.touch();
        if NodeLabel::parse(&label).is_none() {
            return Err(Error::Validation(format!("unknown label: {label}")));
        }
        let label_log = label.clone();
        let name_log = name.clone();
        let node = self
            .blocking(move |v| MemoryRepository::get_node(v, &label, &name))
            .await?;
        tracing::debug!(
            label = %label_log,
            name = %name_log,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op get_node ok"
        );
        Ok(node)
    }

    pub async fn cypher_read(
        &self,
        statement: String,
        parameters: serde_json::Map<String, Json>,
    ) -> Result<Json> {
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
        let started = Instant::now();
        self.touch();
        let max = self.coordinator.config().server.session_brief_max_chars;
        let brief = self
            .blocking(move |v| MemoryRepository::session_brief(v, project.as_deref(), max))
            .await?;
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
        let name = self.ingest_episode(ep).await?;
        tracing::debug!(
            episode = %name,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "op session_end ok"
        );
        Ok(json!({"episode": name}))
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
