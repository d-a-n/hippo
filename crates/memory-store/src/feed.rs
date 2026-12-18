//! Change feed, export, import, and scope ownership.
//!
//! Every mutating write stamps `changeSeq` from the vault meta note. The feed
//! is that order. Import skips a note that already has the same id, revision,
//! and op. A delete stays on the feed as a Tombstone.

use crate::mutate::{self, next_change_seq};
use crate::value::*;
use crate::Vault;
use chrono::Utc;
use memory_core::{
    archived_key, cypher_node_label, note_visible, open_key, parse_public_id, public_id, scope_key,
    scope_matches, scope_public_id, slugify, ChangeRecord, Error, ExportedNote, ImportReport,
    NodeRef, Result, ScopeInfo, ScopeUpdate, Sensitivity,
};
use relate::Value;
use std::collections::BTreeMap;

const FEED_LIMIT: usize = 200;

pub fn claim_scope(vault: &Vault, scope: &str, replica: &str) -> Result<()> {
    mutate::ensure_scope(vault, scope)?;
    if replica.is_empty() {
        return Ok(());
    }
    let info = read_scope(vault, scope)?;
    match info.owner.as_deref() {
        Some(owner) if !owner.is_empty() && owner != replica => Err(Error::NotOwner(format!(
            "scope {scope} is owned by {owner}"
        ))),
        Some(owner) if !owner.is_empty() => Ok(()),
        _ => set_owner(vault, scope, replica),
    }
}

pub fn read_scope(vault: &Vault, scope: &str) -> Result<ScopeInfo> {
    let scope = memory_core::normalize_scope(scope)?;
    mutate::ensure_scope(vault, &scope)?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(scope_key(&scope)));
    let res = conn
        .query_with_params(
            "MATCH (s:Scope {name: $name}) \
             RETURN s.title AS title, s.body AS description, s.defaultSensitivity AS sensitivity, \
                    s.owner AS owner, s.extraction AS extraction \
             LIMIT 1",
            params,
        )
        .map_err(map_err)?;
    let row = res.rows.first();
    let map = row
        .map(|row| row_map(&res.header.columns, row))
        .unwrap_or_default();
    Ok(ScopeInfo {
        id: scope_public_id(&scope),
        scope,
        title: as_string(map.get("title").unwrap_or(&Value::Null)),
        description: as_string(map.get("description").unwrap_or(&Value::Null)),
        default_sensitivity: as_string(map.get("sensitivity").unwrap_or(&Value::Null))
            .as_deref()
            .and_then(Sensitivity::parse)
            .unwrap_or(Sensitivity::Internal),
        owner: as_string(map.get("owner").unwrap_or(&Value::Null)).filter(|s| !s.is_empty()),
        extraction: as_string(map.get("extraction").unwrap_or(&Value::Null))
            .filter(|s| matches!(s.as_str(), "server" | "client" | "none"))
            .unwrap_or_else(|| "server".into()),
    })
}

pub fn update_scope(vault: &Vault, update: &ScopeUpdate) -> Result<ScopeInfo> {
    let scope = memory_core::normalize_scope(&update.scope)?;
    let current = read_scope(vault, &scope)?;
    let title = update.title.clone().or(current.title);
    let description = update.description.clone().or(current.description);
    let sensitivity = update
        .default_sensitivity
        .unwrap_or(current.default_sensitivity);
    let owner = update.owner.clone().or(current.owner);
    let extraction = update
        .extraction
        .clone()
        .filter(|s| matches!(s.as_str(), "server" | "client" | "none"))
        .unwrap_or(current.extraction);
    let seq = next_change_seq(vault)?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(scope_key(&scope)));
    params.insert("path".into(), str_val(&scope));
    params.insert("title".into(), opt_str(title));
    params.insert("body".into(), opt_str(description));
    params.insert("sensitivity".into(), str_val(sensitivity.as_str()));
    params.insert("owner".into(), opt_str(owner));
    params.insert("extraction".into(), str_val(&extraction));
    params.insert("changeSeq".into(), int_val(seq));
    conn.query_with_params(
        "MATCH (s:Scope {name: $name}) \
         SET s.path = $path, s.slug = $path, s.scope = $path, s.title = $title, s.body = $body, \
             s.defaultSensitivity = $sensitivity, s.owner = $owner, s.extraction = $extraction, \
             s.changeSeq = $changeSeq, s.changeOp = 'upsert', s.revision = 1 \
         RETURN s.name",
        params,
    )
    .map_err(map_err)?;
    read_scope(vault, &scope)
}

fn set_owner(vault: &Vault, scope: &str, replica: &str) -> Result<()> {
    let seq = next_change_seq(vault)?;
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(scope_key(scope)));
    params.insert("path".into(), str_val(scope));
    params.insert("owner".into(), str_val(replica));
    params.insert("changeSeq".into(), int_val(seq));
    conn.query_with_params(
        "MATCH (s:Scope {name: $name}) \
         SET s.scope = $path, s.owner = $owner, s.changeSeq = $changeSeq, s.changeOp = 'upsert', \
             s.revision = coalesce(s.revision, 1) \
         RETURN s.name",
        params,
    )
    .map_err(map_err)?;
    Ok(())
}

pub fn changes(
    vault: &Vault,
    since: u64,
    scopes: &[String],
    limit: usize,
) -> Result<Vec<ChangeRecord>> {
    changes_filtered(vault, since, scopes, limit, None)
}

pub fn changes_filtered(
    vault: &Vault,
    since: u64,
    scopes: &[String],
    limit: usize,
    max_sensitivity: Option<Sensitivity>,
) -> Result<Vec<ChangeRecord>> {
    let limit = limit.clamp(1, 1000);
    let batch = (limit.saturating_mul(8)).clamp(200, 1000);
    let mut since = since;
    let mut out = Vec::new();
    loop {
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("since".into(), int_val(since as i64));
        params.insert("limit".into(), int_val(batch as i64));
        let res = conn
            .query_with_params(
                "MATCH (n) \
                 WHERE n.changeSeq > $since AND n.changeOp IS NOT NULL \
                 RETURN n.changeSeq AS cursor, n.changeOp AS op, n.scope AS scope, n.slug AS slug, \
                        n.revision AS revision, n.recordedAt AS at, n.closedAt AS closedAt, \
                        labels(n)[0] AS label, n.targetId AS targetId, \
                        n.sensitivity AS sensitivity, n.audience AS audience \
                 ORDER BY n.changeSeq \
                 LIMIT $limit",
                params,
            )
            .map_err(map_err)?;
        if res.rows.is_empty() {
            break;
        }
        let mut last_cursor = since;
        for row in &res.rows {
            let map = row_map(&res.header.columns, row);
            last_cursor = as_i64(map.get("cursor").unwrap_or(&Value::Null)).unwrap_or(0) as u64;
            let scope = as_string(map.get("scope").unwrap_or(&Value::Null)).unwrap_or_default();
            if !scope_allowed(scopes, &scope) {
                continue;
            }
            let label = as_string(map.get("label").unwrap_or(&Value::Null)).unwrap_or_default();
            if !feed_note_visible(&label, &map, max_sensitivity) {
                continue;
            }
            let slug = as_string(map.get("slug").unwrap_or(&Value::Null)).unwrap_or_default();
            let revision = as_i64(map.get("revision").unwrap_or(&Value::Null)).unwrap_or(1) as u32;
            let op =
                as_string(map.get("op").unwrap_or(&Value::Null)).unwrap_or_else(|| "upsert".into());
            let id = if label == "Tombstone" {
                as_string(map.get("targetId").unwrap_or(&Value::Null)).unwrap_or_default()
            } else if label == "Scope" {
                scope_public_id(&scope)
            } else {
                let revision = (op == "close").then_some(revision);
                public_id(&scope, &label, &slug, revision)
            };
            out.push(ChangeRecord {
                cursor: last_cursor,
                op,
                id,
                revision,
                scope,
                label,
                at: as_string(map.get("at").unwrap_or(&Value::Null))
                    .or_else(|| as_string(map.get("closedAt").unwrap_or(&Value::Null))),
            });
            if out.len() >= limit {
                return Ok(out);
            }
        }
        since = last_cursor;
        if res.rows.len() < batch {
            break;
        }
    }
    Ok(out)
}

fn feed_note_visible(
    label: &str,
    map: &BTreeMap<String, Value>,
    max_sensitivity: Option<Sensitivity>,
) -> bool {
    if matches!(label, "Tombstone" | "Scope" | "Meta") {
        return true;
    }
    let Some(max) = max_sensitivity else {
        return true;
    };
    let sensitivity = as_string(map.get("sensitivity").unwrap_or(&Value::Null))
        .as_deref()
        .and_then(Sensitivity::parse);
    let audience = match map.get("audience") {
        Some(Value::List(list)) => list.iter().filter_map(as_string).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    note_visible(sensitivity, &audience, Some(max), &[])
}

fn scope_allowed(scopes: &[String], scope: &str) -> bool {
    // Empty means "no filter" at the store layer. Callers that enforce tokens
    // must pass an explicit grant (`*` or concrete scopes) from constrain_scopes.
    if scopes.is_empty() || scopes.iter().any(|pat| pat == "*") {
        return true;
    }
    scopes
        .iter()
        .any(|pat| scope_matches(pat, scope) || pat == scope)
}

pub fn export_notes(
    vault: &Vault,
    since: u64,
    scopes: &[String],
    limit: usize,
) -> Result<Vec<ExportedNote>> {
    export_notes_filtered(vault, since, scopes, limit, None)
}

pub fn export_notes_filtered(
    vault: &Vault,
    since: u64,
    scopes: &[String],
    limit: usize,
    max_sensitivity: Option<Sensitivity>,
) -> Result<Vec<ExportedNote>> {
    let limit = if limit == 0 {
        FEED_LIMIT
    } else {
        limit.clamp(1, 1000)
    };
    let batch = (limit.saturating_mul(8)).clamp(200, 1000);
    let mut since = since;
    let mut notes = Vec::new();
    loop {
        let mut conn = vault.connect()?;
        let mut params = BTreeMap::new();
        params.insert("since".into(), int_val(since as i64));
        params.insert("limit".into(), int_val(batch as i64));
        let res = conn
            .query_with_params(
                "MATCH (n) \
                 WHERE n.changeSeq > $since AND n.changeOp IS NOT NULL \
                 RETURN n.changeSeq AS cursor, n.changeOp AS op, n.scope AS scope, n.slug AS slug, \
                        n.revision AS revision, labels(n)[0] AS label, n.title AS title, n.body AS body, \
                        n.summary AS summary, n.sensitivity AS sensitivity, n.audience AS audience, \
                        n.tags AS tags, n.pinned AS pinned, n.source AS source, n.externalKey AS externalId, \
                        n.recordedAt AS recordedAt, n.closedAt AS closedAt, n.owner AS owner, \
                        n.defaultSensitivity AS defaultSensitivity, n.targetId AS targetId \
                 ORDER BY n.changeSeq \
                 LIMIT $limit",
                params,
            )
            .map_err(map_err)?;
        if res.rows.is_empty() {
            break;
        }
        let mut last_cursor = since;
        for row in &res.rows {
            let map = row_map(&res.header.columns, row);
            last_cursor = as_i64(map.get("cursor").unwrap_or(&Value::Null)).unwrap_or(0) as u64;
            let scope = as_string(map.get("scope").unwrap_or(&Value::Null)).unwrap_or_default();
            if !scope_allowed(scopes, &scope) {
                continue;
            }
            let label = as_string(map.get("label").unwrap_or(&Value::Null)).unwrap_or_default();
            if !feed_note_visible(&label, &map, max_sensitivity) {
                continue;
            }
            let slug = as_string(map.get("slug").unwrap_or(&Value::Null)).unwrap_or_default();
            let revision = as_i64(map.get("revision").unwrap_or(&Value::Null)).unwrap_or(1) as u32;
            let op =
                as_string(map.get("op").unwrap_or(&Value::Null)).unwrap_or_else(|| "upsert".into());
            let id = if label == "Tombstone" {
                as_string(map.get("targetId").unwrap_or(&Value::Null)).unwrap_or_default()
            } else if label == "Scope" {
                scope_public_id(&scope)
            } else {
                let at = (op == "close").then_some(revision);
                public_id(&scope, &label, &slug, at)
            };
            notes.push(ExportedNote {
                op,
                cursor: last_cursor,
                id,
                revision,
                scope,
                label,
                slug,
                title: as_string(map.get("title").unwrap_or(&Value::Null)),
                body: as_string(map.get("body").unwrap_or(&Value::Null)).unwrap_or_default(),
                summary: as_string(map.get("summary").unwrap_or(&Value::Null)),
                sensitivity: as_string(map.get("sensitivity").unwrap_or(&Value::Null)),
                audience: string_list(map.get("audience")),
                tags: string_list(map.get("tags")),
                pinned: as_bool(map.get("pinned").unwrap_or(&Value::Null)).unwrap_or(false),
                source: as_string(map.get("source").unwrap_or(&Value::Null)),
                external_id: as_string(map.get("externalId").unwrap_or(&Value::Null)),
                project: None,
                recorded_at: as_string(map.get("recordedAt").unwrap_or(&Value::Null)),
                closed_at: as_string(map.get("closedAt").unwrap_or(&Value::Null)),
                owner: as_string(map.get("owner").unwrap_or(&Value::Null)),
                default_sensitivity: as_string(
                    map.get("defaultSensitivity").unwrap_or(&Value::Null),
                ),
            });
            if notes.len() >= limit {
                return Ok(notes);
            }
        }
        since = last_cursor;
        if res.rows.len() < batch {
            break;
        }
    }
    Ok(notes)
}

pub fn import_notes(vault: &Vault, notes: &[ExportedNote], dry_run: bool) -> Result<ImportReport> {
    let mut report = ImportReport::default();
    for note in notes {
        apply_one(vault, note, dry_run, &mut report)?;
    }
    Ok(report)
}

fn apply_one(
    vault: &Vault,
    note: &ExportedNote,
    dry_run: bool,
    report: &mut ImportReport,
) -> Result<()> {
    match note.label.as_str() {
        "Scope" => apply_scope(vault, note, dry_run, report),
        "Tombstone" => apply_delete(vault, note, dry_run, report),
        "Decision" | "Architecture" | "Gotcha" | "Standard" | "Fact" | "Episode" | "Concept" => {
            if note.op == "delete" {
                apply_delete(vault, note, dry_run, report)
            } else if note.op == "close" {
                apply_close(vault, note, dry_run, report)
            } else {
                apply_upsert(vault, note, dry_run, report)
            }
        }
        other => Err(Error::Validation(format!(
            "import label `{other}` is not supported"
        ))),
    }
}

fn apply_scope(
    vault: &Vault,
    note: &ExportedNote,
    dry_run: bool,
    report: &mut ImportReport,
) -> Result<()> {
    let scope = if note.scope.is_empty() {
        note.slug.clone()
    } else {
        note.scope.clone()
    };
    let current = read_scope(vault, &scope)?;
    let same = current.owner == note.owner
        && current.title == note.title
        && current.description.as_deref().unwrap_or("") == note.body
        && note
            .default_sensitivity
            .as_deref()
            .and_then(Sensitivity::parse)
            .map(|s| s == current.default_sensitivity)
            .unwrap_or(true);
    if same {
        report.skipped += 1;
        return Ok(());
    }
    if dry_run {
        report.created += 1;
        return Ok(());
    }
    update_scope(
        vault,
        &ScopeUpdate {
            scope,
            title: note.title.clone(),
            description: Some(note.body.clone()),
            default_sensitivity: note
                .default_sensitivity
                .as_deref()
                .and_then(Sensitivity::parse),
            owner: note.owner.clone(),
            extraction: None,
        },
    )?;
    report.created += 1;
    Ok(())
}

fn apply_upsert(
    vault: &Vault,
    note: &ExportedNote,
    dry_run: bool,
    report: &mut ImportReport,
) -> Result<()> {
    let scope = memory_core::normalize_scope(&note.scope)?;
    let slug = if note.slug.is_empty() {
        slugify(&note.id)
    } else {
        note.slug.clone()
    };
    if find_revision(vault, &note.label, &scope, &slug, note.revision)?.is_some() {
        report.skipped += 1;
        return Ok(());
    }
    if dry_run {
        report.created += 1;
        return Ok(());
    }
    mutate::ensure_scope(vault, &scope)?;
    let storage = open_key(&scope, &slug);
    let seq = next_change_seq(vault)?;
    let now = note
        .recorded_at
        .clone()
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(&storage));
    params.insert("slug".into(), str_val(&slug));
    params.insert("scope".into(), str_val(&scope));
    params.insert("title".into(), opt_str(note.title.clone()));
    params.insert("body".into(), str_val(&note.body));
    params.insert("summary".into(), opt_str(note.summary.clone()));
    params.insert("revision".into(), int_val(note.revision as i64));
    params.insert(
        "sensitivity".into(),
        str_val(note.sensitivity.as_deref().unwrap_or("internal")),
    );
    params.insert("audience".into(), list_str(&note.audience));
    params.insert("tags".into(), list_str(&note.tags));
    params.insert("pinned".into(), bool_val(note.pinned));
    params.insert("source".into(), opt_str(note.source.clone()));
    params.insert("externalKey".into(), opt_str(note.external_id.clone()));
    params.insert(
        "externalId".into(),
        opt_str(note.external_id.as_ref().map(|id| format!("{scope}::{id}"))),
    );
    params.insert("recordedAt".into(), str_val(&now));
    params.insert("changeSeq".into(), int_val(seq));
    let label = &note.label;
    let q = format!(
        "MERGE (n:{label} {{name: $name}}) \
         SET n.slug = $slug, n.scope = $scope, n.title = $title, n.body = $body, n.summary = $summary, \
             n.revision = $revision, n.sensitivity = $sensitivity, n.audience = $audience, \
             n.tags = $tags, n.pinned = $pinned, n.source = $source, n.externalKey = $externalKey, \
             n.externalId = $externalId, n.idempotencyKey = coalesce($externalId, $name), n.recordedAt = $recordedAt, n.validFrom = $recordedAt, \
             n.status = 'active', n.changeSeq = $changeSeq, n.changeOp = 'upsert', n.closedAt = null \
         RETURN n.name"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    report.created += 1;
    Ok(())
}

fn apply_close(
    vault: &Vault,
    note: &ExportedNote,
    dry_run: bool,
    report: &mut ImportReport,
) -> Result<()> {
    let scope = memory_core::normalize_scope(&note.scope)?;
    let slug = note.slug.clone();
    if let Some(closed) = find_revision(vault, &note.label, &scope, &slug, note.revision)? {
        if closed {
            report.skipped += 1;
            return Ok(());
        }
    }
    if dry_run {
        report.closed += 1;
        return Ok(());
    }
    mutate::ensure_scope(vault, &scope)?;
    let archived = archived_key(&scope, &slug, note.revision);
    let open = open_key(&scope, &slug);
    let seq = next_change_seq(vault)?;
    let now = note
        .closed_at
        .clone()
        .or_else(|| note.recorded_at.clone())
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("open".into(), str_val(&open));
    params.insert("archived".into(), str_val(&archived));
    params.insert("slug".into(), str_val(&slug));
    params.insert("scope".into(), str_val(&scope));
    params.insert("title".into(), opt_str(note.title.clone()));
    params.insert("body".into(), str_val(&note.body));
    params.insert("revision".into(), int_val(note.revision as i64));
    params.insert("now".into(), str_val(&now));
    params.insert("changeSeq".into(), int_val(seq));
    let label = &note.label;
    let q = format!(
        "MERGE (n:{label} {{name: $open}}) \
         SET n.name = $archived, n.slug = $slug, n.scope = $scope, n.title = $title, n.body = $body, \
             n.revision = $revision, n.closedAt = $now, n.validTo = $now, n.status = 'superseded', \
             n.changeSeq = $changeSeq, n.changeOp = 'close' \
         RETURN n.name"
    );
    conn.query_with_params(&q, params).map_err(map_err)?;
    report.closed += 1;
    Ok(())
}

fn apply_delete(
    vault: &Vault,
    note: &ExportedNote,
    dry_run: bool,
    report: &mut ImportReport,
) -> Result<()> {
    let id = if note.id.is_empty() {
        public_id(&note.scope, &note.label, &note.slug, Some(note.revision))
    } else {
        note.id.clone()
    };
    if tombstone_exists(vault, &id, note.revision)? {
        report.skipped += 1;
        return Ok(());
    }
    if dry_run {
        report.deleted += 1;
        return Ok(());
    }
    let scope = if note.scope.is_empty() {
        "default".into()
    } else {
        memory_core::normalize_scope(&note.scope)?
    };
    let seq = next_change_seq(vault)?;
    let name = format!(
        "tombstone__{}__{}",
        scope_key(&scope),
        slugify(&format!("{}-r{}", id, note.revision))
    );
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("name".into(), str_val(&name));
    params.insert("scope".into(), str_val(&scope));
    params.insert("slug".into(), str_val(&note.slug));
    params.insert("target".into(), str_val(&id));
    params.insert("revision".into(), int_val(note.revision as i64));
    params.insert("changeSeq".into(), int_val(seq));
    params.insert("now".into(), str_val(Utc::now().to_rfc3339()));
    conn.query_with_params(
        "MERGE (n:Tombstone {name: $name}) \
         SET n.scope = $scope, n.slug = $slug, n.targetId = $target, n.revision = $revision, \
             n.body = '', n.changeSeq = $changeSeq, n.changeOp = 'delete', n.recordedAt = $now \
         RETURN n.name",
        params,
    )
    .map_err(map_err)?;
    // Feed tombstones are labeled Tombstone; close the target note named in targetId.
    let close_label = if note.label != "Tombstone" {
        Some(note.label.clone())
    } else {
        match parse_public_id(&id) {
            Ok(NodeRef::Node(parsed)) => cypher_node_label(&parsed.label).ok().map(str::to_string),
            _ => None,
        }
    };
    if let Some(label) = close_label {
        if !note.slug.is_empty() {
            let _ignored = apply_close(
                vault,
                &ExportedNote {
                    op: "close".into(),
                    body: String::new(),
                    label,
                    ..note.clone()
                },
                false,
                &mut ImportReport::default(),
            );
        }
    }
    report.deleted += 1;
    Ok(())
}

fn find_revision(
    vault: &Vault,
    label: &str,
    scope: &str,
    slug: &str,
    revision: u32,
) -> Result<Option<bool>> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("scope".into(), str_val(scope));
    params.insert("slug".into(), str_val(slug));
    params.insert("revision".into(), int_val(revision as i64));
    let q = format!(
        "MATCH (n:{label}) \
         WHERE n.scope = $scope AND n.slug = $slug AND n.revision = $revision \
         RETURN n.closedAt AS closedAt LIMIT 1"
    );
    let res = conn.query_with_params(&q, params).map_err(map_err)?;
    let Some(row) = res.rows.first() else {
        return Ok(None);
    };
    let map = row_map(&res.header.columns, row);
    let closed =
        as_string(map.get("closedAt").unwrap_or(&Value::Null)).is_some_and(|s| !s.is_empty());
    Ok(Some(closed))
}

fn tombstone_exists(vault: &Vault, id: &str, revision: u32) -> Result<bool> {
    let mut conn = vault.connect()?;
    let mut params = BTreeMap::new();
    params.insert("target".into(), str_val(id));
    params.insert("revision".into(), int_val(revision as i64));
    let res = conn
        .query_with_params(
            "MATCH (n:Tombstone {targetId: $target}) \
             WHERE n.revision = $revision \
             RETURN n.name AS name LIMIT 1",
            params,
        )
        .map_err(map_err)?;
    Ok(!res.rows.is_empty())
}

pub fn replica_cursor(vault: &Vault, source: &str) -> Result<u64> {
    let mut conn = vault.connect()?;
    let res = conn
        .query("MATCH (m:Meta {name: 'vault'}) RETURN m.cursors AS cursors LIMIT 1")
        .map_err(map_err)?;
    let raw = res
        .rows
        .first()
        .and_then(|row| as_string(&row[0]))
        .unwrap_or_default();
    if raw.is_empty() {
        return Ok(0);
    }
    let map: BTreeMap<String, u64> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(map.get(source).copied().unwrap_or(0))
}

pub fn set_replica_cursor(vault: &Vault, source: &str, cursor: u64) -> Result<()> {
    let mut conn = vault.connect()?;
    let res = conn
        .query(
            "MERGE (m:Meta {name: 'vault'}) ON CREATE SET m.body = '' RETURN m.cursors AS cursors",
        )
        .map_err(map_err)?;
    let raw = res
        .rows
        .first()
        .and_then(|row| as_string(&row[0]))
        .unwrap_or_default();
    let mut map: BTreeMap<String, u64> = if raw.is_empty() {
        BTreeMap::new()
    } else {
        serde_json::from_str(&raw).unwrap_or_default()
    };
    map.insert(source.to_string(), cursor);
    let mut params = BTreeMap::new();
    params.insert("cursors".into(), str_val(serde_json::to_string(&map)?));
    conn.query_with_params(
        "MATCH (m:Meta {name: 'vault'}) SET m.cursors = $cursors RETURN m.name",
        params,
    )
    .map_err(map_err)?;
    Ok(())
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::List(list)) => list.iter().filter_map(as_string).collect(),
        _ => Vec::new(),
    }
}
