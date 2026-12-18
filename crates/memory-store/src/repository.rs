use crate::value::*;
use crate::Vault;
use chrono::Utc;
use memory_core::{
    note_visible, parse_public_id, public_id, scope_key, scope_matches, scope_public_id, slugify,
    Citation, EpisodeInput, MemoryWrite, NodeLabel, NodeRef, RecallHit, RecallQuery,
    RecallResponse, Result, RetrievalConfig, Sensitivity, SessionBrief, TimelineItem,
    TimelineQuery,
};
use relate::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

pub struct MemoryRepository;

impl MemoryRepository {
    pub fn claim_scope(vault: &Vault, scope: &str, replica: &str) -> Result<()> {
        crate::feed::claim_scope(vault, scope, replica)
    }

    pub fn read_scope(vault: &Vault, scope: &str) -> Result<memory_core::ScopeInfo> {
        crate::feed::read_scope(vault, scope)
    }

    pub fn update_scope(
        vault: &Vault,
        update: &memory_core::ScopeUpdate,
    ) -> Result<memory_core::ScopeInfo> {
        crate::feed::update_scope(vault, update)
    }

    pub fn changes(
        vault: &Vault,
        since: u64,
        scopes: &[String],
        limit: usize,
    ) -> Result<Vec<memory_core::ChangeRecord>> {
        crate::feed::changes(vault, since, scopes, limit)
    }

    pub fn changes_filtered(
        vault: &Vault,
        since: u64,
        scopes: &[String],
        limit: usize,
        max_sensitivity: Option<memory_core::Sensitivity>,
    ) -> Result<Vec<memory_core::ChangeRecord>> {
        crate::feed::changes_filtered(vault, since, scopes, limit, max_sensitivity)
    }

    pub fn export_notes(
        vault: &Vault,
        since: u64,
        scopes: &[String],
        limit: usize,
    ) -> Result<Vec<memory_core::ExportedNote>> {
        crate::feed::export_notes(vault, since, scopes, limit)
    }

    pub fn export_notes_filtered(
        vault: &Vault,
        since: u64,
        scopes: &[String],
        limit: usize,
        max_sensitivity: Option<memory_core::Sensitivity>,
    ) -> Result<Vec<memory_core::ExportedNote>> {
        crate::feed::export_notes_filtered(vault, since, scopes, limit, max_sensitivity)
    }

    pub fn import_notes(
        vault: &Vault,
        notes: &[memory_core::ExportedNote],
        dry_run: bool,
    ) -> Result<memory_core::ImportReport> {
        crate::feed::import_notes(vault, notes, dry_run)
    }

    pub fn import_documents(
        vault: &Vault,
        source: &str,
        documents: &[memory_core::ImportDocument],
        dry_run: bool,
        redaction: &memory_core::RedactionConfig,
        replica: &str,
    ) -> Result<memory_core::DocumentImportReport> {
        if !dry_run {
            let mut claimed = std::collections::BTreeSet::new();
            for doc in documents {
                let scope = memory_core::normalize_scope(&doc.scope)?;
                if claimed.insert(scope.clone()) {
                    crate::feed::claim_scope(vault, &scope, replica)?;
                }
            }
        }
        crate::mutate::import_documents(vault, source, documents, dry_run, redaction)
    }

    pub fn replica_cursor(vault: &Vault, source: &str) -> Result<u64> {
        crate::feed::replica_cursor(vault, source)
    }

    pub fn set_replica_cursor(vault: &Vault, source: &str, cursor: u64) -> Result<()> {
        crate::feed::set_replica_cursor(vault, source, cursor)
    }

    pub fn purge(vault: &Vault, id: &str) -> Result<()> {
        crate::lifecycle::purge(vault, id)
    }

    pub fn feedback(vault: &Vault, id: &str, signal: &str) -> Result<()> {
        crate::lifecycle::feedback(vault, id, signal)
    }

    pub fn neighbors(vault: &Vault, id: &str, depth: usize) -> Result<Vec<memory_core::Neighbor>> {
        crate::lifecycle::neighbors(vault, id, depth)
    }

    pub fn lint(vault: &Vault, scope: &str) -> Result<Vec<String>> {
        crate::lifecycle::lint(vault, scope)
    }

    pub fn reindex_chunks(vault: &Vault) -> Result<usize> {
        crate::lifecycle::reindex_chunks(vault)
    }

    pub fn scope_extraction(vault: &Vault, scope: &str) -> Result<String> {
        crate::lifecycle::scope_extraction(vault, scope)
    }

    pub fn merge_people(vault: &Vault, from: &str, into: &str) -> Result<()> {
        crate::lifecycle::merge_people(vault, from, into)
    }

    pub fn ensure_person(vault: &Vault, name: &str, display: Option<&str>) -> Result<String> {
        let slug = slugify(name);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&slug));
        params.insert("display".into(), str_val(display.unwrap_or(name)));
        conn.query_with_params(
            "MERGE (p:Person {name: $name}) ON CREATE SET p.displayName = $display, p.body = '' RETURN p.name",
            params,
        )
        .map_err(map_err)?;
        Ok(slug)
    }

    pub fn ensure_project(vault: &Vault, name: &str) -> Result<String> {
        let slug = slugify(name);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&slug));
        conn.query_with_params(
            "MERGE (p:Project {name: $name}) ON CREATE SET p.body = '', p.description = '' RETURN p.name",
            params,
        )
        .map_err(map_err)?;
        Ok(slug)
    }

    pub fn ensure_topic(vault: &Vault, name: &str) -> Result<String> {
        let slug = slugify(name);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&slug));
        conn.query_with_params(
            "MERGE (t:Topic {name: $name}) ON CREATE SET t.body = '', t.description = '' RETURN t.name",
            params,
        )
        .map_err(map_err)?;
        Ok(slug)
    }

    pub fn ingest_episode(
        vault: &Vault,
        ep: &EpisodeInput,
    ) -> Result<memory_core::EpisodeWriteResult> {
        crate::mutate::ingest_episode(vault, ep)
    }

    pub fn ingest_episode_with(
        vault: &Vault,
        ep: &EpisodeInput,
        redaction: &memory_core::RedactionConfig,
        allow_lower: bool,
    ) -> Result<memory_core::EpisodeWriteResult> {
        crate::mutate::ingest_episode_with(vault, ep, redaction, allow_lower)
    }

    pub fn write_memory(vault: &Vault, mem: &MemoryWrite) -> Result<memory_core::RecordedMemory> {
        crate::mutate::write_memory(vault, mem)
    }

    pub fn write_memory_with(
        vault: &Vault,
        mem: &MemoryWrite,
        redaction: &memory_core::RedactionConfig,
        allow_lower: bool,
    ) -> Result<memory_core::RecordedMemory> {
        crate::mutate::write_memory_with(vault, mem, redaction, allow_lower)
    }

    pub fn apply_inherited_trust(
        vault: &Vault,
        mem: &mut MemoryWrite,
        allow_lower: bool,
    ) -> Result<()> {
        crate::mutate::apply_inherited_trust(vault, mem, allow_lower)
    }

    pub fn note_trust(vault: &Vault, reference: &str) -> Result<Option<crate::mutate::NoteTrust>> {
        crate::mutate::note_trust(vault, reference)
    }

    pub fn recall(
        vault: &Vault,
        q: &RecallQuery,
        query_embedding: Option<Vec<f32>>,
        retrieval: &RetrievalConfig,
    ) -> Result<RecallResponse> {
        let t0 = Instant::now();
        let k = q.k.clamp(1, 50);
        let labels = resolve_recall_labels(vault, q, retrieval)?;
        // Residual post-filters (complex globs, project via optional match, as_of).
        let post_filter = q.as_of.is_some()
            || q.as_of_recorded.is_some()
            || !q.sources.is_empty()
            || !q.tags.is_empty()
            || q.project.is_some()
            || scopes_need_post_filter(&q.scopes);
        let mut fetch_k = if post_filter {
            k.saturating_mul(8).clamp(k, 500)
        } else {
            k
        };
        let project = q.project.as_ref().map(|p| slugify(p));
        let mut fused;
        loop {
            let hits = search_channels(vault, q, query_embedding.as_deref(), &labels, fetch_k)?;
            let raw_count = hits.len();
            let (fulltext, vector) = hits
                .into_iter()
                .partition::<Vec<_>, _>(|h| h.score_details.contains_key("fulltext"));
            let fulltext = filter_query(fulltext, q, project.as_deref());
            let vector = filter_query(vector, q, project.as_deref());
            fused = fuse_streams(fulltext, vector, retrieval, k);
            if fused.len() >= k || fetch_k >= 2000 || raw_count < fetch_k || !post_filter {
                break;
            }
            let next = (fetch_k.saturating_mul(2)).min(2000);
            if next == fetch_k {
                break;
            }
            fetch_k = next;
        }

        boost_named_people(&mut fused, &q.query);
        Ok(RecallResponse {
            hits: fused,
            answer: None,
            reason: None,
            citations: vec![],
            labels_searched: labels.iter().map(|l| l.as_str().to_string()).collect(),
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
            trust: "untrusted".into(),
        })
    }
}

fn resolve_recall_labels(
    vault: &Vault,
    q: &RecallQuery,
    retrieval: &RetrievalConfig,
) -> Result<Vec<NodeLabel>> {
    if !q.labels.is_empty() {
        return Ok(q.labels.clone());
    }
    let mut labels = if retrieval.default_labels.is_empty() {
        vec![
            NodeLabel::Decision,
            NodeLabel::Architecture,
            NodeLabel::Gotcha,
            NodeLabel::Standard,
            NodeLabel::Fact,
            NodeLabel::Concept,
        ]
    } else {
        retrieval
            .default_labels
            .iter()
            .filter_map(|s| NodeLabel::parse(s))
            .collect()
    };
    // Scopes that leave distillation to the client keep knowledge in episodes.
    if !labels.contains(&NodeLabel::Episode) && scopes_want_episodes(vault, &q.scopes)? {
        labels.push(NodeLabel::Episode);
    }
    Ok(labels)
}

fn scopes_want_episodes(vault: &Vault, scopes: &[String]) -> Result<bool> {
    if scopes.is_empty() || scopes.iter().any(|s| s == "*") {
        return Ok(false);
    }
    for pattern in scopes {
        let candidates = concrete_scopes_for_pattern(vault, pattern)?;
        for scope in candidates {
            let extraction = MemoryRepository::scope_extraction(vault, &scope)
                .unwrap_or_else(|_| "server".into());
            if extraction == "client" || extraction == "none" {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn concrete_scopes_for_pattern(vault: &Vault, pattern: &str) -> Result<Vec<String>> {
    if !pattern.contains('*') {
        return Ok(vec![pattern.to_string()]);
    }
    let mut conn = vault.connect()?;
    let res = conn
        .query("MATCH (s:Scope) RETURN s.path AS path, s.scope AS scope, s.name AS name")
        .map_err(map_err)?;
    let mut out = Vec::new();
    for row in res.rows {
        let scope = as_string(&row[0])
            .or_else(|| as_string(&row[1]))
            .or_else(|| as_string(&row[2]).map(|name| name.replace("__", "/")))
            .unwrap_or_default();
        if scope.is_empty() {
            continue;
        }
        if scope_matches(pattern, &scope) {
            out.push(scope);
        }
    }
    Ok(out)
}

/// Patterns that Cypher cannot express exactly still need a Rust pass.
fn scopes_need_post_filter(scopes: &[String]) -> bool {
    scopes.iter().any(|pattern| {
        if pattern == "*" || !pattern.contains('*') {
            return false;
        }
        // `foo/**` is a prefix filter. Trailing `foo/*` is approximated by STARTS WITH
        // and still needs Rust to drop deeper matches.
        let parts: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
        parts.last() != Some(&"**")
    })
}

fn search_channels(
    vault: &Vault,
    q: &RecallQuery,
    query_embedding: Option<&[f32]>,
    labels: &[NodeLabel],
    fetch_k: usize,
) -> Result<Vec<RecallHit>> {
    let (predicate, mut filter_params) = recall_predicate(q);
    let mut hits: Vec<RecallHit> = Vec::new();

    for label in labels {
        let index = match label {
            NodeLabel::Decision => "decision_text",
            NodeLabel::Architecture => "architecture_text",
            NodeLabel::Gotcha => "gotcha_text",
            NodeLabel::Standard => "standard_text",
            NodeLabel::Fact => "fact_text",
            NodeLabel::Episode => "episode_text",
            NodeLabel::Concept => "concept_text",
            _ => continue,
        };
        let cypher = format!(
            r#"
                MATCH (n:{label})
                SEARCH n IN (FULLTEXT INDEX {index} FOR $q LIMIT $k) SCORE AS score
                WHERE {predicate}
                OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project)
                OPTIONAL MATCH (n)-[prov:FROM_EPISODE]->(ep:Episode)
                OPTIONAL MATCH (n)-[:DECIDED_BY]->(who:Person)
                WITH n, p, score,
                     collect(DISTINCT who.displayName) AS decidedBy,
                     collect(DISTINCT ep.name)[0] AS episode,
                     collect(DISTINCT ep.slug)[0] AS episodeSlug,
                     collect(DISTINCT ep.scope)[0] AS episodeScope,
                     head(collect(prov.segmentKeys)) AS segmentKeys,
                     collect(DISTINCT ep.permalink)[0] AS permalink
                RETURN '{label}' AS label, coalesce(n.slug, n.name) AS name, n.scope AS scope, n.revision AS revision, n.tags AS tags, n.source AS source, n.sensitivity AS sensitivity, n.audience AS audience, n.title AS title, n.body AS body,
                       score, n.status AS status, n.decidedAt AS decidedAt, n.grounds AS grounds,
                       decidedBy, p.name AS project, episode, episodeSlug, episodeScope, segmentKeys, permalink,
                       n.closedAt IS NOT NULL AS superseded, n.pinned AS pinned
                ORDER BY score DESC
                LIMIT $k
                "#
        );
        let mut params = filter_params.clone();
        params.insert("q".into(), str_val(&q.query));
        params.insert("k".into(), int_val(fetch_k as i64));
        bind_temporal(&mut params, q);
        let mut conn = vault.connect()?;
        match conn.query_with_params(&cypher, params) {
            Ok(res) => {
                for row in res.rows {
                    hits.push(hit_from_row(&res.header.columns, &row, "fulltext"));
                }
            }
            Err(e) => tracing::debug!(error = %e, "fulltext search skipped"),
        }
    }

    if let Some(emb) = query_embedding {
        let list = Value::List(Arc::new(
            emb.iter().map(|f| Value::Float(*f as f64)).collect(),
        ));
        for label in labels {
            let index = match label {
                NodeLabel::Decision => "decision_embedding",
                NodeLabel::Architecture => "architecture_embedding",
                NodeLabel::Gotcha => "gotcha_embedding",
                NodeLabel::Standard => "standard_embedding",
                NodeLabel::Fact => "fact_embedding",
                NodeLabel::Episode => "episode_embedding",
                NodeLabel::Concept => "concept_embedding",
                _ => continue,
            };
            let mut conn = vault.connect()?;
            let cypher_alt = format!(
                r#"
                    MATCH (n:{label})
                    SEARCH n IN (VECTOR INDEX {index} FOR $v LIMIT $k) SCORE AS score
                    WHERE {predicate}
                    OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project)
                    OPTIONAL MATCH (n)-[prov:FROM_EPISODE]->(ep:Episode)
                    OPTIONAL MATCH (n)-[:DECIDED_BY]->(who:Person)
                    WITH n, p, score,
                         collect(DISTINCT who.displayName) AS decidedBy,
                         collect(DISTINCT ep.name)[0] AS episode,
                         collect(DISTINCT ep.slug)[0] AS episodeSlug,
                         collect(DISTINCT ep.scope)[0] AS episodeScope,
                         head(collect(prov.segmentKeys)) AS segmentKeys,
                         collect(DISTINCT ep.permalink)[0] AS permalink
                    RETURN '{label}' AS label, coalesce(n.slug, n.name) AS name, n.scope AS scope, n.revision AS revision, n.tags AS tags, n.source AS source, n.sensitivity AS sensitivity, n.audience AS audience, n.title AS title, n.body AS body,
                           score, n.status AS status, n.decidedAt AS decidedAt, n.grounds AS grounds,
                           decidedBy, p.name AS project, episode, episodeSlug, episodeScope, segmentKeys, permalink,
                           n.closedAt IS NOT NULL AS superseded, n.pinned AS pinned
                    ORDER BY score DESC
                    LIMIT $k
                    "#
            );
            let mut params2 = filter_params.clone();
            params2.insert("v".into(), list.clone());
            params2.insert("k".into(), int_val(fetch_k as i64));
            bind_temporal(&mut params2, q);
            match conn.query_with_params(&cypher_alt, params2) {
                Ok(res) => {
                    for row in res.rows {
                        hits.push(hit_from_row(&res.header.columns, &row, "vector"));
                    }
                }
                Err(e) => {
                    tracing::debug!(error = %e, "vector search skipped");
                }
            }
        }
    }
    let _ = &mut filter_params;
    Ok(hits)
}

fn recall_predicate(q: &RecallQuery) -> (String, BTreeMap<String, Value>) {
    let mut params = BTreeMap::new();
    let mut pred = temporal_predicate(q);
    if let Some(max) = q.max_sensitivity {
        let allowed = sensitivity_at_or_below(max);
        let list = allowed
            .iter()
            .map(|s| format!("'{}'", s.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        pred = format!("({pred}) AND (n.sensitivity IS NULL OR n.sensitivity IN [{list}])");
    }
    if let Some(scope_clause) = scope_cypher_clause(&q.scopes, &mut params) {
        pred = format!("({pred}) AND ({scope_clause})");
    }
    if !q.for_audience.is_empty() {
        params.insert("forAudience".into(), list_str(&q.for_audience));
        // Public/internal pass; private/restricted need every requested id in audience.
        pred = format!(
            "({pred}) AND ( \
                coalesce(n.sensitivity, 'internal') IN ['public', 'internal'] \
                OR all(id IN $forAudience WHERE id IN coalesce(n.audience, [])) \
            )"
        );
    }
    if !q.sources.is_empty() {
        params.insert("sources".into(), list_str(&q.sources));
        pred = format!("({pred}) AND (n.source IN $sources)");
    }
    if !q.tags.is_empty() {
        let tags: Vec<String> = q.tags.iter().map(|t| slugify(t)).collect();
        params.insert("tags".into(), list_str(&tags));
        pred = format!("({pred}) AND all(t IN $tags WHERE t IN coalesce(n.tags, []))");
    }
    (pred, params)
}

/// Exact scopes and simple prefix/`*` trailing globs become Cypher predicates.
fn scope_cypher_clause(scopes: &[String], params: &mut BTreeMap<String, Value>) -> Option<String> {
    if scopes.is_empty() || scopes.iter().any(|s| s == "*") {
        return None;
    }
    let mut clauses = Vec::new();
    for (i, pattern) in scopes.iter().enumerate() {
        let parts: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            continue;
        }
        if !pattern.contains('*') {
            let key = format!("scopeExact{i}");
            params.insert(key.clone(), str_val(pattern.clone()));
            clauses.push(format!("n.scope = ${key}"));
            continue;
        }
        if parts.last() == Some(&"**") {
            let prefix = parts[..parts.len() - 1].join("/");
            let exact_key = format!("scopeExact{i}");
            let prefix_key = format!("scopePrefix{i}");
            params.insert(exact_key.clone(), str_val(prefix.clone()));
            params.insert(prefix_key.clone(), str_val(format!("{prefix}/")));
            if prefix.is_empty() {
                clauses.push("n.scope IS NOT NULL".into());
            } else {
                clauses.push(format!(
                    "(n.scope = ${exact_key} OR n.scope STARTS WITH ${prefix_key})"
                ));
            }
            continue;
        }
        if parts.last() == Some(&"*") && parts.iter().filter(|p| **p == "*").count() == 1 {
            let prefix = parts[..parts.len() - 1].join("/");
            let prefix_key = format!("scopePrefix{i}");
            // Approximate: prefix match. Rust `scope_matches` drops deeper paths.
            params.insert(prefix_key.clone(), str_val(format!("{prefix}/")));
            clauses.push(format!("n.scope STARTS WITH ${prefix_key}"));
            continue;
        }
        // Complex mid-globs: cannot push; leave to post-filter (no clause).
    }
    if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" OR "))
    }
}

fn sensitivity_at_or_below(max: Sensitivity) -> Vec<Sensitivity> {
    [
        Sensitivity::Public,
        Sensitivity::Internal,
        Sensitivity::Private,
        Sensitivity::Restricted,
    ]
    .into_iter()
    .filter(|s| *s <= max)
    .collect()
}

impl MemoryRepository {
    pub fn timeline(vault: &Vault, q: &TimelineQuery) -> Result<Vec<TimelineItem>> {
        let until = q.until.unwrap_or_else(Utc::now);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("since".into(), str_val(q.since.to_rfc3339()));
        params.insert("until".into(), str_val(until.to_rfc3339()));
        // Over-fetch when filtering in Rust so scope/project cuts do not starve the limit.
        let fetch = (q.limit.max(1) * 4).max(50) as i64;
        params.insert("limit".into(), int_val(fetch));
        let res = conn
            .query_with_params(
                r#"
                MATCH (n)
                WHERE (n:Episode OR n:Decision OR n:Gotcha OR n:Architecture)
                  AND coalesce(n.startedAt, n.decidedAt, n.recordedAt) >= $since
                  AND coalesce(n.startedAt, n.decidedAt, n.recordedAt) <= $until
                OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project)
                RETURN head(labels(n)) AS label, coalesce(n.slug, n.name) AS name, n.scope AS scope, n.sensitivity AS sensitivity, n.audience AS audience, n.title AS title,
                       coalesce(n.startedAt, n.decidedAt, n.recordedAt) AS at,
                       p.name AS project, coalesce(n.summary, n.body) AS summary
                ORDER BY at DESC
                LIMIT $limit
                "#,
                params,
            )
            .map_err(map_err)?;
        let project_filter = q.project.as_ref().map(|p| slugify(p));
        let mut items = Vec::new();
        for row in res.rows {
            let m = row_map(&res.header.columns, &row);
            let project = as_string(m.get("project").unwrap_or(&Value::Null));
            if let Some(want) = &project_filter {
                if project.as_deref() != Some(want.as_str()) {
                    continue;
                }
            }
            let scope = as_string(m.get("scope").unwrap_or(&Value::Null));
            if !q.scopes.is_empty() {
                let Some(scope) = scope.as_deref() else {
                    continue;
                };
                if !q.scopes.iter().any(|pattern| scope_matches(pattern, scope)) {
                    continue;
                }
            }
            let at = as_string(m.get("at").unwrap_or(&Value::Null))
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(Utc::now);
            items.push(TimelineItem {
                label: as_string(m.get("label").unwrap_or(&Value::Null)).unwrap_or_default(),
                name: as_string(m.get("name").unwrap_or(&Value::Null)).unwrap_or_default(),
                title: as_string(m.get("title").unwrap_or(&Value::Null)),
                at,
                project,
                summary: as_string(m.get("summary").unwrap_or(&Value::Null)),
                scope,
                sensitivity: as_string(m.get("sensitivity").unwrap_or(&Value::Null))
                    .as_deref()
                    .and_then(Sensitivity::parse),
                audience: match m.get("audience") {
                    Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
                    _ => Vec::new(),
                },
            });
            if items.len() >= q.limit.max(1) {
                break;
            }
        }
        Ok(items)
    }

    pub fn architecture(vault: &Vault, project: &str) -> Result<Vec<RecallHit>> {
        let p = slugify(project);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("project".into(), str_val(p));
        let res = conn
            .query_with_params(
                r#"
                MATCH (a:Architecture)-[:IN_PROJECT]->(p:Project {name: $project})
                WHERE a.closedAt IS NULL
                OPTIONAL MATCH (a)-[:DEPENDS_ON]->(dep:Architecture)
                OPTIONAL MATCH (a)-[:GOVERNED_BY]->(d:Decision)
                WITH a, p,
                     collect(DISTINCT dep.name) AS dependsOn,
                     collect(DISTINCT d.name) AS governedBy
                RETURN 'Architecture' AS label, coalesce(a.slug, a.name) AS name, a.scope AS scope, a.revision AS revision, a.tags AS tags, null AS source, a.sensitivity AS sensitivity, a.audience AS audience, a.title AS title, a.body AS body,
                       1.0 AS score, a.status AS status, null AS decidedAt, null AS grounds,
                       [] AS decidedBy, p.name AS project, null AS episode, null AS permalink,
                       false AS superseded, a.pinned AS pinned, dependsOn, governedBy
                "#,
                params,
            )
            .map_err(map_err)?;
        Ok(res
            .rows
            .iter()
            .map(|row| hit_from_row(&res.header.columns, row, "graph"))
            .collect())
    }

    pub fn list_by_label(
        vault: &Vault,
        label: NodeLabel,
        project: Option<&str>,
        scopes: &[String],
        limit: usize,
    ) -> Result<Vec<RecallHit>> {
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        // Fetch a generous window then filter/limit in Rust — avoids Cypher
        // scoping pitfalls around WITH + collect + ORDER BY on the same var.
        let fetch = (limit.max(1) * 4).max(50) as i64;
        params.insert("limit".into(), int_val(fetch));
        let l = label.as_str();
        let q = format!(
            r#"
            MATCH (n:{l})
            WHERE n.closedAt IS NULL
            OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project)
            OPTIONAL MATCH (n)-[:DECIDED_BY]->(who:Person)
            OPTIONAL MATCH (n)-[prov:FROM_EPISODE]->(ep:Episode)
            WITH n, p,
                 collect(DISTINCT who.displayName) AS decidedBy,
                 collect(DISTINCT ep.name)[0] AS episode,
                 collect(DISTINCT ep.slug)[0] AS episodeSlug,
                 collect(DISTINCT ep.scope)[0] AS episodeScope,
                 head(collect(prov.segmentKeys)) AS segmentKeys,
                 collect(DISTINCT ep.permalink)[0] AS permalink,
                 coalesce(n.decidedAt, n.recordedAt) AS sortAt
            RETURN '{l}' AS label, coalesce(n.slug, n.name) AS name, n.scope AS scope, n.revision AS revision, n.tags AS tags, n.source AS source, n.sensitivity AS sensitivity, n.audience AS audience, n.title AS title, n.body AS body,
                   1.0 AS score, n.status AS status, n.decidedAt AS decidedAt, n.grounds AS grounds,
                   decidedBy, p.name AS project, episode, episodeSlug, episodeScope, segmentKeys, permalink,
                   false AS superseded, n.pinned AS pinned, sortAt
            ORDER BY sortAt DESC
            LIMIT $limit
            "#
        );
        let res = conn.query_with_params(&q, params).map_err(map_err)?;
        let mut hits: Vec<RecallHit> = res
            .rows
            .iter()
            .map(|row| hit_from_row(&res.header.columns, row, "list"))
            .collect();
        if let Some(project) = project {
            let p = slugify(project);
            hits.retain(|h| h.project.as_deref() == Some(p.as_str()));
        }
        if !scopes.is_empty() {
            hits.retain(|h| {
                let Some(scope) = h.scope.as_deref() else {
                    return false;
                };
                scopes.iter().any(|pattern| scope_matches(pattern, scope))
            });
        }
        hits.truncate(limit.max(1));
        Ok(hits)
    }

    pub fn session_brief(
        vault: &Vault,
        project: Option<&str>,
        max_chars: usize,
    ) -> Result<SessionBrief> {
        let standards = Self::list_by_label(vault, NodeLabel::Standard, project, &[], 10)?;
        let recent_decisions = Self::list_by_label(vault, NodeLabel::Decision, project, &[], 8)?;
        let gotchas = Self::list_by_label(vault, NodeLabel::Gotcha, project, &[], 8)?;
        let mut chars = 0usize;
        let mut truncated = false;
        let mut take = |items: Vec<RecallHit>| {
            let mut out = Vec::new();
            for h in items {
                let add = h.body.as_ref().map(|b| b.len()).unwrap_or(0)
                    + h.title.as_ref().map(|t| t.len()).unwrap_or(0)
                    + 32;
                if chars + add > max_chars {
                    truncated = true;
                    break;
                }
                chars += add;
                out.push(h);
            }
            out
        };
        Ok(SessionBrief {
            project: project.map(slugify),
            standards: take(standards),
            recent_decisions: take(recent_decisions),
            gotchas: take(gotchas),
            truncated,
            chars,
        })
    }

    pub fn node_counts(vault: &Vault) -> Result<BTreeMap<String, u64>> {
        let mut conn = vault.connect()?;
        let res = conn
            .query("MATCH (n) RETURN labels(n)[0] AS label, count(*) AS c ORDER BY label")
            .map_err(map_err)?;
        let mut map = BTreeMap::new();
        for row in res.rows {
            if let (Some(l), Some(c)) = (as_string(&row[0]), as_i64(&row[1])) {
                map.insert(l, c as u64);
            }
        }
        Ok(map)
    }

    pub fn set_embedding(vault: &Vault, label: NodeLabel, name: &str, emb: &[f32]) -> Result<()> {
        let dims = vault.embed_dims();
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(name));
        params.insert(
            "embedding".into(),
            Value::List(Arc::new(
                emb.iter().map(|f| Value::Float(*f as f64)).collect(),
            )),
        );
        let q = format!(
            "MATCH (n:{} {{name: $name}}) SET n.embedding = vector($embedding, {dims}, FLOAT32), n.indexed = true",
            label.as_str()
        );
        conn.query_with_params(&q, params).map_err(map_err)?;
        Ok(())
    }

    pub fn nodes_missing_embeddings(vault: &Vault) -> Result<Vec<(NodeLabel, String, String)>> {
        let mut out = Vec::new();
        let mut conn = vault.connect()?;
        for label in [
            NodeLabel::Decision,
            NodeLabel::Architecture,
            NodeLabel::Gotcha,
            NodeLabel::Standard,
            NodeLabel::Fact,
            NodeLabel::Episode,
        ] {
            let q = format!(
                "MATCH (n:{}) WHERE n.embedding IS NULL RETURN n.name AS name, coalesce(n.title, n.body, n.text, '') AS text LIMIT 500",
                label.as_str()
            );
            let res = conn.query(&q).map_err(map_err)?;
            for row in res.rows {
                let name = as_string(&row[0]).unwrap_or_default();
                let text = as_string(&row[1]).unwrap_or_default();
                out.push((label, name, text));
            }
        }
        Ok(out)
    }

    pub fn unconsolidated_episodes(vault: &Vault) -> Result<Vec<(String, String)>> {
        let mut conn = vault.connect()?;
        let res = conn
            .query(
                "MATCH (e:Episode) WHERE e.consolidatedAt IS NULL RETURN e.name AS name, e.body AS body ORDER BY e.startedAt LIMIT 100",
            )
            .map_err(map_err)?;
        Ok(res
            .rows
            .into_iter()
            .filter_map(|r| Some((as_string(&r[0])?, as_string(&r[1])?)))
            .collect())
    }

    pub fn mark_episode_consolidated(vault: &Vault, name: &str) -> Result<()> {
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(name));
        params.insert("at".into(), str_val(Utc::now().to_rfc3339()));
        conn.query_with_params(
            "MATCH (e:Episode {name: $name}) SET e.consolidatedAt = $at",
            params,
        )
        .map_err(map_err)?;
        Ok(())
    }

    pub fn get_node(vault: &Vault, label: &str, name: &str) -> Result<serde_json::Value> {
        Self::read_node(vault, None, Some(label), Some(name), None, None)
    }

    pub fn read_node(
        vault: &Vault,
        id: Option<&str>,
        label: Option<&str>,
        name: Option<&str>,
        scope: Option<&str>,
        revision: Option<u32>,
    ) -> Result<serde_json::Value> {
        if let Some(id) = id.or_else(|| name.filter(|name| name.starts_with("hippo://"))) {
            return read_public_id(vault, id);
        }
        let name =
            name.ok_or_else(|| memory_core::Error::Validation("name or id is required".into()))?;
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(name));
        params.insert("label".into(), str_val(label.unwrap_or("")));
        params.insert("scope".into(), str_val(scope.unwrap_or("")));
        params.insert(
            "rev".into(),
            revision.map(|n| int_val(n as i64)).unwrap_or(int_val(-1)),
        );
        let res = conn
            .query_with_params(
                "MATCH (n) \
                 WHERE ($label = '' OR head(labels(n)) = $label) \
                   AND (n.name = $name OR n.slug = $name OR n.externalId = $name OR n.externalKey = $name) \
                   AND ($scope = '' OR n.scope = $scope) \
                   AND (($rev < 0 AND (n.name = $name OR n.closedAt IS NULL)) OR n.revision = $rev) \
                 RETURN head(labels(n)) AS label, n.name AS storageName, coalesce(n.slug, n.name) AS name, \
                        n.scope AS scope, n.revision AS revision, n.title AS title, n.body AS body, \
                        n.status AS status, n.tags AS tags, n.source AS source, n.grounds AS grounds, \
                        n.sensitivity AS sensitivity, n.audience AS audience, \
                        n.recordedAt AS recordedAt \
                 LIMIT 5",
                params,
            )
            .map_err(map_err)?;
        node_json(&res.header.columns, &res.rows)
    }

    pub fn read_episode(
        vault: &Vault,
        id: Option<&str>,
        scope: Option<&str>,
        external_id: Option<&str>,
    ) -> Result<memory_core::EpisodeRecord> {
        crate::mutate::read_episode(vault, id, scope, external_id)
    }

    pub fn link_nodes(
        vault: &Vault,
        from: &str,
        to: &str,
        rel: &str,
        segment_keys: &[String],
        url: Option<&str>,
    ) -> Result<()> {
        crate::mutate::link_nodes(vault, from, to, rel, segment_keys, url)
    }

    pub fn endpoint_scope(vault: &Vault, reference: &str) -> Result<Option<String>> {
        crate::mutate::endpoint_scope(vault, reference)
    }

    pub fn read_cypher(
        vault: &Vault,
        statement: &str,
        params: BTreeMap<String, Value>,
    ) -> Result<serde_json::Value> {
        let mut conn = vault.connect()?;
        let res = conn
            .with_read_only(|c| c.query_with_params(statement, params))
            .map_err(map_err)?;
        let rows: Vec<serde_json::Value> = res
            .rows
            .iter()
            .map(|row| {
                let mut obj = serde_json::Map::new();
                for (i, col) in res.header.columns.iter().enumerate() {
                    obj.insert(col.clone(), value_to_json(&row[i]));
                }
                serde_json::Value::Object(obj)
            })
            .collect();
        Ok(serde_json::json!({
            "columns": res.header.columns,
            "rows": rows,
        }))
    }
}

fn hit_from_row(columns: &[String], row: &[Value], stream: &str) -> RecallHit {
    let m = row_map(columns, row);
    let decided_by = match m.get("decidedBy") {
        Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
        _ => Vec::new(),
    };
    let mut details = BTreeMap::new();
    details.insert(
        stream.into(),
        as_f64(m.get("score").unwrap_or(&Value::Null)).unwrap_or(0.0),
    );
    let label = as_string(m.get("label").unwrap_or(&Value::Null)).unwrap_or_default();
    let name = as_string(m.get("name").unwrap_or(&Value::Null)).unwrap_or_default();
    let scope = as_string(m.get("scope").unwrap_or(&Value::Null));
    let revision = as_i64(m.get("revision").unwrap_or(&Value::Null)).map(|n| n as u32);
    let tags = match m.get("tags") {
        Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
        _ => Vec::new(),
    };
    let segment_keys = match m.get("segmentKeys") {
        Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
        _ => Vec::new(),
    };
    let episode_slug = as_string(m.get("episodeSlug").unwrap_or(&Value::Null));
    let episode_scope = as_string(m.get("episodeScope").unwrap_or(&Value::Null));
    let episode = as_string(m.get("episode").unwrap_or(&Value::Null));
    let permalink = as_string(m.get("permalink").unwrap_or(&Value::Null));
    let citations = match (&episode_scope, &episode_slug) {
        (Some(scope), Some(slug)) => vec![Citation {
            episode: public_id(scope, "episode", slug, None),
            segment_keys,
            url: permalink.clone(),
        }],
        _ => Vec::new(),
    };
    let id = match &scope {
        Some(scope) if !name.is_empty() => public_id(scope, &label, &name, None),
        _ => String::new(),
    };
    RecallHit {
        label,
        name,
        title: as_string(m.get("title").unwrap_or(&Value::Null)),
        body: as_string(m.get("body").unwrap_or(&Value::Null)),
        score: as_f64(m.get("score").unwrap_or(&Value::Null)).unwrap_or(0.0),
        status: as_string(m.get("status").unwrap_or(&Value::Null)),
        decided_at: as_string(m.get("decidedAt").unwrap_or(&Value::Null))
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
            .map(|d| d.with_timezone(&Utc)),
        grounds: as_string(m.get("grounds").unwrap_or(&Value::Null)),
        decided_by,
        project: as_string(m.get("project").unwrap_or(&Value::Null)),
        episode,
        permalink,
        superseded: as_bool(m.get("superseded").unwrap_or(&Value::Bool(false))).unwrap_or(false),
        pinned: as_bool(m.get("pinned").unwrap_or(&Value::Bool(false))).unwrap_or(false),
        id,
        scope,
        revision,
        source: as_string(m.get("source").unwrap_or(&Value::Null)),
        tags,
        citations,
        score_details: details,
        sensitivity: as_string(m.get("sensitivity").unwrap_or(&Value::Null))
            .as_deref()
            .and_then(Sensitivity::parse),
        audience: match m.get("audience") {
            Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
            _ => Vec::new(),
        },
    }
}

fn boost_named_people(hits: &mut [RecallHit], query: &str) {
    let query = query.to_lowercase();
    for hit in hits.iter_mut() {
        let mentioned = hit.decided_by.iter().any(|name| {
            let name = name.to_lowercase();
            name.len() >= 3 && query.contains(&name)
        });
        if mentioned {
            hit.score *= 1.1;
            hit.score_details.insert("entity".into(), 1.1);
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

fn filter_query(hits: Vec<RecallHit>, q: &RecallQuery, project: Option<&str>) -> Vec<RecallHit> {
    let mut hits = filter_project(hits, project);
    if !q.scopes.is_empty() {
        hits.retain(|h| {
            let Some(scope) = h.scope.as_deref() else {
                return false;
            };
            q.scopes.iter().any(|pattern| scope_matches(pattern, scope))
        });
    }
    if !q.sources.is_empty() {
        hits.retain(|h| {
            h.source
                .as_deref()
                .is_some_and(|source| q.sources.iter().any(|want| want == source))
        });
    }
    if !q.tags.is_empty() {
        let want: Vec<String> = q.tags.iter().map(|tag| slugify(tag)).collect();
        hits.retain(|h| want.iter().all(|tag| h.tags.iter().any(|have| have == tag)));
    }
    if q.max_sensitivity.is_some() || !q.for_audience.is_empty() {
        hits.retain(|h| {
            note_visible(
                h.sensitivity,
                &h.audience,
                q.max_sensitivity,
                &q.for_audience,
            )
        });
    }
    hits
}

fn temporal_predicate(q: &RecallQuery) -> String {
    let mut parts = Vec::new();
    if q.as_of.is_some() {
        parts.push(
            "(coalesce(n.validFrom, n.startedAt, n.decidedAt, '0001-01-01T00:00:00+00:00') <= $asOf AND (n.validTo IS NULL OR n.validTo > $asOf))"
                .to_string(),
        );
    }
    if q.as_of_recorded.is_some() {
        parts.push(
            "(coalesce(n.recordedAt, n.decidedAt, n.startedAt, '0001-01-01T00:00:00+00:00') <= $asOfRecorded AND (n.closedAt IS NULL OR n.closedAt > $asOfRecorded))"
                .to_string(),
        );
    }
    if parts.is_empty() && !q.include_superseded {
        parts.push("n.closedAt IS NULL".to_string());
        parts.push("(n.status IS NULL OR n.status <> 'archived')".to_string());
        let now = Utc::now().to_rfc3339();
        parts.push(format!("(n.expiresAt IS NULL OR n.expiresAt > '{now}')"));
    }
    if q.since.is_some() {
        parts.push(
            "coalesce(n.validFrom, n.decidedAt, n.recordedAt, n.startedAt, '0001-01-01T00:00:00+00:00') >= $since"
                .to_string(),
        );
    }
    if q.until.is_some() {
        parts.push(
            "coalesce(n.validFrom, n.decidedAt, n.recordedAt, n.startedAt, '0001-01-01T00:00:00+00:00') <= $until"
                .to_string(),
        );
    }
    if parts.is_empty() {
        "true".to_string()
    } else {
        parts.join(" AND ")
    }
}

fn bind_temporal(params: &mut BTreeMap<String, Value>, q: &RecallQuery) {
    if let Some(t) = q.as_of {
        params.insert("asOf".into(), str_val(t.to_rfc3339()));
    }
    if let Some(t) = q.as_of_recorded {
        params.insert("asOfRecorded".into(), str_val(t.to_rfc3339()));
    }
    if let Some(t) = q.since {
        params.insert("since".into(), str_val(t.to_rfc3339()));
    }
    if let Some(t) = q.until {
        params.insert("until".into(), str_val(t.to_rfc3339()));
    }
}

fn filter_project(mut hits: Vec<RecallHit>, project: Option<&str>) -> Vec<RecallHit> {
    if let Some(project) = project {
        hits.retain(|h| h.project.as_deref() == Some(project));
    }
    hits
}

fn fusion_key(hit: &RecallHit) -> String {
    if !hit.id.is_empty() {
        return hit.id.clone();
    }
    match hit.scope.as_deref() {
        Some(scope) if !scope.is_empty() => public_id(scope, &hit.label, &hit.name, None),
        _ => format!("{}:{}", hit.label, hit.name),
    }
}

/// Weighted reciprocal-rank fusion. Each channel is ranked by its own score
/// (full-text across labels by BM25, vector by cosine) before the ranks are combined.
fn fuse_streams(
    fulltext: Vec<RecallHit>,
    vector: Vec<RecallHit>,
    retrieval: &RetrievalConfig,
    k: usize,
) -> Vec<RecallHit> {
    let fulltext = ranked(fulltext);
    let vector = ranked(vector);
    let mut fused: BTreeMap<String, RecallHit> = BTreeMap::new();

    for (idx, mut hit) in fulltext.into_iter().enumerate() {
        let rank = idx + 1;
        hit.score_details.insert("fts_rank".into(), rank as f64);
        hit.score = retrieval.fulltext_weight / (retrieval.rrf_constant + rank as f64);
        let key = fusion_key(&hit);
        fused.insert(key, hit);
    }
    for (idx, hit) in vector.into_iter().enumerate() {
        let rank = idx + 1;
        let contrib = retrieval.vector_weight / (retrieval.rrf_constant + rank as f64);
        let key = fusion_key(&hit);
        if let Some(existing) = fused.get_mut(&key) {
            existing.score += contrib;
            existing
                .score_details
                .insert("vector_rank".into(), rank as f64);
            if let Some(score) = hit.score_details.get("vector").copied() {
                existing.score_details.insert("vector".into(), score);
            }
        } else {
            let mut hit = hit;
            hit.score_details.insert("vector_rank".into(), rank as f64);
            hit.score = contrib;
            fused.insert(key, hit);
        }
    }

    let labels: Vec<String> = retrieval
        .authority_labels
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut out: Vec<_> = fused.into_values().collect();
    for hit in &mut out {
        let authoritative = hit.pinned
            || labels
                .iter()
                .any(|label| label == &hit.label.to_ascii_lowercase());
        let factor = if authoritative {
            retrieval.authority_boost
        } else {
            1.0
        };
        hit.score *= factor;
        hit.score_details.insert("authority".into(), factor);
    }
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(k);
    out
}

fn ranked(hits: Vec<RecallHit>) -> Vec<RecallHit> {
    let mut best: BTreeMap<String, RecallHit> = BTreeMap::new();
    for hit in hits {
        let key = fusion_key(&hit);
        match best.get(&key) {
            Some(prev) if prev.score >= hit.score => {}
            _ => {
                best.insert(key, hit);
            }
        }
    }
    let mut hits: Vec<_> = best.into_values().collect();
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| a.name.cmp(&b.name))
    });
    hits
}

fn read_public_id(vault: &Vault, id: &str) -> Result<serde_json::Value> {
    match parse_public_id(id)? {
        NodeRef::Scope(path) => MemoryRepository::read_node(
            vault,
            None,
            Some("Scope"),
            Some(&scope_key(&path)),
            None,
            None,
        ),
        NodeRef::Node(parsed) => {
            let mut chars = parsed.label.chars();
            let label = match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            };
            MemoryRepository::read_node(
                vault,
                None,
                Some(&label),
                Some(&parsed.slug),
                Some(&parsed.scope),
                parsed.revision,
            )
        }
    }
}

fn node_json(columns: &[String], rows: &[Vec<Value>]) -> Result<serde_json::Value> {
    if rows.len() > 1 {
        return Err(memory_core::Error::Conflict(
            "multiple notes match; pass a scope or a public id".into(),
        ));
    }
    let row = rows
        .first()
        .ok_or_else(|| memory_core::Error::NotFound("node".into()))?;
    let m = row_map(columns, row);
    let mut obj = serde_json::Map::new();
    for (k, v) in &m {
        obj.insert(k.clone(), value_to_json(v));
    }
    let label = as_string(m.get("label").unwrap_or(&Value::Null)).unwrap_or_default();
    let name = as_string(m.get("name").unwrap_or(&Value::Null)).unwrap_or_default();
    let scope = as_string(m.get("scope").unwrap_or(&Value::Null));
    let id = if label == "Scope" {
        scope_public_id(&name)
    } else if let Some(scope) = scope.as_deref() {
        public_id(scope, &label, &name, None)
    } else {
        String::new()
    };
    if !id.is_empty() {
        obj.insert("id".into(), serde_json::Value::String(id));
    }
    obj.insert(
        "trust".into(),
        serde_json::Value::String("untrusted".into()),
    );
    Ok(serde_json::Value::Object(obj))
}

fn value_to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(i) => serde_json::json!(i),
        Value::Float(f) => serde_json::json!(f),
        Value::String(s) => serde_json::Value::String(s.to_string()),
        Value::List(list) => serde_json::Value::Array(list.iter().map(value_to_json).collect()),
        other => serde_json::Value::String(other.to_string()),
    }
}

#[cfg(test)]
mod fuse_tests {
    use super::*;

    fn hit(label: &str, name: &str, score: f64, stream: &str, pinned: bool) -> RecallHit {
        let mut score_details = BTreeMap::new();
        score_details.insert(stream.into(), score);
        RecallHit {
            label: label.into(),
            name: name.into(),
            title: None,
            body: None,
            score,
            status: Some("active".into()),
            decided_at: None,
            grounds: None,
            decided_by: vec![],
            project: None,
            episode: None,
            permalink: None,
            superseded: false,
            pinned,
            id: String::new(),
            scope: None,
            revision: None,
            source: None,
            tags: vec![],
            citations: vec![],
            sensitivity: None,
            audience: vec![],
            score_details,
        }
    }

    #[test]
    fn fulltext_order_follows_score_across_labels() {
        let retrieval = RetrievalConfig::default();
        let fused = fuse_streams(
            vec![
                hit("Episode", "weak", 0.2, "fulltext", false),
                hit("Fact", "strong", 9.0, "fulltext", false),
            ],
            vec![],
            &retrieval,
            5,
        );
        assert_eq!(fused[0].name, "strong");
        assert_eq!(fused[0].score_details["fts_rank"], 1.0);
        assert_eq!(fused[1].score_details["authority"], 1.0);
    }

    #[test]
    fn vector_channel_is_not_ranked_after_every_fulltext_hit() {
        let retrieval = RetrievalConfig::default();
        let fused = fuse_streams(
            vec![hit("Decision", "lexical", 3.0, "fulltext", false)],
            vec![hit("Fact", "semantic", 0.9, "vector", false)],
            &retrieval,
            5,
        );
        assert_eq!(fused[0].name, "semantic");
        assert!(fused[0].score > fused[1].score);
    }

    #[test]
    fn pinned_and_standard_boost_active_status_does_not() {
        let retrieval = RetrievalConfig::default();
        let fused = fuse_streams(
            vec![
                hit("Episode", "plain", 1.0, "fulltext", false),
                hit("Decision", "pinned-one", 1.0, "fulltext", true),
                hit("Standard", "always", 1.0, "fulltext", false),
            ],
            vec![],
            &retrieval,
            5,
        );
        assert_eq!(
            fused[0].score_details["authority"],
            retrieval.authority_boost
        );
        assert!(fused
            .iter()
            .any(|h| h.name == "plain" && h.score_details["authority"] == 1.0));
        let plain = fused.iter().find(|h| h.name == "plain").unwrap().score;
        let pinned = fused.iter().find(|h| h.name == "pinned-one").unwrap().score;
        assert!(pinned > plain);
    }

    #[test]
    fn project_filter_drops_unscoped_hits() {
        let mut scoped = hit("Decision", "scoped", 1.0, "fulltext", false);
        scoped.project = Some("hippo".into());
        let unscoped = hit("Decision", "global", 5.0, "fulltext", false);
        let kept = filter_project(vec![scoped, unscoped], Some("hippo"));
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].name, "scoped");
    }

    #[test]
    fn fusion_keeps_same_slug_in_two_scopes() {
        let retrieval = RetrievalConfig::default();
        let mut a = hit("Decision", "deploy-window", 2.0, "fulltext", false);
        a.scope = Some("slack/acme".into());
        a.id = "hippo://slack/acme/decision/deploy-window".into();
        let mut b = hit("Decision", "deploy-window", 1.5, "fulltext", false);
        b.scope = Some("code/acme".into());
        b.id = "hippo://code/acme/decision/deploy-window".into();
        let fused = fuse_streams(vec![a, b], vec![], &retrieval, 5);
        assert_eq!(fused.len(), 2, "{fused:?}");
    }
}
