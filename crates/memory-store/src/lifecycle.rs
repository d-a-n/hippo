//! Purge, feedback, neighbors, lint, and episode chunk rebuilds.

use crate::feed;
use crate::mutate::next_change_seq;
use crate::value::*;
use crate::Vault;
use memory_core::{
    cypher_node_label, parse_public_id, parse_transcript, public_id, slugify, Error, ExportedNote,
    Neighbor, NodeRef, Result,
};
use relate::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn purge(vault: &Vault, id: &str) -> Result<()> {
    let NodeRef::Node(parsed) = parse_public_id(id)
        .map_err(|_| Error::Validation("purge expects hippo://<scope>/<label>/<slug>".into()))?
    else {
        return Err(Error::Validation(
            "purge expects a note id, not a scope id".into(),
        ));
    };
    let label = cypher_node_label(&parsed.label)?.to_string();
    // Tombstone the open revision when the public id has no @rev, so replicas close
    // the live successor instead of a already-closed revision 1.
    let revision = match parsed.revision {
        Some(revision) => revision,
        None => open_revision(vault, &label, &parsed.scope, &parsed.slug)?.unwrap_or(1),
    };
    let target_id = public_id(&parsed.scope, &parsed.label, &parsed.slug, Some(revision));
    feed::import_notes(
        vault,
        &[ExportedNote {
            op: "delete".into(),
            cursor: 0,
            id: target_id,
            revision,
            scope: parsed.scope.clone(),
            label: label.clone(),
            slug: parsed.slug.clone(),
            title: None,
            body: String::new(),
            summary: None,
            sensitivity: None,
            audience: vec![],
            tags: vec![],
            pinned: false,
            source: None,
            external_id: None,
            project: None,
            recorded_at: None,
            closed_at: None,
            owner: None,
            default_sensitivity: None,
        }],
        false,
    )?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(&parsed.scope));
    params.insert("slug".into(), str_val(&parsed.slug));
    let q = if parsed.revision.is_some() {
        params.insert("revision".into(), int_val(revision as i64));
        format!(
            "MATCH (n:{label}) WHERE n.scope = $scope AND n.slug = $slug AND n.revision = $revision \
             DETACH DELETE n"
        )
    } else {
        // No @rev means remove every local revision of the slug.
        format!("MATCH (n:{label}) WHERE n.scope = $scope AND n.slug = $slug DETACH DELETE n")
    };
    conn.query_with_params(&q, params).map_err(map_err)?;
    Ok(())
}

fn open_revision(vault: &Vault, label: &str, scope: &str, slug: &str) -> Result<Option<u32>> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(scope));
    params.insert("slug".into(), str_val(slug));
    let q = format!(
        "MATCH (n:{label}) WHERE n.scope = $scope AND n.slug = $slug AND n.closedAt IS NULL \
         RETURN n.revision AS revision LIMIT 1"
    );
    let res = conn.query_with_params(&q, params).map_err(map_err)?;
    let Some(row) = res.rows.first() else {
        return Ok(None);
    };
    let map = row_map(&res.header.columns, row);
    Ok(Some(
        as_i64(map.get("revision").unwrap_or(&Value::Null)).unwrap_or(1) as u32,
    ))
}

pub fn feedback(vault: &Vault, id: &str, signal: &str) -> Result<()> {
    let NodeRef::Node(parsed) = parse_public_id(id)? else {
        return Err(Error::Validation("feedback expects a note id".into()));
    };
    let (field, review) = match signal {
        "useful" => ("feedbackUseful", false),
        "wrong" => ("feedbackWrong", true),
        "stale" => ("feedbackStale", true),
        other => {
            return Err(Error::Validation(format!(
                "signal must be useful, wrong, or stale, got {other}"
            )))
        }
    };
    let label = cypher_node_label(&parsed.label)?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(&parsed.scope));
    params.insert("slug".into(), str_val(&parsed.slug));
    let review_set = if review { ", n.needsReview = true" } else { "" };
    let q = format!(
        "MATCH (n:{label}) WHERE n.scope = $scope AND n.slug = $slug AND n.closedAt IS NULL \
         SET n.{field} = coalesce(n.{field}, 0) + 1 {review_set} \
         RETURN n.name AS name"
    );
    let res = conn.query_with_params(&q, params).map_err(map_err)?;
    if res.rows.is_empty() {
        return Err(Error::NotFound(id.into()));
    }
    Ok(())
}

pub fn neighbors(vault: &Vault, id: &str, depth: usize) -> Result<Vec<memory_core::Neighbor>> {
    let depth = depth.clamp(1, 3);
    let NodeRef::Node(parsed) = parse_public_id(id)? else {
        return Err(Error::Validation("neighbors expects a note id".into()));
    };
    let mut seen = BTreeSet::new();
    seen.insert(parsed.slug.clone());
    let start_label = cypher_node_label(&parsed.label)?.to_string();
    let mut frontier = vec![(parsed.scope.clone(), parsed.slug.clone(), start_label)];
    let mut out = Vec::new();
    for _ in 0..depth {
        let mut next = Vec::new();
        for (scope, slug, label) in frontier {
            for hop in one_hop(vault, &label, &scope, &slug)? {
                if !seen.insert(format!("{}:{}", hop.scope, hop.slug)) {
                    continue;
                }
                if let Ok(safe) = cypher_node_label(&hop.label) {
                    next.push((hop.scope.clone(), hop.slug.clone(), safe.to_string()));
                }
                out.push(hop);
            }
        }
        frontier = next;
    }
    Ok(out)
}

fn one_hop(vault: &Vault, label: &str, scope: &str, slug: &str) -> Result<Vec<Neighbor>> {
    let label = cypher_node_label(label)?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(scope));
    params.insert("slug".into(), str_val(slug));
    let q = format!(
        "MATCH (n:{label} {{scope: $scope, slug: $slug}})-[r]-(m) \
         WHERE m.closedAt IS NULL \
         RETURN type(r) AS rel, labels(m)[0] AS label, m.scope AS scope, m.slug AS slug, \
                m.title AS title, m.sensitivity AS sensitivity, m.audience AS audience"
    );
    let res = conn.query_with_params(&q, params).map_err(map_err)?;
    let mut hops = Vec::new();
    for row in &res.rows {
        let map = row_map(&res.header.columns, row);
        let scope = as_string(map.get("scope").unwrap_or(&Value::Null)).unwrap_or_default();
        let slug = as_string(map.get("slug").unwrap_or(&Value::Null)).unwrap_or_default();
        let label = as_string(map.get("label").unwrap_or(&Value::Null)).unwrap_or_default();
        if slug.is_empty() || label.is_empty() {
            continue;
        }
        let Ok(safe_label) = cypher_node_label(&label) else {
            continue;
        };
        let audience = match map.get("audience") {
            Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
            _ => Vec::new(),
        };
        hops.push(Neighbor {
            id: public_id(&scope, safe_label, &slug, None),
            rel: as_string(map.get("rel").unwrap_or(&Value::Null)).unwrap_or_default(),
            label: safe_label.to_string(),
            scope,
            slug,
            title: as_string(map.get("title").unwrap_or(&Value::Null)),
            sensitivity: as_string(map.get("sensitivity").unwrap_or(&Value::Null)),
            audience,
        });
    }
    Ok(hops)
}

pub fn lint(vault: &Vault, scope: &str) -> Result<Vec<String>> {
    let scope = memory_core::normalize_scope(scope)?;
    let mut notes = Vec::new();
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(&scope));
    let missing = conn
        .query_with_params(
            "MATCH (n) WHERE n.scope = $scope AND n.closedAt IS NULL \
             AND NOT n:Episode AND NOT n:Scope AND NOT n:Person AND NOT n:Project AND NOT n:Topic \
             AND NOT n:Chunk AND NOT n:Tombstone AND NOT n:Meta \
             AND NOT (n)-[:FROM_EPISODE]->() \
             RETURN labels(n)[0] AS label, n.slug AS slug",
            params.clone(),
        )
        .map_err(map_err)?;
    for row in &missing.rows {
        let map = row_map(&missing.header.columns, row);
        let label = as_string(map.get("label").unwrap_or(&Value::Null)).unwrap_or_default();
        let slug = as_string(map.get("slug").unwrap_or(&Value::Null)).unwrap_or_default();
        notes.push(format!("missing provenance: {label}/{slug}"));
    }
    let contradictions = conn
        .query_with_params(
            "MATCH (a)-[:CONTRADICTS]->(b) WHERE a.scope = $scope \
             RETURN a.slug AS a, b.slug AS b",
            params,
        )
        .map_err(map_err)?;
    for row in &contradictions.rows {
        let map = row_map(&contradictions.header.columns, row);
        let a = as_string(map.get("a").unwrap_or(&Value::Null)).unwrap_or_default();
        let b = as_string(map.get("b").unwrap_or(&Value::Null)).unwrap_or_default();
        notes.push(format!("contradiction: {a} contradicts {b}"));
    }
    Ok(notes)
}

/// Rebuild one Chunk note per episode segment. Chunk files are gitignored.
pub fn reindex_chunks(vault: &Vault) -> Result<usize> {
    let mut conn = vault.connect()?;
    let res = conn
        .query(
            "MATCH (e:Episode) WHERE e.closedAt IS NULL \
             RETURN e.name AS name, e.scope AS scope, e.slug AS slug, e.body AS body",
        )
        .map_err(map_err)?;
    let episodes: Vec<_> = res
        .rows
        .iter()
        .map(|row| row_map(&res.header.columns, row))
        .collect();
    drop(conn);
    let mut written = 0usize;
    for episode in episodes {
        let body = as_string(episode.get("body").unwrap_or(&Value::Null)).unwrap_or_default();
        let scope = as_string(episode.get("scope").unwrap_or(&Value::Null)).unwrap_or_default();
        let storage = as_string(episode.get("name").unwrap_or(&Value::Null)).unwrap_or_default();
        for segment in parse_transcript(&body) {
            let key = slugify(&segment.key);
            if key.is_empty() {
                continue;
            }
            let name = format!("{storage}__{key}");
            let seq = next_change_seq(vault)?;
            let mut conn = vault.connect()?;
            let mut params = BTreeMap::new();
            params.insert("name".into(), str_val(&name));
            params.insert("scope".into(), str_val(&scope));
            params.insert("slug".into(), str_val(&key));
            params.insert("body".into(), str_val(&segment.text));
            params.insert("episode".into(), str_val(&storage));
            params.insert("changeSeq".into(), int_val(seq));
            conn.query_with_params(
                "MERGE (n:Chunk {name: $name}) \
                 SET n.scope = $scope, n.slug = $slug, n.body = $body, n.episode = $episode, \
                     n.title = $slug, n.indexed = false, n.changeSeq = $changeSeq, n.changeOp = 'upsert', \
                     n.revision = 1 \
                 RETURN n.name",
                params,
            )
            .map_err(map_err)?;
            written += 1;
        }
    }
    ignore_chunks(&vault.path);
    Ok(written)
}

pub fn scope_extraction(vault: &Vault, scope: &str) -> Result<String> {
    Ok(feed::read_scope(vault, scope)?.extraction)
}

pub fn merge_people(vault: &Vault, from: &str, into: &str) -> Result<()> {
    let from = slugify(from);
    let into = slugify(into);
    if from.is_empty() || into.is_empty() || from == into {
        return Err(Error::Validation("merge needs two different people".into()));
    }
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("from".into(), str_val(&from));
    params.insert("into".into(), str_val(&into));
    let res = conn
        .query_with_params(
            "MATCH (a:Person {name: $from}) MATCH (b:Person {name: $into}) \
             SET a.mergedInto = $into, a.status = 'archived' \
             MERGE (a)-[:MERGED_INTO]->(b) \
             RETURN a.name",
            params,
        )
        .map_err(map_err)?;
    if res.rows.is_empty() {
        return Err(Error::NotFound(format!("person {from} or {into}")));
    }
    Ok(())
}

fn ignore_chunks(vault: &std::path::Path) {
    let path = vault.join(".gitignore");
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current.lines().any(|line| line.trim() == "Chunk/") {
        return;
    }
    let mut next = current;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str("Chunk/\n");
    let _ = std::fs::write(path, next);
}
