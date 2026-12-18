use crate::value::*;
use crate::Vault;
use chrono::Utc;
use memory_core::{
    slugify, EpisodeInput, MemoryStatus, MemoryWrite, NodeLabel, RecallHit, RecallQuery,
    RecallResponse, Result, SessionBrief, TimelineItem, TimelineQuery,
};
use relate::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

pub struct MemoryRepository;

impl MemoryRepository {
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

    pub fn ingest_episode(vault: &Vault, ep: &EpisodeInput) -> Result<String> {
        let started = ep.started_at.unwrap_or_else(Utc::now);
        let date = started.format("%Y-%m-%d");
        let key_slug = slugify(&ep.idempotency_key);
        let name = format!("{date}-{key_slug}");
        let mut conn = vault.connect()?;

        // Idempotent: if key exists, return existing name.
        let mut check = BTreeMap::new();
        check.insert("key".into(), str_val(&ep.idempotency_key));
        let existing = conn
            .query_with_params(
                "MATCH (e:Episode {idempotencyKey: $key}) RETURN e.name AS name LIMIT 1",
                check,
            )
            .map_err(map_err)?;
        if let Some(row) = existing.rows.first() {
            if let Some(n) = as_string(&row[0]) {
                return Ok(n);
            }
        }

        if let Some(author) = &ep.author {
            Self::ensure_person(vault, author, None)?;
        }
        if let Some(project) = &ep.project {
            Self::ensure_project(vault, project)?;
        }
        for m in &ep.mentions {
            Self::ensure_person(vault, m, None)?;
        }
        for t in &ep.topics {
            Self::ensure_topic(vault, t)?;
        }

        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&name));
        params.insert("key".into(), str_val(&ep.idempotency_key));
        params.insert("source".into(), str_val(ep.source.as_str()));
        params.insert("body".into(), str_val(&ep.body));
        params.insert("summary".into(), opt_str(ep.summary.clone()));
        params.insert("agent".into(), opt_str(ep.agent.clone()));
        params.insert("channel".into(), opt_str(ep.channel.clone()));
        params.insert("threadTs".into(), opt_str(ep.thread_ts.clone()));
        params.insert("permalink".into(), opt_str(ep.permalink.clone()));
        params.insert("startedAt".into(), str_val(started.to_rfc3339()));
        params.insert(
            "endedAt".into(),
            opt_str(ep.ended_at.map(|t| t.to_rfc3339())),
        );
        params.insert(
            "author".into(),
            opt_str(ep.author.as_ref().map(|a| slugify(a))),
        );
        params.insert(
            "project".into(),
            opt_str(ep.project.as_ref().map(|p| slugify(p))),
        );
        params.insert(
            "mentions".into(),
            list_str(&ep.mentions.iter().map(|m| slugify(m)).collect::<Vec<_>>()),
        );
        params.insert(
            "topics".into(),
            list_str(&ep.topics.iter().map(|t| slugify(t)).collect::<Vec<_>>()),
        );

        conn.query_with_params(
            r#"
            CREATE (e:Episode {
              name: $name,
              idempotencyKey: $key,
              source: $source,
              body: $body,
              summary: $summary,
              agent: $agent,
              channel: $channel,
              threadTs: $threadTs,
              permalink: $permalink,
              startedAt: $startedAt,
              endedAt: $endedAt
            })
            RETURN e.name
            "#,
            params.clone(),
        )
        .map_err(map_err)?;

        if ep.author.is_some() {
            conn.query_with_params(
                "MATCH (e:Episode {name: $name}) MATCH (a:Person {name: $author}) CREATE (e)-[:AUTHORED_BY]->(a)",
                params.clone(),
            )
            .map_err(map_err)?;
        }
        if ep.project.is_some() {
            conn.query_with_params(
                "MATCH (e:Episode {name: $name}) MATCH (p:Project {name: $project}) CREATE (e)-[:IN_PROJECT]->(p)",
                params.clone(),
            )
            .map_err(map_err)?;
        }
        for m in &ep.mentions {
            let mut p = BTreeMap::new();
            p.insert("name".into(), str_val(&name));
            p.insert("m".into(), str_val(slugify(m)));
            conn.query_with_params(
                "MATCH (e:Episode {name: $name}) MATCH (person:Person {name: $m}) CREATE (e)-[:MENTIONS]->(person)",
                p,
            )
            .map_err(map_err)?;
        }
        for t in &ep.topics {
            let mut p = BTreeMap::new();
            p.insert("name".into(), str_val(&name));
            p.insert("t".into(), str_val(slugify(t)));
            conn.query_with_params(
                "MATCH (e:Episode {name: $name}) MATCH (topic:Topic {name: $t}) CREATE (e)-[:MENTIONS]->(topic)",
                p,
            )
            .map_err(map_err)?;
        }
        Ok(name)
    }

    pub fn write_memory(vault: &Vault, mem: &MemoryWrite) -> Result<String> {
        if !mem.label.is_memory() || matches!(mem.label, NodeLabel::Episode) {
            return Err(memory_core::Error::Validation(
                "write_memory expects Decision/Architecture/Gotcha/Standard/Fact".into(),
            ));
        }
        let name = slugify(&mem.name);
        if let Some(p) = &mem.project {
            Self::ensure_project(vault, p)?;
        }
        for t in &mem.topics {
            Self::ensure_topic(vault, t)?;
        }
        for p in &mem.decided_by {
            Self::ensure_person(vault, &p.name, None)?;
        }

        let now = Utc::now().to_rfc3339();
        let status = mem
            .status
            .unwrap_or(MemoryStatus::Active)
            .as_str()
            .to_string();
        let label = mem.label.as_str();
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&name));
        params.insert("title".into(), opt_str(mem.title.clone()));
        params.insert("body".into(), str_val(&mem.body));
        params.insert("status".into(), str_val(status));
        params.insert("slot".into(), opt_str(mem.slot.clone()));
        params.insert(
            "pinned".into(),
            bool_val(mem.pinned || mem.label == NodeLabel::Standard),
        );
        params.insert(
            "validFrom".into(),
            str_val(
                mem.valid_from
                    .map(|t| t.to_rfc3339())
                    .unwrap_or_else(|| now.clone()),
            ),
        );
        params.insert("recordedAt".into(), str_val(now.clone()));
        params.insert(
            "project".into(),
            opt_str(mem.project.as_ref().map(|p| slugify(p))),
        );
        params.insert(
            "topics".into(),
            list_str(&mem.topics.iter().map(|t| slugify(t)).collect::<Vec<_>>()),
        );
        params.insert("fromEpisode".into(), opt_str(mem.from_episode.clone()));
        params.insert("supersedes".into(), opt_str(mem.supersedes.clone()));
        params.insert(
            "supersedeReason".into(),
            opt_str(mem.supersede_reason.clone()),
        );

        // Section properties
        for (k, v) in &mem.sections {
            params.insert(format!("sec_{k}"), str_val(v));
        }
        for (k, v) in &mem.properties {
            params.insert(format!("prop_{k}"), json_to_value(v));
        }

        let grounds = mem.sections.get("grounds").cloned().unwrap_or_default();
        let alternatives = mem
            .sections
            .get("alternatives")
            .cloned()
            .unwrap_or_default();
        let symptom = mem.sections.get("symptom").cloned().unwrap_or_default();
        let root_cause = mem.sections.get("root_cause").cloned().unwrap_or_default();
        let fix = mem.sections.get("fix").cloned().unwrap_or_default();
        let components = mem.sections.get("components").cloned().unwrap_or_default();
        let data_flow = mem.sections.get("data_flow").cloned().unwrap_or_default();
        let rationale = mem.sections.get("rationale").cloned().unwrap_or_default();
        let examples = mem.sections.get("examples").cloned().unwrap_or_default();
        params.insert("grounds".into(), str_val(grounds));
        params.insert("alternatives".into(), str_val(alternatives));
        params.insert("symptom".into(), str_val(symptom));
        params.insert("root_cause".into(), str_val(root_cause));
        params.insert("fix".into(), str_val(fix));
        params.insert("components".into(), str_val(components));
        params.insert("data_flow".into(), str_val(data_flow));
        params.insert("rationale".into(), str_val(rationale));
        params.insert("examples".into(), str_val(examples));
        params.insert(
            "decidedAt".into(),
            str_val(
                mem.properties
                    .get("decidedAt")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&now)
                    .to_string(),
            ),
        );
        params.insert(
            "text".into(),
            str_val(
                mem.properties
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&mem.body)
                    .to_string(),
            ),
        );

        let decided_by: Vec<String> = mem.decided_by.iter().map(|p| slugify(&p.name)).collect();
        params.insert("decidedBy".into(), list_str(&decided_by));

        let dims = vault.embed_dims();
        if let Some(emb) = &mem.embedding {
            let list = Value::List(Arc::new(
                emb.iter().map(|f| Value::Float(*f as f64)).collect(),
            ));
            params.insert("embedding".into(), list);
            params.insert("dims".into(), int_val(dims as i64));
        }

        let embed_set = if mem.embedding.is_some() {
            format!(", n.embedding = vector($embedding, {dims}, FLOAT32)")
        } else {
            String::new()
        };

        // Upsert the node first (no UNWIND — empty lists would drop the row).
        let q = format!(
            r#"
            MERGE (n:{label} {{name: $name}})
            SET n.title = $title,
                n.body = $body,
                n.status = $status,
                n.slot = $slot,
                n.pinned = $pinned,
                n.validFrom = $validFrom,
                n.recordedAt = $recordedAt,
                n.grounds = $grounds,
                n.alternatives = $alternatives,
                n.symptom = $symptom,
                n.root_cause = $root_cause,
                n.fix = $fix,
                n.components = $components,
                n.data_flow = $data_flow,
                n.rationale = $rationale,
                n.examples = $examples,
                n.decidedAt = $decidedAt,
                n.text = $text
                {embed_set}
            RETURN n.name
            "#
        );
        conn.query_with_params(&q, params.clone())
            .map_err(map_err)?;

        // Link project
        if mem.project.is_some() {
            let link = format!(
                "MATCH (n:{label} {{name: $name}}) MATCH (p:Project {{name: $project}}) MERGE (n)-[:IN_PROJECT]->(p)"
            );
            conn.query_with_params(&link, params.clone())
                .map_err(map_err)?;
        }
        // Topics
        for t in &mem.topics {
            let mut p = BTreeMap::new();
            p.insert("name".into(), str_val(&name));
            p.insert("t".into(), str_val(slugify(t)));
            let link = format!(
                "MATCH (n:{label} {{name: $name}}) MATCH (topic:Topic {{name: $t}}) MERGE (n)-[:ABOUT]->(topic)"
            );
            conn.query_with_params(&link, p).map_err(map_err)?;
        }
        // Deciders
        for d in &mem.decided_by {
            let mut p = BTreeMap::new();
            p.insert("name".into(), str_val(&name));
            p.insert("d".into(), str_val(slugify(&d.name)));
            let link = format!(
                "MATCH (n:{label} {{name: $name}}) MATCH (person:Person {{name: $d}}) MERGE (n)-[:DECIDED_BY]->(person)"
            );
            conn.query_with_params(&link, p).map_err(map_err)?;
        }
        // Episode provenance
        if mem.from_episode.is_some() {
            let link = format!(
                "MATCH (n:{label} {{name: $name}}) MATCH (ep:Episode {{name: $fromEpisode}}) MERGE (n)-[:FROM_EPISODE]->(ep)"
            );
            conn.query_with_params(&link, params.clone())
                .map_err(map_err)?;
        }
        // Supersession
        if mem.supersedes.is_some() {
            let link = format!(
                r#"
                MATCH (n:{label} {{name: $name}})
                MATCH (old:{label} {{name: $supersedes}})
                SET old.closedAt = $recordedAt, old.validTo = $validFrom, old.status = 'superseded'
                MERGE (n)-[r:SUPERSEDES]->(old)
                SET r.reason = coalesce($supersedeReason, '')
                "#
            );
            conn.query_with_params(&link, params).map_err(map_err)?;
        }
        Ok(name)
    }

    pub fn recall(
        vault: &Vault,
        q: &RecallQuery,
        query_embedding: Option<Vec<f32>>,
    ) -> Result<RecallResponse> {
        let t0 = Instant::now();
        let k = q.k.clamp(1, 50);
        let labels = if q.labels.is_empty() {
            vec![
                NodeLabel::Decision,
                NodeLabel::Architecture,
                NodeLabel::Gotcha,
                NodeLabel::Standard,
                NodeLabel::Fact,
            ]
        } else {
            q.labels.clone()
        };

        let mut hits: Vec<RecallHit> = Vec::new();

        // Full-text path for each label
        for label in &labels {
            let index = match label {
                NodeLabel::Decision => "decision_text",
                NodeLabel::Architecture => "architecture_text",
                NodeLabel::Gotcha => "gotcha_text",
                NodeLabel::Standard => "standard_text",
                NodeLabel::Fact => "fact_text",
                NodeLabel::Episode => "episode_text",
                _ => continue,
            };
            let closed_filter = if q.include_superseded || q.as_of.is_some() {
                ""
            } else {
                "AND n.closedAt IS NULL"
            };
            let cypher = format!(
                r#"
                MATCH (n:{label})
                SEARCH n IN (FULLTEXT INDEX {index} FOR $q LIMIT $k) SCORE AS score
                WHERE true {closed_filter}
                OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project)
                OPTIONAL MATCH (n)-[:FROM_EPISODE]->(ep:Episode)
                OPTIONAL MATCH (n)-[:DECIDED_BY]->(who:Person)
                WITH n, p, score,
                     collect(DISTINCT who.displayName) AS decidedBy,
                     collect(DISTINCT ep.name)[0] AS episode,
                     collect(DISTINCT ep.permalink)[0] AS permalink
                RETURN '{label}' AS label, n.name AS name, n.title AS title, n.body AS body,
                       score, n.status AS status, n.decidedAt AS decidedAt, n.grounds AS grounds,
                       decidedBy, p.name AS project, episode, permalink,
                       n.closedAt IS NOT NULL AS superseded, n.pinned AS pinned
                ORDER BY score DESC
                LIMIT $k
                "#
            );
            let mut params = BTreeMap::new();
            params.insert("q".into(), str_val(&q.query));
            params.insert("k".into(), int_val(k as i64));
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

        // Vector path when embedding available
        if let Some(emb) = query_embedding {
            let dims = vault.embed_dims();
            let list = Value::List(Arc::new(
                emb.iter().map(|f| Value::Float(*f as f64)).collect(),
            ));
            for label in &labels {
                let index = match label {
                    NodeLabel::Decision => "decision_embedding",
                    NodeLabel::Architecture => "architecture_embedding",
                    NodeLabel::Gotcha => "gotcha_embedding",
                    NodeLabel::Standard => "standard_embedding",
                    NodeLabel::Fact => "fact_embedding",
                    NodeLabel::Episode => "episode_embedding",
                    _ => continue,
                };
                let where_closed = if q.include_superseded {
                    ""
                } else {
                    "WHERE n.closedAt IS NULL"
                };
                let _ = where_closed;
                let _ = dims;
                let mut conn = vault.connect()?;
                let cypher_alt = format!(
                    r#"
                    MATCH (n:{label})
                    SEARCH n IN (VECTOR INDEX {index} FOR $v LIMIT $k) SCORE AS score
                    WHERE ($include OR n.closedAt IS NULL)
                    OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project)
                    OPTIONAL MATCH (n)-[:FROM_EPISODE]->(ep:Episode)
                    OPTIONAL MATCH (n)-[:DECIDED_BY]->(who:Person)
                    WITH n, p, score,
                         collect(DISTINCT who.displayName) AS decidedBy,
                         collect(DISTINCT ep.name)[0] AS episode,
                         collect(DISTINCT ep.permalink)[0] AS permalink
                    RETURN '{label}' AS label, n.name AS name, n.title AS title, n.body AS body,
                           score, n.status AS status, n.decidedAt AS decidedAt, n.grounds AS grounds,
                           decidedBy, p.name AS project, episode, permalink,
                           n.closedAt IS NOT NULL AS superseded, n.pinned AS pinned
                    ORDER BY score DESC
                    LIMIT $k
                    "#
                );
                let mut params2 = BTreeMap::new();
                params2.insert("v".into(), list.clone());
                params2.insert("k".into(), int_val(k as i64));
                params2.insert("include".into(), bool_val(q.include_superseded));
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

        // Project filter
        if let Some(project) = &q.project {
            let p = slugify(project);
            hits.retain(|h| h.project.as_deref() == Some(p.as_str()) || h.project.is_none());
        }

        // Fuse by name+label with simple RRF-ish accumulation
        let mut fused: BTreeMap<(String, String), RecallHit> = BTreeMap::new();
        for (rank, hit) in hits.into_iter().enumerate() {
            let key = (hit.label.clone(), hit.name.clone());
            let contrib = 1.0 / (60.0 + (rank as f64) + 1.0);
            fused
                .entry(key)
                .and_modify(|h| {
                    h.score += contrib;
                    for (k, v) in &hit.score_details {
                        *h.score_details.entry(k.clone()).or_insert(0.0) += *v;
                    }
                })
                .or_insert_with(|| {
                    let mut h = hit;
                    h.score = contrib;
                    h
                });
        }
        let mut fused: Vec<_> = fused.into_values().collect();
        // Authority boost for pinned / Standard / Decision
        for h in &mut fused {
            if h.label == "Standard" || matches!(h.status.as_deref(), Some("active")) {
                h.score *= 1.15;
            }
        }
        fused.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        fused.truncate(k);

        Ok(RecallResponse {
            hits: fused,
            answer: None,
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        })
    }

    pub fn timeline(vault: &Vault, q: &TimelineQuery) -> Result<Vec<TimelineItem>> {
        let until = q.until.unwrap_or_else(Utc::now);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("since".into(), str_val(q.since.to_rfc3339()));
        params.insert("until".into(), str_val(until.to_rfc3339()));
        params.insert("limit".into(), int_val(q.limit as i64));
        params.insert(
            "project".into(),
            opt_str(q.project.as_ref().map(|p| slugify(p))),
        );
        let res = conn
            .query_with_params(
                r#"
                MATCH (n)
                WHERE (n:Episode OR n:Decision OR n:Gotcha OR n:Architecture)
                  AND coalesce(n.startedAt, n.decidedAt, n.recordedAt) >= $since
                  AND coalesce(n.startedAt, n.decidedAt, n.recordedAt) <= $until
                OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project)
                RETURN head(labels(n)) AS label, n.name AS name, n.title AS title,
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
            });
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
                RETURN 'Architecture' AS label, a.name AS name, a.title AS title, a.body AS body,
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
            OPTIONAL MATCH (n)-[:FROM_EPISODE]->(ep:Episode)
            WITH n, p,
                 collect(DISTINCT who.displayName) AS decidedBy,
                 collect(DISTINCT ep.name)[0] AS episode,
                 collect(DISTINCT ep.permalink)[0] AS permalink,
                 coalesce(n.decidedAt, n.recordedAt) AS sortAt
            RETURN '{l}' AS label, n.name AS name, n.title AS title, n.body AS body,
                   1.0 AS score, n.status AS status, n.decidedAt AS decidedAt, n.grounds AS grounds,
                   decidedBy, p.name AS project, episode, permalink,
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
        hits.truncate(limit.max(1));
        Ok(hits)
    }

    pub fn session_brief(
        vault: &Vault,
        project: Option<&str>,
        max_chars: usize,
    ) -> Result<SessionBrief> {
        let standards = Self::list_by_label(vault, NodeLabel::Standard, project, 10)?;
        let recent_decisions = Self::list_by_label(vault, NodeLabel::Decision, project, 8)?;
        let gotchas = Self::list_by_label(vault, NodeLabel::Gotcha, project, 8)?;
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
            "MATCH (n:{} {{name: $name}}) SET n.embedding = vector($embedding, {dims}, FLOAT32)",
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
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(name));
        let q = format!(
            "MATCH (n:{label} {{name: $name}}) \
             RETURN '{label}' AS label, n.name AS name, n.title AS title, n.body AS body, \
                    n.status AS status, n.grounds AS grounds, n.recordedAt AS recordedAt"
        );
        let res = conn.query_with_params(&q, params).map_err(map_err)?;
        let row = res
            .rows
            .first()
            .ok_or_else(|| memory_core::Error::NotFound(format!("{label}/{name}")))?;
        let m = row_map(&res.header.columns, row);
        let mut obj = serde_json::Map::new();
        for (k, v) in m {
            obj.insert(k, value_to_json(&v));
        }
        Ok(serde_json::Value::Object(obj))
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
    RecallHit {
        label: as_string(m.get("label").unwrap_or(&Value::Null)).unwrap_or_default(),
        name: as_string(m.get("name").unwrap_or(&Value::Null)).unwrap_or_default(),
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
        episode: as_string(m.get("episode").unwrap_or(&Value::Null)),
        permalink: as_string(m.get("permalink").unwrap_or(&Value::Null)),
        superseded: as_bool(m.get("superseded").unwrap_or(&Value::Bool(false))).unwrap_or(false),
        score_details: details,
    }
}

fn json_to_value(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else if let Some(f) = n.as_f64() {
                Value::Float(f)
            } else {
                Value::Null
            }
        }
        serde_json::Value::String(s) => str_val(s.clone()),
        serde_json::Value::Array(a) => Value::List(Arc::new(a.iter().map(json_to_value).collect())),
        serde_json::Value::Object(_) => str_val(v.to_string()),
    }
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
