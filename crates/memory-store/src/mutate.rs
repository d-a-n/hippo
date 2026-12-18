//! Scope-aware writes. Beliefs close and supersede. Episodes append in place.

use crate::value::*;
use crate::MemoryRepository;
use crate::Vault;
use chrono::Utc;
use memory_core::{
    apply_segments, archived_key, content_hash, cypher_node_label, inherit_trust, open_key,
    parse_public_id, parse_transcript, public_id, redact_owned, resolve_scope, scope_key, slugify,
    DerivedFrom, DocumentImportReport, EpisodeInput, EpisodeMode, EpisodeRecord, EpisodeSegment,
    EpisodeSource, EpisodeWriteResult, Error, ImportDocument, MemoryStatus, MemoryWrite, NodeLabel,
    NodeRef, RecordedMemory, RedactionConfig, Result, Sensitivity,
};
use relate::Value;
use std::collections::BTreeMap;

const SECTIONS: &[&str] = &[
    "grounds",
    "alternatives",
    "symptom",
    "root_cause",
    "fix",
    "components",
    "data_flow",
    "rationale",
    "examples",
];

const REL_TYPES: &[&str] = &[
    "FROM_EPISODE",
    "IN_SCOPE",
    "IN_PROJECT",
    "ABOUT",
    "MENTIONS",
    "SUPERSEDES",
    "CONTRADICTS",
    "CAUSES",
    "FIXES",
    "RELATES_TO",
    "DECIDED_BY",
    "AUTHORED_BY",
];

struct OpenBelief {
    storage_name: String,
    revision: u32,
    content_hash: String,
    sections: BTreeMap<String, String>,
    sensitivity: Sensitivity,
    pinned: bool,
}

pub fn migrate(vault: &Vault) -> Result<usize> {
    let mut conn = vault.connect()?;
    conn.query(
        "MATCH (n:Standard) WHERE n.appliesTo IS NULL AND n.scope IS NOT NULL \
         SET n.appliesTo = n.scope REMOVE n.scope",
    )
    .map_err(map_err)?;
    let res = conn
        .query(
            "MATCH (n) \
             WHERE (n:Decision OR n:Architecture OR n:Gotcha OR n:Standard OR n:Fact OR n:Episode) \
               AND n.slug IS NULL \
             OPTIONAL MATCH (n)-[:IN_PROJECT]->(p:Project) \
             RETURN head(labels(n)) AS label, n.name AS name, p.name AS project, \
                    n.idempotencyKey AS idempotencyKey",
        )
        .map_err(map_err)?;
    let rows: Vec<(String, String, Option<String>, Option<String>)> = res
        .rows
        .iter()
        .filter_map(|row| {
            let label = as_string(&row[0])?;
            let name = as_string(&row[1])?;
            Some((label, name, as_string(&row[2]), as_string(&row[3])))
        })
        .collect();
    drop(conn);
    let mut migrated = 0;
    for (label, name, project, idem) in rows {
        let scope = memory_core::legacy_scope(project.as_deref());
        let slug = name.clone();
        let storage = open_key(&scope, &slug);
        ensure_scope(vault, &scope)?;
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("old".into(), str_val(&name));
        params.insert("storage".into(), str_val(&storage));
        params.insert("slug".into(), str_val(&slug));
        params.insert("scope".into(), str_val(&scope));
        params.insert("scopeKey".into(), str_val(scope_key(&scope)));
        let external = idem.unwrap_or_else(|| name.clone());
        let qualified = format!("{scope}::{external}");
        params.insert("externalKey".into(), str_val(&external));
        params.insert("externalId".into(), str_val(&qualified));
        let q = format!(
            "MATCH (n:{label} {{name: $old}}) \
             SET n.name = $storage, n.slug = $slug, n.scope = $scope, \
                 n.revision = coalesce(n.revision, 1) \
             WITH n \
             MATCH (s:Scope {{name: $scopeKey}}) \
             MERGE (n)-[:IN_SCOPE]->(s)"
        );
        conn.query_with_params(&q, params.clone())
            .map_err(map_err)?;
        if label == "Episode" {
            conn.query_with_params(
                "MATCH (n:Episode {name: $storage}) \
                 SET n.externalKey = coalesce(n.externalKey, $externalKey), \
                     n.externalId = coalesce(n.externalId, $externalId), \
                     n.idempotencyKey = coalesce(n.externalId, $externalId)",
                params,
            )
            .map_err(map_err)?;
        }
        migrated += 1;
    }
    Ok(migrated)
}

pub fn ensure_scope(vault: &Vault, scope: &str) -> Result<String> {
    let name = scope_key(scope);
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(&name));
    params.insert("path".into(), str_val(scope));
    conn.query_with_params(
        "MERGE (s:Scope {name: $name}) \
         ON CREATE SET s.path = $path, s.slug = $path, s.body = '', s.defaultSensitivity = 'internal' \
         ON MATCH SET s.path = $path, s.slug = $path \
         RETURN s.name",
        params,
    )
    .map_err(map_err)?;
    Ok(name)
}

/// Next monotonic change sequence. The counter lives on the vault meta note.
pub(crate) fn next_change_seq(vault: &Vault) -> Result<i64> {
    let mut conn = vault.connect()?;
    let res = conn
        .query(
            "MERGE (m:Meta {name: 'vault'}) \
             ON CREATE SET m.body = '' \
             SET m.changeSeq = coalesce(m.changeSeq, 0) + 1 \
             RETURN m.changeSeq AS seq",
        )
        .map_err(map_err)?;
    Ok(as_i64(res.rows.first().map(|row| &row[0]).unwrap_or(&Value::Null)).unwrap_or(1))
}

pub fn write_memory(vault: &Vault, mem: &MemoryWrite) -> Result<RecordedMemory> {
    write_memory_with(vault, mem, &RedactionConfig::default(), false)
}

pub fn write_memory_with(
    vault: &Vault,
    mem: &MemoryWrite,
    redaction: &RedactionConfig,
    allow_lower: bool,
) -> Result<RecordedMemory> {
    let (mem, redaction_count) = redact_memory(mem, redaction);
    let mem = &mem;
    if !mem.label.is_memory() || matches!(mem.label, NodeLabel::Episode) {
        return Err(Error::Validation(
            "write_memory expects Decision/Architecture/Gotcha/Standard/Fact/Concept".into(),
        ));
    }
    let scope = resolve_scope(mem.scope.as_deref(), mem.project.as_deref())?;
    let slug = slugify(&mem.name);
    if slug.is_empty() || slug == "untitled" {
        return Err(Error::Validation("name must not be empty".into()));
    }
    ensure_scope(vault, &scope)?;
    if let Some(project) = &mem.project {
        MemoryRepository::ensure_project(vault, project)?;
    }
    for topic in &mem.topics {
        MemoryRepository::ensure_topic(vault, topic)?;
    }
    for person in &mem.decided_by {
        MemoryRepository::ensure_person(vault, &person.name, None)?;
    }

    let open = find_open(vault, mem.label, &scope, &slug)?;
    let sensitivity = match mem.sensitivity {
        Some(requested) => {
            if let Some(open) = &open {
                if requested < open.sensitivity && !allow_lower {
                    return Err(Error::Forbidden(
                        "curate capability is required to lower sensitivity".into(),
                    ));
                }
            }
            requested
        }
        None => open
            .as_ref()
            .map(|o| o.sensitivity)
            .unwrap_or_else(|| scope_sensitivity(vault, &scope)),
    };
    let audience = mem.audience.clone();
    if let Some(expected) = mem.expected_revision {
        match &open {
            Some(open) if open.revision != expected => {
                return Err(Error::Conflict(format!(
                    "precondition_failed: open revision is {}, expected {expected}",
                    open.revision
                )));
            }
            None if expected != 0 => {
                return Err(Error::Conflict(format!(
                    "precondition_failed: no open note, expected revision {expected}"
                )));
            }
            _ => {}
        }
    }
    if mem.create_only && open.is_some() {
        return Err(Error::Conflict(
            "create_only: an open note already exists for this scope and slug".into(),
        ));
    }

    let mut sections = open
        .as_ref()
        .map(|o| o.sections.clone())
        .unwrap_or_default();
    for (key, value) in &mem.sections {
        sections.insert(key.clone(), value.clone());
    }
    if open.is_some() {
        for (key, extra) in &mem.append_sections {
            let prior = sections.get(key).cloned().unwrap_or_default();
            let merged = if prior.trim().is_empty() {
                extra.clone()
            } else if extra.trim().is_empty() {
                prior
            } else {
                format!("{prior}\n{extra}")
            };
            sections.insert(key.clone(), merged);
        }
    } else {
        for (key, extra) in &mem.append_sections {
            sections.insert(key.clone(), extra.clone());
        }
    }

    let title = mem.title.clone().unwrap_or_default();
    let tags: Vec<String> = mem
        .tags
        .iter()
        .map(|t| slugify(t))
        .filter(|t| t != "untitled")
        .collect();
    let slot = mem.slot.clone().unwrap_or_default();
    let text = mem
        .properties
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or(&mem.body)
        .to_string();
    let pinned = if mem.label == NodeLabel::Standard {
        true
    } else {
        mem.pinned
            .unwrap_or_else(|| open.as_ref().map(|o| o.pinned).unwrap_or(false))
    };
    let status = mem.status.unwrap_or(MemoryStatus::Active);
    let expires = mem.expires_at.map(|t| t.to_rfc3339()).unwrap_or_default();
    let hash = belief_hash(
        &title,
        &mem.body,
        &sections,
        &tags,
        pinned,
        &slot,
        &text,
        sensitivity,
        &audience,
        status,
        &expires,
    );

    if let Some(open) = &open {
        if !open.content_hash.is_empty() && open.content_hash == hash && mem.supersedes.is_none() {
            return Ok(recorded(
                mem.label,
                &scope,
                &slug,
                open.revision,
                &open.storage_name,
                redaction_count,
                sensitivity,
            ));
        }
    }

    let now = Utc::now().to_rfc3339();
    let valid_from = mem
        .valid_from
        .map(|t| t.to_rfc3339())
        .unwrap_or_else(|| now.clone());
    let revision = open
        .as_ref()
        .map(|o| o.revision.saturating_add(1))
        .unwrap_or(1);
    let storage = open_key(&scope, &slug);
    let label = mem.label.as_str();
    let status = status.as_str().to_string();

    if let Some(open) = &open {
        let archived = archived_key(&scope, &slug, open.revision);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("old".into(), str_val(&open.storage_name));
        params.insert("archived".into(), str_val(&archived));
        params.insert("now".into(), str_val(&now));
        params.insert("validTo".into(), str_val(&valid_from));
        params.insert("changeSeq".into(), int_val(next_change_seq(vault)?));
        let q = format!(
            "MATCH (n:{label} {{name: $old}}) \
             SET n.name = $archived, n.closedAt = $now, n.validTo = $validTo, n.status = 'superseded', \
                 n.changeSeq = $changeSeq, n.changeOp = 'close'"
        );
        conn.query_with_params(&q, params).map_err(map_err)?;
    }

    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(&storage));
    params.insert("slug".into(), str_val(&slug));
    params.insert("scope".into(), str_val(&scope));
    params.insert("title".into(), str_val(&title));
    params.insert("body".into(), str_val(&mem.body));
    params.insert("status".into(), str_val(&status));
    params.insert("slot".into(), opt_str(mem.slot.clone()));
    params.insert("pinned".into(), bool_val(pinned));
    params.insert("validFrom".into(), str_val(&valid_from));
    params.insert("recordedAt".into(), str_val(&now));
    params.insert("revision".into(), int_val(revision as i64));
    params.insert("hash".into(), str_val(&hash));
    params.insert("tags".into(), list_str(&tags));
    params.insert("text".into(), str_val(&text));
    params.insert("sensitivity".into(), str_val(sensitivity.as_str()));
    params.insert("audience".into(), list_str(&audience));
    params.insert("changeSeq".into(), int_val(next_change_seq(vault)?));
    params.insert(
        "expiresAt".into(),
        opt_str(mem.expires_at.map(|t| t.to_rfc3339())),
    );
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
    for key in SECTIONS {
        params.insert(
            (*key).into(),
            str_val(sections.get(*key).cloned().unwrap_or_default()),
        );
    }
    let embed_set = if mem.embedding.is_some() {
        let dims = vault.embed_dims();
        if let Some(emb) = &mem.embedding {
            params.insert(
                "embedding".into(),
                Value::List(std::sync::Arc::new(
                    emb.iter().map(|f| Value::Float(*f as f64)).collect(),
                )),
            );
        }
        format!(", n.embedding = vector($embedding, {dims}, FLOAT32)")
    } else {
        String::new()
    };
    let q = format!(
        "MERGE (n:{label} {{name: $name}}) \
         SET n.slug = $slug, n.scope = $scope, n.title = $title, n.body = $body, \
             n.status = $status, n.slot = $slot, n.pinned = $pinned, \
             n.validFrom = $validFrom, n.recordedAt = $recordedAt, n.revision = $revision, \
             n.contentHash = $hash, n.tags = $tags, n.text = $text, n.decidedAt = $decidedAt, \
             n.sensitivity = $sensitivity, n.audience = $audience, \
             n.changeSeq = $changeSeq, n.changeOp = 'upsert', n.indexed = false, \
             n.expiresAt = $expiresAt, \
             n.grounds = $grounds, n.alternatives = $alternatives, n.symptom = $symptom, \
             n.root_cause = $root_cause, n.fix = $fix, n.components = $components, \
             n.data_flow = $data_flow, n.rationale = $rationale, n.examples = $examples \
             {embed_set} \
         RETURN n.name"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;

    link_scope(vault, label, &storage, &scope)?;
    if mem.project.is_some() {
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&storage));
        params.insert(
            "project".into(),
            str_val(slugify(mem.project.as_deref().unwrap_or(""))),
        );
        let q = format!(
            "MATCH (n:{label} {{name: $name}}) MATCH (p:Project {{name: $project}}) \
             MERGE (n)-[:IN_PROJECT]->(p)"
        );
        conn.query_with_params(&q, params).map_err(map_err)?;
    }
    for topic in &mem.topics {
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&storage));
        params.insert("topic".into(), str_val(slugify(topic)));
        let q = format!(
            "MATCH (n:{label} {{name: $name}}) MATCH (t:Topic {{name: $topic}}) MERGE (n)-[:ABOUT]->(t)"
        );
        conn.query_with_params(&q, params).map_err(map_err)?;
    }
    for person in &mem.decided_by {
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&storage));
        params.insert("person".into(), str_val(slugify(&person.name)));
        let q = format!(
            "MATCH (n:{label} {{name: $name}}) MATCH (p:Person {{name: $person}}) \
             MERGE (n)-[:DECIDED_BY]->(p)"
        );
        conn.query_with_params(&q, params).map_err(map_err)?;
    }

    let derived = mem.derived_from.clone().or_else(|| {
        mem.from_episode.as_ref().map(|episode| DerivedFrom {
            episode: episode.clone(),
            segment_keys: vec![],
            url: None,
        })
    });
    if let Some(derived) = derived {
        link_episode(vault, label, &storage, &derived, &scope)?;
    }

    if let Some(open) = &open {
        let archived = archived_key(&scope, &slug, open.revision);
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("name".into(), str_val(&storage));
        params.insert("old".into(), str_val(&archived));
        params.insert("reason".into(), opt_str(mem.supersede_reason.clone()));
        let q = format!(
            "MATCH (n:{label} {{name: $name}}) MATCH (old:{label} {{name: $old}}) \
             MERGE (n)-[r:SUPERSEDES]->(old) SET r.reason = coalesce($reason, 'revision')"
        );
        conn.query_with_params(&q, params).map_err(map_err)?;
    } else if let Some(target) = &mem.supersedes {
        close_superseded(
            vault,
            label,
            &scope,
            target,
            &storage,
            &valid_from,
            &now,
            mem.supersede_reason.as_deref(),
        )?;
    }

    Ok(recorded(
        mem.label,
        &scope,
        &slug,
        revision,
        &storage,
        redaction_count,
        sensitivity,
    ))
}

pub fn ingest_episode(vault: &Vault, ep: &EpisodeInput) -> Result<EpisodeWriteResult> {
    ingest_episode_with(vault, ep, &RedactionConfig::default(), false)
}

pub fn ingest_episode_with(
    vault: &Vault,
    ep: &EpisodeInput,
    redaction: &RedactionConfig,
    allow_lower: bool,
) -> Result<EpisodeWriteResult> {
    let (ep, redaction_count) = redact_episode(ep, redaction);
    let ep = &ep;
    let external = ep
        .external_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| ep.idempotency_key.clone());
    if external.trim().is_empty() {
        return Err(Error::Validation(
            "external_id or idempotency_key is required".into(),
        ));
    }
    if ep.body.trim().is_empty() && ep.segments.is_empty() {
        return Err(Error::Validation(
            "episode body or segments are required".into(),
        ));
    }
    let scope = resolve_scope(ep.scope.as_deref(), ep.project.as_deref())?;
    ensure_scope(vault, &scope)?;
    if let Some(project) = &ep.project {
        MemoryRepository::ensure_project(vault, project)?;
    }
    if let Some(author) = &ep.author {
        MemoryRepository::ensure_person(vault, author, None)?;
    }
    for mention in &ep.mentions {
        MemoryRepository::ensure_person(vault, mention, None)?;
    }
    for segment in &ep.segments {
        if let Some(author) = &segment.author {
            MemoryRepository::ensure_person(vault, author, None)?;
        }
    }
    for topic in &ep.topics {
        MemoryRepository::ensure_topic(vault, topic)?;
    }

    let qualified = format!("{scope}::{external}");
    let existing = find_episode(vault, &scope, &external, &qualified)?;
    if existing.is_some() && ep.mode == EpisodeMode::CreateOnly {
        return Err(Error::Conflict(
            "create_only: an episode with this external id already exists".into(),
        ));
    }

    let started = ep
        .started_at
        .map(|t| t.to_rfc3339())
        .or_else(|| existing.as_ref().and_then(|e| e.started_at.clone()))
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let slug = existing
        .as_ref()
        .map(|e| e.slug.clone())
        .unwrap_or_else(|| {
            let day = ep
                .started_at
                .unwrap_or_else(Utc::now)
                .format("%Y-%m-%d")
                .to_string();
            format!("{}-{}", day, slugify(&external))
        });
    if existing.is_none() {
        if let Some(collision) = find_episode_by_slug(vault, &scope, &slug)? {
            let other = collision.external_key.as_deref().unwrap_or("");
            if other != external {
                return Err(Error::Conflict(format!(
                    "episode slug {slug} already exists in scope {scope} for a different external id"
                )));
            }
        }
    }
    let storage = existing
        .as_ref()
        .map(|e| e.storage_name.clone())
        .unwrap_or_else(|| open_key(&scope, &slug));

    let prior_body = existing
        .as_ref()
        .map(|e| e.body.clone())
        .unwrap_or_default();
    let (sensitivity, audience) =
        episode_trust_for(vault, &scope, ep, existing.as_ref(), allow_lower)?;
    let (body, stats) = if ep.segments.is_empty() {
        if existing.is_some() && ep.mode != EpisodeMode::Replace {
            (prior_body.clone(), memory_core::SegmentStats::default())
        } else {
            (ep.body.clone(), memory_core::SegmentStats::default())
        }
    } else {
        apply_segments(&prior_body, &ep.segments, ep.mode)?
    };
    let summary = ep
        .summary
        .clone()
        .or_else(|| existing.as_ref().and_then(|e| e.summary.clone()));
    let agent = ep
        .agent
        .clone()
        .or_else(|| existing.as_ref().and_then(|e| e.agent.clone()));
    let channel = ep
        .channel
        .clone()
        .or_else(|| existing.as_ref().and_then(|e| e.channel.clone()));
    let thread_ts = ep
        .thread_ts
        .clone()
        .or_else(|| existing.as_ref().and_then(|e| e.thread_ts.clone()));
    let permalink = ep
        .permalink
        .clone()
        .or_else(|| existing.as_ref().and_then(|e| e.permalink.clone()));
    let ended_at = ep
        .ended_at
        .map(|t| t.to_rfc3339())
        .or_else(|| existing.as_ref().and_then(|e| e.ended_at.clone()));
    let changed = existing
        .as_ref()
        .map(|e| {
            e.body != body
                || e.summary != summary
                || e.sensitivity != sensitivity
                || e.audience != audience
        })
        .unwrap_or(true);
    let revision = match &existing {
        Some(existing) if changed => existing.revision.saturating_add(1),
        Some(existing) => existing.revision,
        None => 1,
    };
    let source_ref = ep
        .source_ref
        .as_ref()
        .map(|v| v.to_string())
        .or_else(|| existing.as_ref().and_then(|e| e.source_ref.clone()));
    let segments = parse_transcript(&body);
    let last = segments.last();

    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(&storage));
    params.insert("slug".into(), str_val(&slug));
    params.insert("scope".into(), str_val(&scope));
    params.insert("key".into(), str_val(&qualified));
    params.insert("externalKey".into(), str_val(&external));
    params.insert("source".into(), str_val(ep.source.as_str()));
    params.insert("body".into(), str_val(&body));
    params.insert("summary".into(), opt_str(summary.clone()));
    params.insert("agent".into(), opt_str(agent));
    params.insert("channel".into(), opt_str(channel));
    params.insert("threadTs".into(), opt_str(thread_ts));
    params.insert("permalink".into(), opt_str(permalink));
    params.insert("sourceRef".into(), opt_str(source_ref));
    params.insert("startedAt".into(), str_val(started));
    params.insert("endedAt".into(), opt_str(ended_at));
    params.insert("revision".into(), int_val(revision as i64));
    params.insert("sensitivity".into(), str_val(sensitivity.as_str()));
    params.insert("audience".into(), list_str(&audience));
    let change_set = if changed {
        params.insert("changeSeq".into(), int_val(next_change_seq(vault)?));
        ", e.changeSeq = $changeSeq, e.changeOp = 'upsert', e.indexed = false"
    } else {
        ""
    };
    params.insert(
        "author".into(),
        opt_str(ep.author.as_ref().map(|a| slugify(a))),
    );
    params.insert(
        "project".into(),
        opt_str(ep.project.as_ref().map(|p| slugify(p))),
    );
    conn.query_with_params(
        &format!(
            "MERGE (e:Episode {{name: $name}}) \
             SET e.slug = $slug, e.scope = $scope, e.idempotencyKey = $key, e.externalId = $key, \
                 e.externalKey = $externalKey, e.source = $source, e.body = $body, e.summary = $summary, \
                 e.agent = $agent, e.channel = $channel, e.threadTs = $threadTs, e.permalink = $permalink, \
                 e.sourceRef = $sourceRef, e.startedAt = $startedAt, e.endedAt = $endedAt, e.revision = $revision, \
                 e.sensitivity = $sensitivity, e.audience = $audience \
                 {change_set} \
             RETURN e.name"
        ),
        params.clone(),
    )
    .map_err(map_err)?;
    drop(conn);
    link_scope(vault, "Episode", &storage, &scope)?;
    if ep.author.is_some() {
        relate_to(
            vault,
            "Episode",
            &storage,
            "Person",
            &slugify(ep.author.as_deref().unwrap_or("")),
            "AUTHORED_BY",
        )?;
    }
    if ep.project.is_some() {
        relate_to(
            vault,
            "Episode",
            &storage,
            "Project",
            &slugify(ep.project.as_deref().unwrap_or("")),
            "IN_PROJECT",
        )?;
    }
    for mention in &ep.mentions {
        relate_to(
            vault,
            "Episode",
            &storage,
            "Person",
            &slugify(mention),
            "MENTIONS",
        )?;
    }
    for topic in &ep.topics {
        relate_to(
            vault,
            "Episode",
            &storage,
            "Topic",
            &slugify(topic),
            "MENTIONS",
        )?;
    }
    for segment in &ep.segments {
        if let Some(author) = &segment.author {
            relate_to(
                vault,
                "Episode",
                &storage,
                "Person",
                &slugify(author),
                "MENTIONS",
            )?;
        }
    }

    // Embed only new/updated segment text (or a short first-write body). Never the full episode.
    let index_text = if !stats.changed_text.is_empty() {
        stats.changed_text
    } else if existing.is_none() {
        summary
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| body.chars().take(8_000).collect())
    } else {
        String::new()
    };
    Ok(EpisodeWriteResult {
        episode: storage,
        id: public_id(&scope, "episode", &slug, None),
        slug,
        revision,
        segments_added: stats.added,
        segments_skipped: stats.skipped,
        segments_updated: stats.updated,
        last_segment_key: last.map(|s| s.key.clone()),
        last_segment_at: last.and_then(|s| s.at.clone()),
        index_text,
        redactions: redaction_count,
        sensitivity,
    })
}

pub fn read_episode(
    vault: &Vault,
    id: Option<&str>,
    scope: Option<&str>,
    external_id: Option<&str>,
) -> Result<EpisodeRecord> {
    let (scope, external) = if let Some(id) = id {
        match parse_public_id(id)? {
            NodeRef::Node(parsed) => (parsed.scope, None),
            NodeRef::Scope(_) => {
                return Err(Error::Validation("scope id is not an episode".into()));
            }
        }
    } else {
        let scope = resolve_scope(scope, None)?;
        (scope, external_id.map(str::to_string))
    };
    let found = if let Some(external) = external.as_deref() {
        let qualified = format!("{scope}::{external}");
        find_episode(vault, &scope, external, &qualified)?
    } else if let Some(id) = id {
        let NodeRef::Node(parsed) = parse_public_id(id)? else {
            return Err(Error::NotFound(id.into()));
        };
        find_episode_by_slug(vault, &parsed.scope, &parsed.slug)?
    } else {
        return Err(Error::Validation(
            "episode lookup needs id or scope and external_id".into(),
        ));
    };
    let Some(found) = found else {
        return Err(Error::NotFound("episode".into()));
    };
    let parsed = parse_transcript(&found.body);
    Ok(EpisodeRecord {
        id: public_id(&found.scope, "episode", &found.slug, None),
        episode: found.storage_name,
        slug: found.slug,
        scope: found.scope,
        external_id: found.external_key,
        source: found.source,
        revision: found.revision,
        summary: found.summary,
        body: found.body.clone(),
        last_segment_key: parsed.last().map(|s| s.key.clone()),
        last_segment_at: parsed.last().and_then(|s| s.at.clone()),
        sensitivity: found.sensitivity,
        audience: found.audience.clone(),
        segments: parsed
            .into_iter()
            .map(|s| EpisodeSegment {
                segment_key: s.key,
                at: s.at,
                author: s.author,
                text: s.text,
            })
            .collect(),
    })
}

pub fn link_nodes(
    vault: &Vault,
    from: &str,
    to: &str,
    rel: &str,
    segment_keys: &[String],
    url: Option<&str>,
) -> Result<()> {
    let rel = canonical_rel(rel)?;
    let (from_label, from_name) = resolve_endpoint(vault, from)?;
    let (to_label, to_name) = resolve_endpoint(vault, to)?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("from".into(), str_val(&from_name));
    params.insert("to".into(), str_val(&to_name));
    params.insert("keys".into(), list_str(segment_keys));
    params.insert("url".into(), opt_str(url.map(str::to_string)));
    let q = format!(
        "MATCH (a:{from_label} {{name: $from}}) MATCH (b:{to_label} {{name: $to}}) \
         MERGE (a)-[r:{rel}]->(b) \
         SET r.segmentKeys = $keys, r.url = $url"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    Ok(())
}

fn recorded(
    label: NodeLabel,
    scope: &str,
    slug: &str,
    revision: u32,
    storage: &str,
    redactions: u32,
    sensitivity: Sensitivity,
) -> RecordedMemory {
    RecordedMemory {
        name: slug.to_string(),
        id: public_id(scope, label.as_str(), slug, None),
        revision,
        storage_name: storage.to_string(),
        redactions,
        sensitivity,
    }
}

#[allow(clippy::too_many_arguments)]
fn belief_hash(
    title: &str,
    body: &str,
    sections: &BTreeMap<String, String>,
    tags: &[String],
    pinned: bool,
    slot: &str,
    text: &str,
    sensitivity: Sensitivity,
    audience: &[String],
    status: MemoryStatus,
    expires_at: &str,
) -> String {
    let mut parts = vec![
        title.to_string(),
        body.to_string(),
        slot.to_string(),
        text.to_string(),
        pinned.to_string(),
        sensitivity.as_str().to_string(),
        status.as_str().to_string(),
        expires_at.to_string(),
    ];
    parts.extend(audience.iter().cloned());
    for (key, value) in sections {
        if key.starts_with('_') {
            continue;
        }
        parts.push(format!("{key}={value}"));
    }
    parts.extend(tags.iter().cloned());
    content_hash(&parts)
}

fn find_open(
    vault: &Vault,
    label: NodeLabel,
    scope: &str,
    slug: &str,
) -> Result<Option<OpenBelief>> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(scope));
    params.insert("slug".into(), str_val(slug));
    let returns = SECTIONS
        .iter()
        .map(|k| format!("n.{k} AS {k}"))
        .collect::<Vec<_>>()
        .join(", ");
    let q = format!(
        "MATCH (n:{}) WHERE n.scope = $scope AND n.slug = $slug AND n.closedAt IS NULL \
         RETURN n.name AS name, n.revision AS revision, n.contentHash AS contentHash, \
                n.title AS title, n.body AS body, n.tags AS tags, n.sensitivity AS sensitivity, \
                n.pinned AS pinned, {returns} LIMIT 1",
        label.as_str()
    );
    let res = conn.query_with_params(&q, params).map_err(map_err)?;
    let Some(row) = res.rows.first() else {
        return Ok(None);
    };
    let map = row_map(&res.header.columns, row);
    let mut sections = BTreeMap::new();
    sections.insert(
        "_title".into(),
        as_string(map.get("title").unwrap_or(&Value::Null)).unwrap_or_default(),
    );
    sections.insert(
        "_body".into(),
        as_string(map.get("body").unwrap_or(&Value::Null)).unwrap_or_default(),
    );
    if let Some(Value::List(tags)) = map.get("tags") {
        let joined = tags
            .iter()
            .filter_map(as_string)
            .collect::<Vec<_>>()
            .join(",");
        sections.insert("_tags".into(), joined);
    }
    for key in SECTIONS {
        let value = as_string(map.get(*key).unwrap_or(&Value::Null)).unwrap_or_default();
        if !value.is_empty() {
            sections.insert((*key).into(), value);
        }
    }
    Ok(Some(OpenBelief {
        storage_name: as_string(map.get("name").unwrap_or(&Value::Null)).unwrap_or_default(),
        revision: as_i64(map.get("revision").unwrap_or(&Value::Null)).unwrap_or(1) as u32,
        content_hash: as_string(map.get("contentHash").unwrap_or(&Value::Null)).unwrap_or_default(),
        sections,
        sensitivity: as_string(map.get("sensitivity").unwrap_or(&Value::Null))
            .as_deref()
            .and_then(Sensitivity::parse)
            .unwrap_or(Sensitivity::Internal),
        pinned: as_bool(map.get("pinned").unwrap_or(&Value::Null)).unwrap_or(false),
    }))
}

fn link_scope(vault: &Vault, label: &str, storage: &str, scope: &str) -> Result<()> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(storage));
    params.insert("scope".into(), str_val(scope_key(scope)));
    let q = format!(
        "MATCH (n:{label} {{name: $name}}) MATCH (s:Scope {{name: $scope}}) MERGE (n)-[:IN_SCOPE]->(s)"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    Ok(())
}

fn relate_to(
    vault: &Vault,
    from_label: &str,
    from: &str,
    to_label: &str,
    to: &str,
    rel: &str,
) -> Result<()> {
    if to.is_empty() {
        return Ok(());
    }
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("from".into(), str_val(from));
    params.insert("to".into(), str_val(to));
    let q = format!(
        "MATCH (a:{from_label} {{name: $from}}) MATCH (b:{to_label} {{name: $to}}) MERGE (a)-[:{rel}]->(b)"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    Ok(())
}

fn link_episode(
    vault: &Vault,
    label: &str,
    storage: &str,
    derived: &DerivedFrom,
    scope: &str,
) -> Result<()> {
    let target = resolve_episode_name(vault, &derived.episode, Some(scope))?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(storage));
    params.insert("episode".into(), str_val(&target));
    params.insert("keys".into(), list_str(&derived.segment_keys));
    params.insert("url".into(), opt_str(derived.url.clone()));
    let q = format!(
        "MATCH (n:{label} {{name: $name}}) MATCH (ep:Episode {{name: $episode}}) \
         MERGE (n)-[r:FROM_EPISODE]->(ep) SET r.segmentKeys = $keys, r.url = $url"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    Ok(())
}

fn resolve_episode_name(vault: &Vault, reference: &str, scope: Option<&str>) -> Result<String> {
    if let Ok(NodeRef::Node(parsed)) = parse_public_id(reference) {
        if let Some(expected) = scope {
            if parsed.scope != expected {
                return Err(Error::Forbidden(
                    "derived_from episode must be in the same scope as the write".into(),
                ));
            }
        }
        if let Some(found) = find_episode_by_slug(vault, &parsed.scope, &parsed.slug)? {
            return Ok(found.storage_name);
        }
    }
    if let Some(scope) = scope {
        if let Some(found) = find_episode_by_slug(vault, scope, reference)? {
            return Ok(found.storage_name);
        }
        let qualified = format!("{scope}::{reference}");
        if let Some(found) = find_episode(vault, scope, reference, &qualified)? {
            return Ok(found.storage_name);
        }
        return Err(Error::NotFound(format!("episode {reference}")));
    }
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("ref".into(), str_val(reference));
    let res = conn
        .query_with_params(
            "MATCH (e:Episode) \
             WHERE e.name = $ref OR e.slug = $ref OR e.externalId = $ref OR e.externalKey = $ref \
                OR e.idempotencyKey = $ref \
             RETURN e.name AS name LIMIT 1",
            params,
        )
        .map_err(map_err)?;
    as_string(res.rows.first().map(|r| &r[0]).unwrap_or(&Value::Null))
        .ok_or_else(|| Error::NotFound(format!("episode {reference}")))
}

#[allow(clippy::too_many_arguments)]
fn close_superseded(
    vault: &Vault,
    label: &str,
    scope: &str,
    target: &str,
    storage: &str,
    valid_from: &str,
    now: &str,
    reason: Option<&str>,
) -> Result<()> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("target".into(), str_val(target));
    params.insert("scope".into(), str_val(scope));
    params.insert("name".into(), str_val(storage));
    params.insert("validTo".into(), str_val(valid_from));
    params.insert("now".into(), str_val(now));
    params.insert("reason".into(), opt_str(reason.map(str::to_string)));
    params.insert("changeSeq".into(), int_val(next_change_seq(vault)?));
    let q = format!(
        "MATCH (old:{label}) \
         WHERE (old.name = $target OR (old.slug = $target AND old.scope = $scope)) \
           AND old.closedAt IS NULL AND old.name <> $name \
         SET old.closedAt = $now, old.validTo = $validTo, old.status = 'superseded', \
             old.changeSeq = $changeSeq, old.changeOp = 'close' \
         WITH old \
         MATCH (n:{label} {{name: $name}}) \
         MERGE (n)-[r:SUPERSEDES]->(old) SET r.reason = coalesce($reason, '')"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    Ok(())
}

struct StoredEpisode {
    storage_name: String,
    slug: String,
    scope: String,
    body: String,
    summary: Option<String>,
    revision: u32,
    source: String,
    external_key: Option<String>,
    source_ref: Option<String>,
    sensitivity: Sensitivity,
    audience: Vec<String>,
    agent: Option<String>,
    channel: Option<String>,
    thread_ts: Option<String>,
    permalink: Option<String>,
    started_at: Option<String>,
    ended_at: Option<String>,
}

fn find_episode(
    vault: &Vault,
    scope: &str,
    external: &str,
    qualified: &str,
) -> Result<Option<StoredEpisode>> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(scope));
    params.insert("external".into(), str_val(external));
    params.insert("qualified".into(), str_val(qualified));
    let res = conn
        .query_with_params(
            "MATCH (e:Episode) \
             WHERE e.externalId = $qualified OR e.idempotencyKey = $qualified \
                OR (e.scope = $scope AND (e.externalKey = $external OR e.idempotencyKey = $external)) \
             RETURN e.name AS name, e.slug AS slug, e.scope AS scope, e.body AS body, \
                    e.summary AS summary, e.revision AS revision, e.source AS source, \
                    e.externalKey AS externalKey, e.sourceRef AS sourceRef, \
                    e.sensitivity AS sensitivity, e.audience AS audience, \
                    e.agent AS agent, e.channel AS channel, e.threadTs AS threadTs, \
                    e.permalink AS permalink, e.startedAt AS startedAt, e.endedAt AS endedAt \
             LIMIT 1",
            params,
        )
        .map_err(map_err)?;
    Ok(res
        .rows
        .first()
        .map(|row| episode_from_row(&res.header.columns, row)))
}

fn find_episode_by_slug(vault: &Vault, scope: &str, slug: &str) -> Result<Option<StoredEpisode>> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(scope));
    params.insert("slug".into(), str_val(slug));
    let res = conn
        .query_with_params(
            "MATCH (e:Episode) WHERE e.scope = $scope AND (e.slug = $slug OR e.name = $slug) \
             RETURN e.name AS name, e.slug AS slug, e.scope AS scope, e.body AS body, \
                    e.summary AS summary, e.revision AS revision, e.source AS source, \
                    e.externalKey AS externalKey, e.sourceRef AS sourceRef, \
                    e.sensitivity AS sensitivity, e.audience AS audience, \
                    e.agent AS agent, e.channel AS channel, e.threadTs AS threadTs, \
                    e.permalink AS permalink, e.startedAt AS startedAt, e.endedAt AS endedAt \
             LIMIT 1",
            params,
        )
        .map_err(map_err)?;
    Ok(res
        .rows
        .first()
        .map(|row| episode_from_row(&res.header.columns, row)))
}

fn episode_from_row(columns: &[String], row: &[Value]) -> StoredEpisode {
    let map = row_map(columns, row);
    let slug = as_string(map.get("slug").unwrap_or(&Value::Null))
        .or_else(|| as_string(map.get("name").unwrap_or(&Value::Null)))
        .unwrap_or_default();
    StoredEpisode {
        storage_name: as_string(map.get("name").unwrap_or(&Value::Null)).unwrap_or_default(),
        scope: as_string(map.get("scope").unwrap_or(&Value::Null))
            .unwrap_or_else(|| "default".into()),
        slug,
        body: as_string(map.get("body").unwrap_or(&Value::Null)).unwrap_or_default(),
        summary: as_string(map.get("summary").unwrap_or(&Value::Null)),
        revision: as_i64(map.get("revision").unwrap_or(&Value::Null)).unwrap_or(1) as u32,
        source: as_string(map.get("source").unwrap_or(&Value::Null)).unwrap_or_default(),
        external_key: as_string(map.get("externalKey").unwrap_or(&Value::Null)),
        source_ref: as_string(map.get("sourceRef").unwrap_or(&Value::Null)),
        sensitivity: as_string(map.get("sensitivity").unwrap_or(&Value::Null))
            .as_deref()
            .and_then(Sensitivity::parse)
            .unwrap_or(Sensitivity::Internal),
        audience: match map.get("audience") {
            Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
            _ => Vec::new(),
        },
        agent: as_string(map.get("agent").unwrap_or(&Value::Null)),
        channel: as_string(map.get("channel").unwrap_or(&Value::Null)),
        thread_ts: as_string(map.get("threadTs").unwrap_or(&Value::Null)),
        permalink: as_string(map.get("permalink").unwrap_or(&Value::Null)),
        started_at: as_string(map.get("startedAt").unwrap_or(&Value::Null)),
        ended_at: as_string(map.get("endedAt").unwrap_or(&Value::Null)),
    }
}

fn redact_memory(mem: &MemoryWrite, cfg: &RedactionConfig) -> (MemoryWrite, u32) {
    let mut mem = mem.clone();
    let mut count = 0;
    if let Some(title) = mem.title.as_mut() {
        count += redact_owned(title, cfg);
    }
    count += redact_owned(&mut mem.body, cfg);
    for value in mem.sections.values_mut() {
        count += redact_owned(value, cfg);
    }
    for value in mem.append_sections.values_mut() {
        count += redact_owned(value, cfg);
    }
    for value in mem.properties.values_mut() {
        if let Some(text) = value.as_str() {
            let (next, n) = memory_core::redact(text, cfg);
            count += n;
            if n > 0 {
                *value = serde_json::Value::String(next);
            }
        }
    }
    (mem, count)
}

fn redact_episode(ep: &EpisodeInput, cfg: &RedactionConfig) -> (EpisodeInput, u32) {
    let mut ep = ep.clone();
    let mut count = redact_owned(&mut ep.body, cfg);
    if let Some(summary) = ep.summary.as_mut() {
        count += redact_owned(summary, cfg);
    }
    for segment in &mut ep.segments {
        count += redact_owned(&mut segment.text, cfg);
    }
    (ep, count)
}

fn scope_sensitivity(vault: &Vault, scope: &str) -> Sensitivity {
    let mut conn = match vault.connect() {
        Ok(conn) => conn,
        Err(_) => return Sensitivity::Internal,
    };
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(scope_key(scope)));
    let Ok(res) = conn.query_with_params(
        "MATCH (s:Scope {name: $name}) RETURN s.defaultSensitivity AS sensitivity LIMIT 1",
        params,
    ) else {
        return Sensitivity::Internal;
    };
    as_string(res.rows.first().map(|row| &row[0]).unwrap_or(&Value::Null))
        .as_deref()
        .and_then(Sensitivity::parse)
        .unwrap_or(Sensitivity::Internal)
}

fn episode_trust_for(
    vault: &Vault,
    scope: &str,
    ep: &EpisodeInput,
    existing: Option<&StoredEpisode>,
    allow_lower: bool,
) -> Result<(Sensitivity, Vec<String>)> {
    let base = match ep.sensitivity {
        Some(requested) => {
            if let Some(existing) = existing {
                if requested < existing.sensitivity && !allow_lower {
                    return Err(Error::Forbidden(
                        "curate capability is required to lower sensitivity".into(),
                    ));
                }
            }
            requested
        }
        None => existing
            .map(|e| e.sensitivity)
            .unwrap_or_else(|| scope_sensitivity(vault, scope)),
    };
    let audience = if ep.audience.is_empty() {
        existing
            .map(|e| e.audience.as_slice())
            .unwrap_or(&[])
            .to_vec()
    } else if let Some(existing) = existing {
        let mut audience = existing.audience.clone();
        let mut widened = false;
        for id in &ep.audience {
            if !audience.iter().any(|have| have == id) {
                audience.push(id.clone());
                widened = true;
            }
        }
        if widened && !allow_lower {
            return Err(Error::Forbidden(
                "curate capability is required to widen audience".into(),
            ));
        }
        audience
    } else {
        ep.audience.clone()
    };
    let segments: Vec<(Option<Sensitivity>, &[String])> = ep
        .segments
        .iter()
        .map(|segment| (segment.sensitivity, segment.audience.as_slice()))
        .collect();
    Ok(inherit_trust(base, &audience, &segments))
}

/// Sensitivity and audience stored on an episode, looked up by storage name, slug, or external id.
pub type NoteTrust = (Sensitivity, Vec<String>, Option<String>);

pub fn note_trust(vault: &Vault, reference: &str) -> Result<Option<NoteTrust>> {
    if let Ok(NodeRef::Node(parsed)) = parse_public_id(reference) {
        if let Some(found) = find_episode_by_slug(vault, &parsed.scope, &parsed.slug)? {
            return Ok(Some((found.sensitivity, found.audience, Some(found.scope))));
        }
    }
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("ref".into(), str_val(reference));
    let res = conn
        .query_with_params(
            "MATCH (n) \
             WHERE n.name = $ref OR n.slug = $ref OR n.externalId = $ref OR n.externalKey = $ref \
                OR n.idempotencyKey = $ref \
             RETURN n.sensitivity AS sensitivity, n.audience AS audience, n.scope AS scope LIMIT 1",
            params,
        )
        .map_err(map_err)?;
    let Some(row) = res.rows.first() else {
        return Ok(None);
    };
    let map = row_map(&res.header.columns, row);
    let sensitivity = as_string(map.get("sensitivity").unwrap_or(&Value::Null))
        .as_deref()
        .and_then(Sensitivity::parse)
        .unwrap_or(Sensitivity::Internal);
    let audience = match map.get("audience") {
        Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
        _ => Vec::new(),
    };
    Ok(Some((
        sensitivity,
        audience,
        as_string(map.get("scope").unwrap_or(&Value::Null)),
    )))
}

pub fn apply_inherited_trust(
    vault: &Vault,
    mem: &mut MemoryWrite,
    allow_lower: bool,
) -> Result<()> {
    let source = mem
        .derived_from
        .as_ref()
        .map(|derived| derived.episode.clone())
        .or_else(|| mem.from_episode.clone());
    let Some(source) = source else {
        return Ok(());
    };
    let Some((inherited, audience, scope)) = note_trust(vault, &source)? else {
        return Ok(());
    };
    if let (Some(write_scope), Some(episode_scope)) = (mem.scope.as_deref(), scope.as_deref()) {
        if write_scope != episode_scope {
            return Err(Error::Forbidden(
                "derived_from episode must be in the same scope as the write".into(),
            ));
        }
    }
    if let Some(requested) = mem.sensitivity {
        if requested < inherited && !allow_lower {
            return Err(Error::Forbidden(
                "curate capability is required to lower sensitivity".into(),
            ));
        }
    } else {
        mem.sensitivity = Some(inherited);
    }
    if mem.audience.is_empty() {
        mem.audience = audience;
    } else {
        let widened = mem
            .audience
            .iter()
            .any(|id| !audience.iter().any(|have| have == id));
        if widened && !allow_lower {
            return Err(Error::Forbidden(
                "curate capability is required to widen audience".into(),
            ));
        }
    }
    if mem.scope.is_none() {
        mem.scope = scope;
    }
    Ok(())
}

/// Resolve the scope a link endpoint lives in (public id, storage name, or slug).
pub fn endpoint_scope(vault: &Vault, reference: &str) -> Result<Option<String>> {
    match parse_public_id(reference) {
        Ok(NodeRef::Scope(path)) => Ok(Some(path)),
        Ok(NodeRef::Node(parsed)) => Ok(Some(parsed.scope)),
        Err(_) => {
            let mut conn = vault.connect()?;
            let mut params = BTreeMap::new();
            params.insert("ref".into(), str_val(reference));
            let res = conn
                .query_with_params(
                    "MATCH (n) WHERE n.name = $ref OR n.slug = $ref \
                     RETURN n.scope AS scope, n.path AS path, head(labels(n)) AS label LIMIT 1",
                    params,
                )
                .map_err(map_err)?;
            let Some(row) = res.rows.first() else {
                return Err(Error::NotFound(reference.into()));
            };
            let map = row_map(&res.header.columns, row);
            let label = as_string(map.get("label").unwrap_or(&Value::Null)).unwrap_or_default();
            if label == "Scope" {
                return Ok(as_string(map.get("path").unwrap_or(&Value::Null)));
            }
            Ok(as_string(map.get("scope").unwrap_or(&Value::Null)))
        }
    }
}

fn resolve_endpoint(vault: &Vault, reference: &str) -> Result<(String, String)> {
    match parse_public_id(reference) {
        Ok(NodeRef::Scope(path)) => Ok(("Scope".into(), scope_key(&path))),
        Ok(NodeRef::Node(parsed)) => {
            let label = cypher_node_label(&parsed.label)?;
            let mut conn = vault.connect()?;
            let mut params = BTreeMap::new();
            params.insert("scope".into(), str_val(&parsed.scope));
            params.insert("slug".into(), str_val(&parsed.slug));
            params.insert(
                "rev".into(),
                parsed
                    .revision
                    .map(|r| int_val(r as i64))
                    .unwrap_or(Value::Null),
            );
            let q = format!(
                "MATCH (n:{label}) WHERE n.scope = $scope AND n.slug = $slug \
                   AND ($rev IS NULL AND n.closedAt IS NULL OR n.revision = $rev) \
                 RETURN n.name AS name LIMIT 1"
            );
            let res = conn.query_with_params(&q, params).map_err(map_err)?;
            let name = as_string(res.rows.first().map(|r| &r[0]).unwrap_or(&Value::Null))
                .ok_or_else(|| Error::NotFound(reference.into()))?;
            Ok((label.to_string(), name))
        }
        Err(_) => {
            let mut conn = vault.connect()?;
            let mut params = BTreeMap::new();
            params.insert("ref".into(), str_val(reference));
            let res = conn
                .query_with_params(
                    "MATCH (n) WHERE n.name = $ref OR n.slug = $ref \
                     RETURN head(labels(n)) AS label, n.name AS name LIMIT 1",
                    params,
                )
                .map_err(map_err)?;
            let row = res
                .rows
                .first()
                .ok_or_else(|| Error::NotFound(reference.into()))?;
            let raw_label = as_string(&row[0]).ok_or_else(|| Error::NotFound(reference.into()))?;
            let label = cypher_node_label(&raw_label)?.to_string();
            let name = as_string(&row[1]).ok_or_else(|| Error::NotFound(reference.into()))?;
            Ok((label, name))
        }
    }
}

fn canonical_rel(raw: &str) -> Result<&'static str> {
    let upper = raw.trim().to_ascii_uppercase();
    REL_TYPES
        .iter()
        .copied()
        .find(|rel| *rel == upper)
        .ok_or_else(|| Error::Validation(format!("unknown relationship type `{raw}`")))
}

/// Import notes from a foreign project. The caller maps kinds onto Hippo labels.
/// Identity is `(scope, external_id)`. Episodes upsert; memories revise on content change.
/// Callers that set `server.replica` should claim each document scope first.
pub fn import_documents(
    vault: &Vault,
    source: &str,
    documents: &[ImportDocument],
    dry_run: bool,
    redaction: &RedactionConfig,
) -> Result<DocumentImportReport> {
    let source = source.trim();
    if source.is_empty() {
        return Err(Error::Validation("source must not be empty".into()));
    }
    let mut report = DocumentImportReport::default();
    for doc in documents {
        let label = NodeLabel::parse(&doc.label).ok_or_else(|| {
            Error::Validation(
                "label must be Episode, Decision, Architecture, Gotcha, Standard, Fact, or Concept"
                    .into(),
            )
        })?;
        if doc.external_id.trim().is_empty() {
            return Err(Error::Validation("external_id must not be empty".into()));
        }
        match label {
            NodeLabel::Episode => {
                classify_outcome(
                    &mut report,
                    import_episode_doc(vault, source, doc, dry_run, redaction)?,
                )?;
            }
            NodeLabel::Decision
            | NodeLabel::Architecture
            | NodeLabel::Gotcha
            | NodeLabel::Standard
            | NodeLabel::Fact
            | NodeLabel::Concept => {
                classify_outcome(
                    &mut report,
                    import_memory_doc(vault, source, label, doc, dry_run, redaction)?,
                )?;
            }
            other => {
                return Err(Error::Validation(format!(
                    "document import does not accept label {}",
                    other.as_str()
                )));
            }
        }
    }
    Ok(report)
}

#[derive(Clone, Copy)]
enum DocOutcome {
    Created,
    Updated,
    Skipped,
}

fn classify_outcome(report: &mut DocumentImportReport, outcome: DocOutcome) -> Result<()> {
    match outcome {
        DocOutcome::Created => report.created += 1,
        DocOutcome::Updated => report.updated += 1,
        DocOutcome::Skipped => report.skipped += 1,
    }
    Ok(())
}

fn import_episode_doc(
    vault: &Vault,
    source: &str,
    doc: &ImportDocument,
    dry_run: bool,
    redaction: &RedactionConfig,
) -> Result<DocOutcome> {
    let scope = memory_core::normalize_scope(&doc.scope)?;
    let external = doc.external_id.trim().to_string();
    let qualified = format!("{scope}::{external}");
    let existing = find_episode(vault, &scope, &external, &qualified)?;
    let ep = EpisodeInput {
        idempotency_key: external.clone(),
        external_id: Some(external),
        scope: Some(scope.clone()),
        source: EpisodeSource::parse(source),
        body: doc.body.clone(),
        summary: doc.summary.clone(),
        agent: None,
        channel: None,
        thread_ts: None,
        permalink: None,
        source_ref: None,
        segments: doc.segments.clone(),
        mode: EpisodeMode::Append,
        author: None,
        project: None,
        mentions: vec![],
        topics: doc.tags.clone(),
        started_at: doc.recorded_at,
        ended_at: None,
        extract_now: false,
        sensitivity: doc.sensitivity,
        audience: doc.audience.clone(),
    };
    let outcome = episode_dry_outcome(vault, &scope, existing.as_ref(), &ep)?;
    if dry_run || matches!(outcome, DocOutcome::Skipped) {
        return Ok(outcome);
    }
    // Document import is admin-backed; allow an explicit lower when the document says so.
    ingest_episode_with(vault, &ep, redaction, true)?;
    Ok(outcome)
}

fn episode_dry_outcome(
    vault: &Vault,
    scope: &str,
    existing: Option<&StoredEpisode>,
    ep: &EpisodeInput,
) -> Result<DocOutcome> {
    let Some(existing) = existing else {
        return Ok(DocOutcome::Created);
    };
    let prior_body = existing.body.clone();
    let (body, stats) = if ep.segments.is_empty() {
        if ep.mode != EpisodeMode::Replace {
            (prior_body, memory_core::SegmentStats::default())
        } else {
            (ep.body.clone(), memory_core::SegmentStats::default())
        }
    } else {
        apply_segments(&prior_body, &ep.segments, ep.mode)?
    };
    let summary = ep.summary.clone().or_else(|| existing.summary.clone());
    let (sensitivity, audience) = episode_trust_for(vault, scope, ep, Some(existing), true)?;
    let changed = existing.body != body
        || existing.summary != summary
        || existing.sensitivity != sensitivity
        || existing.audience != audience
        || stats.added > 0
        || stats.updated > 0;
    Ok(if changed {
        DocOutcome::Updated
    } else {
        DocOutcome::Skipped
    })
}

fn import_memory_doc(
    vault: &Vault,
    source: &str,
    label: NodeLabel,
    doc: &ImportDocument,
    dry_run: bool,
    redaction: &RedactionConfig,
) -> Result<DocOutcome> {
    let scope = memory_core::normalize_scope(&doc.scope)?;
    let slug = slugify(&doc.external_id);
    if slug.is_empty() || slug == "untitled" {
        return Err(Error::Validation("external_id must not be empty".into()));
    }
    let open = find_open(vault, label, &scope, &slug)?;
    let mem = MemoryWrite {
        label,
        name: doc.external_id.clone(),
        title: doc.title.clone(),
        body: doc.body.clone(),
        sections: BTreeMap::new(),
        properties: BTreeMap::new(),
        project: None,
        topics: vec![],
        decided_by: vec![],
        from_episode: None,
        supersedes: None,
        supersede_reason: None,
        slot: None,
        pinned: doc.pinned,
        status: None,
        valid_from: doc.recorded_at,
        expires_at: None,
        embedding: None,
        scope: Some(scope.clone()),
        expected_revision: None,
        create_only: false,
        append_sections: BTreeMap::new(),
        tags: doc.tags.clone(),
        derived_from: None,
        sensitivity: doc.sensitivity,
        audience: doc.audience.clone(),
    };
    let sensitivity = mem
        .sensitivity
        .unwrap_or_else(|| scope_sensitivity(vault, &scope));
    let title = mem.title.clone().unwrap_or_default();
    let tags: Vec<String> = mem
        .tags
        .iter()
        .map(|t| slugify(t))
        .filter(|t| t != "untitled")
        .collect();
    let pinned = if mem.label == NodeLabel::Standard {
        true
    } else {
        mem.pinned
            .unwrap_or_else(|| open.as_ref().map(|o| o.pinned).unwrap_or(false))
    };
    let status = mem.status.unwrap_or(MemoryStatus::Active);
    let expires = mem.expires_at.map(|t| t.to_rfc3339()).unwrap_or_default();
    let hash = belief_hash(
        &title,
        &mem.body,
        &BTreeMap::new(),
        &tags,
        pinned,
        "",
        &mem.body,
        sensitivity,
        &mem.audience,
        status,
        &expires,
    );
    let outcome = match &open {
        None => DocOutcome::Created,
        Some(open) if !open.content_hash.is_empty() && open.content_hash == hash => {
            DocOutcome::Skipped
        }
        Some(_) => DocOutcome::Updated,
    };
    if dry_run {
        return Ok(outcome);
    }
    if matches!(outcome, DocOutcome::Skipped) {
        if let Some(open) = &open {
            stamp_provenance(
                vault,
                label.as_str(),
                &open.storage_name,
                source,
                &doc.external_id,
            )?;
        }
        return Ok(outcome);
    }
    let written = write_memory_with(vault, &mem, redaction, true)?;
    stamp_provenance(
        vault,
        label.as_str(),
        &written.storage_name,
        source,
        &doc.external_id,
    )?;
    Ok(outcome)
}

fn stamp_provenance(
    vault: &Vault,
    label: &str,
    storage: &str,
    source: &str,
    external_id: &str,
) -> Result<()> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(storage));
    params.insert("source".into(), str_val(source));
    params.insert("externalKey".into(), str_val(external_id));
    let q = format!(
        "MATCH (n:{label} {{name: $name}}) \
         SET n.source = $source, n.externalKey = $externalKey \
         RETURN n.name"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    Ok(())
}
