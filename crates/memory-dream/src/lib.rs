//! Non-destructive "dreaming": distill episodes into memories, merge duplicates by
//! superseding (never deleting), and flag possibly-stale / contradicting memories.
//!
//! Store access is funnelled through [`VaultAccess`] so that LLM calls never happen while
//! the [`VaultCoordinator`] lock is held.

pub mod cluster;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use memory_core::fence::trust_boundary_preamble;
use memory_core::{
    fence_untrusted, slugify, Config, DreamConfig, DreamReport, DreamRequest, Error, MemoryWrite,
    NodeLabel, Result,
};
use memory_llm::LlmClient;
use memory_store::{MemoryRepository, Vault, VaultCoordinator};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::cluster::{cosine_sim, dbscan_cosine, group_by_key};

const MAX_EPISODE_CHARS: usize = 12_000;
const MAX_ITEMS_PER_KIND: usize = 20;
const EMBED_BATCH: usize = 32;
const MAX_BAND_SCAN: usize = 400;

// ───────────────────────────── activity / cancel ─────────────────────────────

/// Current wall-clock time in unix milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Tracks the last time the server saw user/agent activity.
#[derive(Debug)]
pub struct ActivityClock {
    last_activity_ms: AtomicU64,
}

impl Default for ActivityClock {
    fn default() -> Self {
        Self::new()
    }
}

impl ActivityClock {
    /// New clock; "last activity" starts at now.
    pub fn new() -> Self {
        Self {
            last_activity_ms: AtomicU64::new(now_ms()),
        }
    }

    /// Record activity right now.
    pub fn touch(&self) {
        self.last_activity_ms.store(now_ms(), Ordering::SeqCst);
    }

    /// Seconds since the last `touch()`.
    pub fn idle_secs(&self) -> u64 {
        now_ms().saturating_sub(self.last_activity_ms()) / 1000
    }

    /// Current wall-clock time in unix milliseconds.
    pub fn now_ms(&self) -> u64 {
        now_ms()
    }

    /// Unix-ms timestamp of the last activity.
    pub fn last_activity_ms(&self) -> u64 {
        self.last_activity_ms.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    fn set_last_activity_ms(&self, ms: u64) {
        self.last_activity_ms.store(ms, Ordering::SeqCst);
    }
}

/// Cooperative cancellation flag for a dream run.
#[derive(Debug, Default)]
pub struct DreamCancel {
    flag: AtomicBool,
}

impl DreamCancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub fn reset(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

// ───────────────────────────── vault access ─────────────────────────────

/// Short, synchronous access to a vault. Implemented for a bare [`Vault`] and for the
/// [`VaultCoordinator`] (which takes its lock only for the duration of the closure).
pub trait VaultAccess {
    fn access<T>(&self, f: impl FnOnce(&Vault) -> Result<T>) -> Result<T>;
}

impl VaultAccess for Vault {
    fn access<T>(&self, f: impl FnOnce(&Vault) -> Result<T>) -> Result<T> {
        f(self)
    }
}

impl VaultAccess for VaultCoordinator {
    fn access<T>(&self, f: impl FnOnce(&Vault) -> Result<T>) -> Result<T> {
        self.with_vault(f)
    }
}

// ───────────────────────────── engine ─────────────────────────────

pub struct DreamEngine {
    cfg: Config,
    llm: LlmClient,
}

#[derive(Debug, Clone)]
struct DecisionRow {
    name: String,
    title: String,
    body: String,
    grounds: String,
    slot: Option<String>,
    decided_at: Option<String>,
    scope: String,
}

impl DecisionRow {
    fn text(&self) -> String {
        format!("{}\n{}", self.title, self.body)
    }

    /// Rewrite of this decision (preserves content) used to attach a SUPERSEDES edge.
    fn to_write(&self, supersedes: &str, reason: &str) -> MemoryWrite {
        let mut sections = BTreeMap::new();
        if !self.grounds.is_empty() {
            sections.insert("grounds".to_string(), self.grounds.clone());
        }
        let mut properties = BTreeMap::new();
        if let Some(d) = &self.decided_at {
            properties.insert("decidedAt".to_string(), json!(d));
        }
        MemoryWrite {
            label: NodeLabel::Decision,
            name: self.name.clone(),
            title: Some(self.title.clone()),
            body: self.body.clone(),
            sections,
            properties,
            project: None,
            topics: vec![],
            decided_by: vec![],
            from_episode: None,
            supersedes: Some(supersedes.to_string()),
            supersede_reason: Some(reason.to_string()),
            slot: self.slot.clone(),
            pinned: false,
            status: None,
            valid_from: None,
            expires_at: None,
            embedding: None,
            scope: Some(self.scope.clone()),
            expected_revision: None,
            create_only: false,
            append_sections: Default::default(),
            tags: vec![],
            derived_from: None,
            sensitivity: None,
            audience: vec![],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClusterKind {
    Slot,
    Embedding,
}

impl DreamEngine {
    pub fn new(cfg: Config, llm: LlmClient) -> Self {
        Self { cfg, llm }
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn dream_config(&self) -> &DreamConfig {
        &self.cfg.dream
    }

    /// Run a dream directly against an open vault.
    pub async fn run(
        &self,
        vault: &Vault,
        req: DreamRequest,
        cancel: &DreamCancel,
    ) -> Result<DreamReport> {
        self.run_with(vault, req, cancel).await
    }

    /// Run a dream through the coordinator; the vault lock is only held for short store
    /// operations, never across LLM calls.
    pub async fn run_coordinated(
        &self,
        coord: &VaultCoordinator,
        req: DreamRequest,
        cancel: &DreamCancel,
    ) -> Result<DreamReport> {
        self.run_with(coord, req, cancel).await
    }

    async fn run_with<A: VaultAccess + ?Sized>(
        &self,
        access: &A,
        req: DreamRequest,
        cancel: &DreamCancel,
    ) -> Result<DreamReport> {
        let t0 = Instant::now();
        let mut report = DreamReport {
            dry_run: req.dry_run,
            ..Default::default()
        };

        self.distill(access, &req, cancel, &mut report).await?;
        if !report.cancelled {
            self.backfill_embeddings(access, &req, cancel, &mut report)
                .await;
        }
        if !report.cancelled {
            self.merge(access, &req, cancel, &mut report).await?;
        }

        report.cancelled = report.cancelled || cancel.is_cancelled();
        report.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(report)
    }

    // ── phase 1: distill ──

    async fn distill<A: VaultAccess + ?Sized>(
        &self,
        access: &A,
        req: &DreamRequest,
        cancel: &DreamCancel,
        report: &mut DreamReport,
    ) -> Result<()> {
        let episodes = access.access(MemoryRepository::unconsolidated_episodes)?;
        if episodes.is_empty() {
            return Ok(());
        }
        if req.dry_run {
            report.episodes_distilled = episodes.len();
            report.notes.push(format!(
                "dry run: {} unconsolidated episode(s) would be distilled",
                episodes.len()
            ));
            return Ok(());
        }
        if !self.llm.chat_configured() {
            report.notes.push(format!(
                "distill skipped: LLM chat not configured ({} episode(s) pending)",
                episodes.len()
            ));
            return Ok(());
        }

        let system = format!(
            "{}\n\nExtract durable engineering knowledge from the episode. Return JSON with arrays \
             `decisions`, `gotchas`, `standards`, `facts`; each item is an object with `title` \
             (short), `body` (self-contained), and optional `grounds` (why), `slot` (stable \
             slug key naming the question a decision answers, e.g. `database-engine`), and \
             `topics` (list of short tags). Omit anything speculative, transient, or trivial. \
             Use empty arrays when nothing qualifies.",
            trust_boundary_preamble()
        );
        let schema = distill_schema();

        for (ep_name, body) in episodes {
            if cancel.is_cancelled() {
                report.cancelled = true;
                return Ok(());
            }
            let extraction = access.access(|vault| {
                let scope =
                    MemoryRepository::note_trust(vault, &ep_name)?.and_then(|(_, _, scope)| scope);
                match scope {
                    Some(scope) => MemoryRepository::scope_extraction(vault, &scope),
                    None => Ok("server".into()),
                }
            })?;
            if extraction != "server" {
                access
                    .access(|vault| MemoryRepository::mark_episode_consolidated(vault, &ep_name))?;
                report.notes.push(format!(
                    "{ep_name} extraction is {extraction}; dream left it for the client"
                ));
                continue;
            }
            let (body, _) = memory_core::redact(&body, &self.config().redaction);
            let user = fence_untrusted(
                &format!("episode:{ep_name}"),
                &truncate_chars(&body, MAX_EPISODE_CHARS),
            );
            let value = match self
                .llm
                .chat_json(&system, &user, "distill_episode", &schema)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(episode = %ep_name, error = %e, "distill failed");
                    report
                        .notes
                        .push(format!("distill failed for {ep_name}: {e}"));
                    continue;
                }
            };
            let mut writes = parse_distilled(&value, &ep_name);
            let redaction = self.config().redaction.clone();
            let replica = self.config().server.replica.clone();
            let res = access.access(|vault| {
                if let Some((sensitivity, audience, scope)) =
                    MemoryRepository::note_trust(vault, &ep_name)?
                {
                    for write in &mut writes {
                        write.sensitivity = Some(sensitivity);
                        if write.audience.is_empty() {
                            write.audience = audience.clone();
                        }
                        if write.scope.is_none() {
                            write.scope = scope.clone();
                        }
                    }
                }
                for write in &writes {
                    if let Some(scope) = write.scope.clone() {
                        MemoryRepository::claim_scope(vault, &scope, &replica)?;
                    }
                    MemoryRepository::write_memory_with(vault, write, &redaction, false)?;
                }
                MemoryRepository::mark_episode_consolidated(vault, &ep_name)
            });
            match res {
                Ok(()) => report.episodes_distilled += 1,
                Err(e) => {
                    tracing::warn!(episode = %ep_name, error = %e, "persisting distilled memories failed");
                    report
                        .notes
                        .push(format!("persist failed for {ep_name}: {e}"));
                }
            }
        }
        Ok(())
    }

    // ── embedding backfill (best-effort) ──

    async fn backfill_embeddings<A: VaultAccess + ?Sized>(
        &self,
        access: &A,
        req: &DreamRequest,
        cancel: &DreamCancel,
        report: &mut DreamReport,
    ) {
        let missing = match access.access(MemoryRepository::nodes_missing_embeddings) {
            Ok(m) => m,
            Err(e) => {
                tracing::debug!(error = %e, "embedding scan skipped");
                return;
            }
        };
        if missing.is_empty() {
            return;
        }
        if req.dry_run {
            report.notes.push(format!(
                "dry run: {} node(s) missing embeddings",
                missing.len()
            ));
            return;
        }
        if !self.llm.embed_configured() {
            return;
        }
        let mut done = 0usize;
        for chunk in missing.chunks(EMBED_BATCH) {
            if cancel.is_cancelled() {
                report.cancelled = true;
                break;
            }
            let redaction = self.config().redaction.clone();
            let texts: Vec<String> = chunk
                .iter()
                .map(|(_, _, text)| memory_core::redact(text, &redaction).0)
                .collect();
            let embs = match self.llm.embed(&texts).await {
                Ok(e) if e.len() == chunk.len() => e,
                Ok(_) => {
                    report
                        .notes
                        .push("embedding backfill: vector count mismatch".into());
                    break;
                }
                Err(e) => {
                    report.notes.push(format!("embedding backfill failed: {e}"));
                    break;
                }
            };
            let res = access.access(|vault| {
                let mut ok = 0usize;
                for ((label, name, _), emb) in chunk.iter().zip(&embs) {
                    match MemoryRepository::set_embedding(vault, *label, name, emb) {
                        Ok(()) => ok += 1,
                        Err(e) => tracing::warn!(%name, error = %e, "set_embedding failed"),
                    }
                }
                Ok(ok)
            });
            if let Ok(n) = res {
                done += n;
            }
        }
        if done > 0 {
            report.notes.push(format!("embedded {done} node(s)"));
        }
    }

    // ── phase 2 + 3: merge, staleness ──

    async fn merge<A: VaultAccess + ?Sized>(
        &self,
        access: &A,
        req: &DreamRequest,
        cancel: &DreamCancel,
        report: &mut DreamReport,
    ) -> Result<()> {
        let decisions = access.access(load_active_decisions)?;
        if decisions.len() < 2 {
            return Ok(());
        }
        let dcfg = &self.cfg.dream;

        // Embeddings are optional; without them we only merge on identical slot.
        let embeddings = self.embed_decisions(&decisions, report).await;

        // 1) slot clusters
        let slots: Vec<Option<String>> = decisions
            .iter()
            .map(|d| d.slot.as_ref().map(|slot| format!("{}::{slot}", d.scope)))
            .collect();
        let mut clusters: Vec<(Vec<usize>, ClusterKind)> = group_by_key(&slots)
            .into_iter()
            .map(|g| (g, ClusterKind::Slot))
            .collect();
        let in_slot: BTreeSet<usize> = clusters
            .iter()
            .flat_map(|(g, _)| g.iter().copied())
            .collect();

        // 2) embedding clusters among the rest
        let mut cluster_of: BTreeMap<usize, usize> = BTreeMap::new();
        if let Some(embs) = &embeddings {
            let mut by_scope: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (i, decision) in decisions.iter().enumerate() {
                if in_slot.contains(&i) {
                    continue;
                }
                by_scope.entry(decision.scope.clone()).or_default().push(i);
            }
            let eps = (1.0 - dcfg.contradiction_band_max).clamp(0.0, 2.0) as f32;
            for group in by_scope.values() {
                let vecs: Vec<Vec<f32>> = group.iter().map(|&i| embs[i].clone()).collect();
                for g in dbscan_cosine(&vecs, eps, 2) {
                    clusters.push((
                        g.into_iter().map(|k| group[k]).collect(),
                        ClusterKind::Embedding,
                    ));
                }
            }
        }
        for (ci, (g, _)) in clusters.iter().enumerate() {
            for &i in g {
                cluster_of.insert(i, ci);
            }
        }

        // 3) staleness / contradiction band note
        if let Some(embs) = &embeddings {
            let n = decisions.len().min(MAX_BAND_SCAN);
            let (lo, hi) = (
                dcfg.contradiction_band_min as f32,
                dcfg.contradiction_band_max as f32,
            );
            let mut pairs = 0usize;
            for i in 0..n {
                for j in (i + 1)..n {
                    if decisions[i].scope != decisions[j].scope {
                        continue;
                    }
                    if cluster_of.contains_key(&i) && cluster_of.get(&i) == cluster_of.get(&j) {
                        continue;
                    }
                    let s = cosine_sim(&embs[i], &embs[j]);
                    if s >= lo && s < hi {
                        pairs += 1;
                    }
                }
            }
            if pairs > 0 {
                report.notes.push(format!(
                    "{pairs} decision pair(s) in the contradiction band [{:.2}, {:.2}); review for staleness",
                    dcfg.contradiction_band_min, dcfg.contradiction_band_max
                ));
            }
        }

        let max_clusters = req.max_clusters.unwrap_or(dcfg.max_clusters_per_run);
        let mut skipped_no_llm = 0usize;
        let mut skipped_dry = 0usize;

        for (members, kind) in clusters {
            if cancel.is_cancelled() {
                report.cancelled = true;
                break;
            }
            if report.clusters_considered >= max_clusters {
                report
                    .notes
                    .push(format!("stopped at max_clusters={max_clusters}"));
                break;
            }
            report.clusters_considered += 1;
            let rows: Vec<&DecisionRow> = members.iter().map(|&i| &decisions[i]).collect();

            match kind {
                ClusterKind::Slot => {
                    // Newest (last; rows are ordered oldest → newest) wins.
                    let canon = rows[rows.len() - 1];
                    let olds: Vec<&DecisionRow> = rows[..rows.len() - 1].to_vec();
                    if req.dry_run {
                        report.merges += 1;
                        report.supersessions += olds.len();
                        continue;
                    }
                    let reason = format!(
                        "dream: same slot `{}`",
                        canon.slot.clone().unwrap_or_default()
                    );
                    let res = access.access(|vault| {
                        for old in &olds {
                            MemoryRepository::write_memory(
                                vault,
                                &canon.to_write(&old.name, &reason),
                            )?;
                        }
                        Ok(())
                    });
                    match res {
                        Ok(()) => {
                            report.merges += 1;
                            report.supersessions += olds.len();
                        }
                        Err(e) => report
                            .notes
                            .push(format!("slot merge failed for {}: {e}", canon.name)),
                    }
                }
                ClusterKind::Embedding => {
                    if req.dry_run {
                        skipped_dry += 1;
                        continue;
                    }
                    if !self.llm.chat_configured() {
                        skipped_no_llm += 1;
                        continue;
                    }
                    match self.llm_merge(access, &rows).await {
                        Ok(Some(n)) => {
                            report.merges += 1;
                            report.supersessions += n;
                        }
                        Ok(None) => {}
                        Err(e) => report.notes.push(format!("llm merge failed: {e}")),
                    }
                }
            }
        }

        if skipped_dry > 0 {
            report.notes.push(format!(
                "dry run: {skipped_dry} similarity cluster(s) would be sent to the LLM for merging"
            ));
        }
        if skipped_no_llm > 0 {
            report.notes.push(format!(
                "{skipped_no_llm} similarity cluster(s) skipped: LLM chat not configured"
            ));
        }
        Ok(())
    }

    /// Returns embeddings aligned with `decisions`, or `None` when unavailable.
    async fn embed_decisions(
        &self,
        decisions: &[DecisionRow],
        report: &mut DreamReport,
    ) -> Option<Vec<Vec<f32>>> {
        if !self.llm.embed_configured() {
            return None;
        }
        let mut out: Vec<Vec<f32>> = Vec::with_capacity(decisions.len());
        for chunk in decisions.chunks(EMBED_BATCH) {
            let texts: Vec<String> = chunk.iter().map(DecisionRow::text).collect();
            match self.llm.embed(&texts).await {
                Ok(e) if e.len() == chunk.len() => out.extend(e),
                Ok(_) => {
                    report
                        .notes
                        .push("merge: embedding count mismatch; using slot merge only".into());
                    return None;
                }
                Err(e) => {
                    report.notes.push(format!(
                        "merge: embeddings unavailable ({e}); using slot merge only"
                    ));
                    return None;
                }
            }
        }
        Some(out)
    }

    /// Ask the LLM whether the cluster is truly duplicate; if so write a merged decision that
    /// supersedes every member. Returns the number of supersessions.
    async fn llm_merge<A: VaultAccess + ?Sized>(
        &self,
        access: &A,
        rows: &[&DecisionRow],
    ) -> Result<Option<usize>> {
        let listing = rows
            .iter()
            .enumerate()
            .map(|(i, r)| format!("[{i}] {} — {}", r.title, truncate_chars(&r.body, 1500)))
            .collect::<Vec<_>>()
            .join("\n\n");
        let user = fence_untrusted("decision-cluster", &listing);
        let system = format!(
            "{}\n\nThe decisions below look similar. If they express the same decision, return \
             {{\"action\":\"merge\",\"title\":...,\"body\":...}} with one consolidated, \
             self-contained decision that keeps every still-valid detail. If they are distinct or \
             contradict each other, return {{\"action\":\"keep\"}}.",
            trust_boundary_preamble()
        );
        let schema = json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["merge", "keep"]},
                "title": {"type": "string"},
                "body": {"type": "string"}
            },
            "required": ["action"]
        });
        let v = self
            .llm
            .chat_json(&system, &user, "merge_decisions", &schema)
            .await?;
        if v["action"].as_str() != Some("merge") {
            return Ok(None);
        }
        let title = v["title"].as_str().unwrap_or("").trim().to_string();
        let body = v["body"].as_str().unwrap_or("").trim().to_string();
        let name = slugify(&title);
        if title.is_empty() || body.is_empty() || name.is_empty() {
            return Ok(None);
        }
        let newest = rows[rows.len() - 1];
        let merged = DecisionRow {
            name: name.clone(),
            title,
            body,
            grounds: newest.grounds.clone(),
            slot: rows.iter().rev().find_map(|r| r.slot.clone()),
            decided_at: newest.decided_at.clone(),
            scope: newest.scope.clone(),
        };
        let olds: Vec<&&DecisionRow> = rows.iter().filter(|r| r.name != name).collect();
        access.access(|vault| {
            for old in &olds {
                MemoryRepository::write_memory(
                    vault,
                    &merged.to_write(&old.name, "dream: merged near-duplicate decisions"),
                )?;
            }
            Ok(())
        })?;
        Ok(Some(olds.len()))
    }
}

// ───────────────────────────── helpers ─────────────────────────────

fn load_active_decisions(vault: &Vault) -> Result<Vec<DecisionRow>> {
    let res = MemoryRepository::read_cypher(
        vault,
        "MATCH (n:Decision) WHERE n.closedAt IS NULL \
         RETURN n.name AS name, n.title AS title, n.body AS body, n.grounds AS grounds, \
                n.slot AS slot, n.decidedAt AS decidedAt, n.scope AS scope \
         ORDER BY n.recordedAt ASC, n.name ASC",
        BTreeMap::new(),
    )?;
    let s = |r: &Value, k: &str| r[k].as_str().map(str::to_owned);
    Ok(res["rows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| {
                    let name = s(r, "name")?;
                    Some(DecisionRow {
                        title: s(r, "title")
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| name.clone()),
                        name,
                        body: s(r, "body").unwrap_or_default(),
                        grounds: s(r, "grounds").unwrap_or_default(),
                        slot: s(r, "slot").filter(|x| !x.trim().is_empty()),
                        decided_at: s(r, "decidedAt"),
                        scope: s(r, "scope").unwrap_or_else(|| "default".into()),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn distill_schema() -> Value {
    let item = json!({
        "type": "object",
        "properties": {
            "title": {"type": "string"},
            "body": {"type": "string"},
            "grounds": {"type": "string"},
            "slot": {"type": "string"},
            "topics": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["title", "body"]
    });
    json!({
        "type": "object",
        "properties": {
            "decisions": {"type": "array", "items": item},
            "gotchas": {"type": "array", "items": item},
            "standards": {"type": "array", "items": item},
            "facts": {"type": "array", "items": item}
        },
        "required": ["decisions", "gotchas", "standards", "facts"]
    })
}

#[derive(Debug, Deserialize)]
struct DistilledItem {
    title: String,
    body: String,
    #[serde(default)]
    grounds: Option<String>,
    #[serde(default)]
    slot: Option<String>,
    #[serde(default)]
    topics: Vec<String>,
}

/// Leniently turn the model's JSON into memory writes (malformed items are dropped).
fn parse_distilled(v: &Value, episode: &str) -> Vec<MemoryWrite> {
    let kinds = [
        ("decisions", NodeLabel::Decision),
        ("gotchas", NodeLabel::Gotcha),
        ("standards", NodeLabel::Standard),
        ("facts", NodeLabel::Fact),
    ];
    let mut out = Vec::new();
    for (key, label) in kinds {
        let Some(arr) = v.get(key).and_then(Value::as_array) else {
            continue;
        };
        for raw in arr.iter().take(MAX_ITEMS_PER_KIND) {
            let Ok(item) = serde_json::from_value::<DistilledItem>(raw.clone()) else {
                continue;
            };
            let title = item.title.trim().to_string();
            let body = item.body.trim().to_string();
            let name = slugify(&title);
            if title.is_empty() || body.is_empty() || name.is_empty() {
                continue;
            }
            let mut sections = BTreeMap::new();
            if let Some(g) = item
                .grounds
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty())
            {
                sections.insert("grounds".to_string(), g);
            }
            let slot = item.slot.map(|s| slugify(&s)).filter(|s| !s.is_empty());
            out.push(MemoryWrite {
                label,
                name,
                title: Some(title),
                body,
                sections,
                properties: BTreeMap::new(),
                project: None,
                topics: item
                    .topics
                    .into_iter()
                    .filter(|t| !t.trim().is_empty())
                    .collect(),
                decided_by: vec![],
                from_episode: Some(episode.to_string()),
                supersedes: None,
                supersede_reason: None,
                slot,
                pinned: false,
                status: None,
                valid_from: None,
                expires_at: None,
                embedding: None,
                scope: None,
                expected_revision: None,
                create_only: false,
                append_sections: Default::default(),
                tags: vec![],
                derived_from: None,
                sensitivity: None,
                audience: vec![],
            });
        }
    }
    out
}

fn truncate_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

// ───────────────────────────── idle dreamer ─────────────────────────────

/// Spawn a background task that runs a dream whenever dreaming is enabled and the server has
/// been idle for `dream.idle_window_secs`. A run is cancelled as soon as activity resumes, and
/// at most one dream runs per idle period.
pub fn spawn_idle_dreamer(
    coord: Arc<VaultCoordinator>,
    engine: Arc<DreamEngine>,
    clock: Arc<ActivityClock>,
    cancel: Arc<DreamCancel>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let window = engine.cfg.dream.idle_window_secs.max(1);
        let tick = Duration::from_secs((window / 4).clamp(1, 30));
        let mut interval = tokio::time::interval(tick);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_dreamed_for: Option<u64> = None;

        loop {
            interval.tick().await;
            if !engine.cfg.dream.enabled || clock.idle_secs() < window {
                continue;
            }
            let activity = clock.last_activity_ms();
            if last_dreamed_for == Some(activity) {
                continue; // already dreamed during this idle period
            }
            last_dreamed_for = Some(activity);
            cancel.reset();

            let report = {
                let run = engine.run_coordinated(
                    &coord,
                    DreamRequest {
                        dry_run: false,
                        max_clusters: None,
                    },
                    &cancel,
                );
                tokio::pin!(run);
                let mut poll = tokio::time::interval(Duration::from_secs(1));
                loop {
                    tokio::select! {
                        r = &mut run => break r,
                        _ = poll.tick() => {
                            if clock.idle_secs() < window {
                                cancel.cancel();
                            }
                        }
                    }
                }
            };

            match report {
                Ok(r) => {
                    tracing::info!(
                        distilled = r.episodes_distilled,
                        merges = r.merges,
                        supersessions = r.supersessions,
                        cancelled = r.cancelled,
                        elapsed_ms = r.elapsed_ms,
                        "dream finished"
                    );
                    let changed = r.episodes_distilled + r.merges + r.supersessions > 0;
                    if changed && engine.cfg.dream.auto_git_commit && engine.cfg.git.enabled {
                        let c = coord.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            c.sync(Some("dream: consolidate memories"))
                        })
                        .await;
                        match res {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => tracing::warn!(error = %e, "dream git sync failed"),
                            Err(e) => tracing::warn!(error = %e, "dream git sync task failed"),
                        }
                    }
                }
                Err(Error::Locked) => {
                    tracing::debug!("dream skipped: vault locked");
                    last_dreamed_for = None;
                }
                Err(e) => tracing::warn!(error = %e, "dream failed"),
            }
        }
    })
}

// ───────────────────────────── tests ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use memory_core::{EpisodeInput, EpisodeSource, VaultConfig};
    use memory_llm::MockLlm;
    use memory_store::init_vault;

    #[test]
    fn activity_clock_tracks_idle() {
        let c = ActivityClock::new();
        assert_eq!(c.idle_secs(), 0);
        c.set_last_activity_ms(c.now_ms().saturating_sub(5_000));
        assert!(c.idle_secs() >= 5);
        c.touch();
        assert_eq!(c.idle_secs(), 0);
        assert!(c.now_ms() >= c.last_activity_ms());
    }

    #[test]
    fn dream_cancel_flag() {
        let c = DreamCancel::new();
        assert!(!c.is_cancelled());
        c.cancel();
        assert!(c.is_cancelled());
        c.reset();
        assert!(!c.is_cancelled());
    }

    #[test]
    fn parse_distilled_is_lenient() {
        let v = json!({
            "decisions": [
                {"title": "Use SQLite", "body": "For storage", "grounds": "simple", "slot": "Storage Engine", "topics": ["db"]},
                {"title": "", "body": "empty title"},
                {"nope": 1}
            ],
            "facts": [{"title": "Port", "body": "8765"}]
        });
        let w = parse_distilled(&v, "ep-1");
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].label, NodeLabel::Decision);
        assert_eq!(w[0].from_episode.as_deref(), Some("ep-1"));
        assert_eq!(
            w[0].sections.get("grounds").map(String::as_str),
            Some("simple")
        );
        assert_eq!(w[0].slot, Some(slugify("Storage Engine")));
        assert_eq!(w[1].label, NodeLabel::Fact);
    }

    fn setup(dir: &std::path::Path) -> (Config, Vault) {
        init_vault(dir).unwrap();
        let cfg = Config {
            vault: VaultConfig {
                path: dir.to_path_buf(),
                ..Default::default()
            },
            ..Default::default()
        };
        let vault = Vault::open(&cfg).unwrap();
        (cfg, vault)
    }

    fn episode(key: &str) -> EpisodeInput {
        EpisodeInput {
            idempotency_key: key.into(),
            source: EpisodeSource::Manual,
            body: "We decided to use SQLite for local storage.".into(),
            summary: None,
            agent: None,
            channel: None,
            thread_ts: None,
            permalink: None,
            author: None,
            project: None,
            mentions: vec![],
            topics: vec![],
            started_at: None,
            ended_at: None,
            extract_now: false,
            external_id: None,
            scope: None,
            source_ref: None,
            segments: vec![],
            mode: Default::default(),
            sensitivity: None,
            audience: vec![],
        }
    }

    fn mock_client(dims: usize) -> LlmClient {
        let payload = json!({
            "decisions": [{"title": "Use SQLite", "body": "Local storage uses SQLite.", "slot": "storage"}],
            "gotchas": [], "standards": [], "facts": []
        });
        LlmClient::with_provider(Arc::new(MockLlm::new(payload, "", dims)))
    }

    #[tokio::test]
    async fn dry_run_counts_without_writing() {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, vault) = setup(tmp.path());
        let ep = MemoryRepository::ingest_episode(&vault, &episode("dry-1")).unwrap();

        let engine = DreamEngine::new(cfg.clone(), mock_client(cfg.llm.embed_dimensions));
        let cancel = DreamCancel::new();
        let report = engine
            .run(
                &vault,
                DreamRequest {
                    dry_run: true,
                    max_clusters: None,
                },
                &cancel,
            )
            .await
            .unwrap();

        assert!(report.dry_run);
        assert_eq!(report.episodes_distilled, 1);
        assert_eq!(report.merges, 0);
        assert!(!report.cancelled);
        let pending = MemoryRepository::unconsolidated_episodes(&vault).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0, ep.episode);
        let counts = MemoryRepository::node_counts(&vault).unwrap();
        assert!(counts.get("Decision").copied().unwrap_or(0) == 0);
    }

    #[tokio::test]
    async fn distill_writes_and_marks_consolidated() {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, vault) = setup(tmp.path());
        MemoryRepository::ingest_episode(&vault, &episode("real-1")).unwrap();

        let engine = DreamEngine::new(cfg.clone(), mock_client(cfg.llm.embed_dimensions));
        let cancel = DreamCancel::new();
        let report = engine
            .run(
                &vault,
                DreamRequest {
                    dry_run: false,
                    max_clusters: None,
                },
                &cancel,
            )
            .await
            .unwrap();

        assert_eq!(report.episodes_distilled, 1);
        assert!(MemoryRepository::unconsolidated_episodes(&vault)
            .unwrap()
            .is_empty());
        let counts = MemoryRepository::node_counts(&vault).unwrap();
        assert_eq!(counts.get("Decision").copied(), Some(1));
    }

    #[tokio::test]
    async fn cancelled_run_stops_before_distilling() {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, vault) = setup(tmp.path());
        MemoryRepository::ingest_episode(&vault, &episode("cancel-1")).unwrap();

        let engine = DreamEngine::new(cfg.clone(), mock_client(cfg.llm.embed_dimensions));
        let cancel = DreamCancel::new();
        cancel.cancel();
        let report = engine
            .run(
                &vault,
                DreamRequest {
                    dry_run: false,
                    max_clusters: None,
                },
                &cancel,
            )
            .await
            .unwrap();
        assert!(report.cancelled);
        assert_eq!(report.episodes_distilled, 0);
        assert_eq!(
            MemoryRepository::unconsolidated_episodes(&vault)
                .unwrap()
                .len(),
            1
        );
    }
}
