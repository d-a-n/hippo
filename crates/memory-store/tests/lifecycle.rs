//! Purge, feedback, neighbors, expiry, and chunk rebuilds.

use chrono::{Duration, Utc};
use memory_core::{
    public_id, Config, EpisodeInput, EpisodeSource, MemoryStatus, MemoryWrite, NodeLabel,
    RecallQuery, RetrievalConfig, ScopeUpdate, SegmentInput, Sensitivity, VaultConfig,
};
use memory_store::{init_vault, MemoryRepository, Vault};
use std::collections::BTreeMap;

fn open_vault(dir: &std::path::Path) -> Vault {
    init_vault(dir).unwrap();
    Vault::open(&cfg(dir)).unwrap()
}

fn cfg(dir: &std::path::Path) -> Config {
    Config {
        vault: VaultConfig {
            path: dir.to_path_buf(),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn decision(name: &str, body: &str) -> MemoryWrite {
    MemoryWrite {
        label: NodeLabel::Decision,
        name: name.into(),
        title: Some(name.into()),
        body: body.into(),
        sections: BTreeMap::new(),
        properties: BTreeMap::new(),
        project: None,
        topics: vec![],
        decided_by: vec![],
        from_episode: None,
        supersedes: None,
        supersede_reason: None,
        slot: None,
        pinned: false,
        status: None,
        valid_from: None,
        expires_at: None,
        embedding: None,
        scope: Some("default".into()),
        expected_revision: None,
        create_only: false,
        append_sections: BTreeMap::new(),
        tags: vec![],
        derived_from: None,
        sensitivity: Some(Sensitivity::Internal),
        audience: vec![],
    }
}

fn hits(vault: &Vault, query: &str) -> Vec<String> {
    MemoryRepository::recall(
        vault,
        &RecallQuery {
            query: query.into(),
            labels: vec![NodeLabel::Decision],
            project: None,
            k: 10,
            include_superseded: false,
            as_of: None,
            as_of_recorded: None,
            answer: false,
            scopes: vec!["default".into()],
            sources: vec![],
            tags: vec![],
            since: None,
            until: None,
            for_audience: vec![],
            max_sensitivity: None,
        },
        None,
        &RetrievalConfig::default(),
    )
    .unwrap()
    .hits
    .into_iter()
    .map(|hit| hit.name)
    .collect()
}

#[test]
fn archived_and_expired_notes_leave_recall() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let mut archived = decision("keep-window", "the keep window stays open");
    archived.status = Some(MemoryStatus::Archived);
    MemoryRepository::write_memory(&vault, &archived).unwrap();
    let mut expired = decision("old-window", "the old window has expired");
    expired.expires_at = Some(Utc::now() - Duration::hours(1));
    MemoryRepository::write_memory(&vault, &expired).unwrap();
    MemoryRepository::write_memory(
        &vault,
        &decision("live-window", "the live window is current"),
    )
    .unwrap();

    let names = hits(&vault, "window");
    assert!(names.iter().any(|name| name == "live-window"), "{names:?}");
    assert!(!names.iter().any(|name| name == "keep-window"), "{names:?}");
    assert!(!names.iter().any(|name| name == "old-window"), "{names:?}");
}

#[test]
fn feedback_neighbors_and_purge() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    MemoryRepository::write_memory(
        &vault,
        &decision("alpha-choice", "alpha choice for the queue"),
    )
    .unwrap();
    MemoryRepository::write_memory(
        &vault,
        &decision("beta-choice", "beta choice for the queue"),
    )
    .unwrap();
    let alpha = public_id("default", "Decision", "alpha-choice", None);
    let beta = public_id("default", "Decision", "beta-choice", None);
    MemoryRepository::link_nodes(&vault, &alpha, &beta, "RELATES_TO", &[], None).unwrap();
    MemoryRepository::feedback(&vault, &alpha, "wrong").unwrap();
    let hops = MemoryRepository::neighbors(&vault, &alpha, 1).unwrap();
    assert!(hops.iter().any(|hop| hop.slug == "beta-choice"), "{hops:?}");

    MemoryRepository::purge(&vault, &alpha).unwrap();
    let names = hits(&vault, "choice");
    assert!(
        !names.iter().any(|name| name == "alpha-choice"),
        "{names:?}"
    );
    let feed = MemoryRepository::changes(&vault, 0, &[], 50).unwrap();
    assert!(feed.iter().any(|change| change.op == "delete"), "{feed:?}");
}

#[test]
fn purge_without_revision_tombstones_the_open_revision() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    MemoryRepository::write_memory(&vault, &decision("retry-policy", "alpha retry policy"))
        .unwrap();
    let mut revised = decision("retry-policy", "beta retry policy");
    revised.body = "beta retry policy after a revision".into();
    let recorded = MemoryRepository::write_memory(&vault, &revised).unwrap();
    assert!(recorded.revision >= 2, "{recorded:?}");

    let other = tempfile::tempdir().unwrap();
    let follower = open_vault(other.path());
    let snapshot = MemoryRepository::export_notes(&vault, 0, &[], 200).unwrap();
    MemoryRepository::import_notes(&follower, &snapshot, false).unwrap();
    assert!(
        hits(&follower, "retry")
            .iter()
            .any(|name| name == "retry-policy"),
        "follower missing open note before purge"
    );
    let cursor = snapshot.last().map(|note| note.cursor).unwrap_or(0);

    let open_id = public_id("default", "Decision", "retry-policy", None);
    MemoryRepository::purge(&vault, &open_id).unwrap();

    let feed = MemoryRepository::changes(&vault, cursor, &[], 50).unwrap();
    let tombstone = feed
        .iter()
        .find(|change| change.op == "delete")
        .expect("delete on feed");
    assert_eq!(tombstone.revision, recorded.revision, "{tombstone:?}");

    let deletes = MemoryRepository::export_notes(&vault, cursor, &[], 50).unwrap();
    MemoryRepository::import_notes(&follower, &deletes, false).unwrap();
    let found = hits(&follower, "retry");
    assert!(
        !found.iter().any(|name| name == "retry-policy"),
        "open successor survived on replica: {found:?}"
    );
}

#[test]
fn reindex_builds_a_chunk_per_segment() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    MemoryRepository::ingest_episode(
        &vault,
        &EpisodeInput {
            idempotency_key: "sess-1".into(),
            source: EpisodeSource::CodingAgent,
            body: String::new(),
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
            scope: Some("default".into()),
            source_ref: None,
            segments: vec![SegmentInput {
                segment_key: "user-1".into(),
                at: None,
                author: Some("user".into()),
                text: "remember the blue deploy window".into(),
                op: Default::default(),
                sensitivity: None,
                audience: vec![],
            }],
            mode: Default::default(),
            sensitivity: None,
            audience: vec![],
        },
    )
    .unwrap();
    let chunks = MemoryRepository::reindex_chunks(&vault).unwrap();
    assert_eq!(chunks, 1);
    let ignore = std::fs::read_to_string(dir.path().join(".gitignore")).unwrap();
    assert!(ignore.contains("Chunk/"));
}

#[test]
fn scope_extraction_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let info = MemoryRepository::update_scope(
        &vault,
        &ScopeUpdate {
            scope: "slack/acme".into(),
            title: None,
            description: None,
            default_sensitivity: None,
            owner: None,
            extraction: Some("client".into()),
        },
    )
    .unwrap();
    assert_eq!(info.extraction, "client");
    assert_eq!(
        MemoryRepository::scope_extraction(&vault, "slack/acme").unwrap(),
        "client"
    );
}
