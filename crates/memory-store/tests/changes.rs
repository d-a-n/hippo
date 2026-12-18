//! Change feed, import idempotency, scope ownership, and document batch import.

use memory_core::{
    Config, EpisodeInput, EpisodeSource, Error, ExportedNote, ImportDocument, MemoryWrite,
    NodeLabel, RecallQuery, RedactionConfig, RetrievalConfig, ScopeUpdate, Sensitivity,
    VaultConfig,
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

fn decision(name: &str, body: &str, scope: &str) -> MemoryWrite {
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
        scope: Some(scope.into()),
        expected_revision: None,
        create_only: false,
        append_sections: BTreeMap::new(),
        tags: vec![],
        derived_from: None,
        sensitivity: None,
        audience: vec![],
    }
}

fn bodies(vault: &Vault, query: &str, label: NodeLabel) -> Vec<String> {
    let response = MemoryRepository::recall(
        vault,
        &RecallQuery {
            query: query.into(),
            labels: vec![label],
            project: None,
            k: 10,
            include_superseded: false,
            as_of: None,
            as_of_recorded: None,
            answer: false,
            scopes: vec![],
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
    .unwrap();
    response
        .hits
        .into_iter()
        .map(|hit| hit.body.unwrap_or_default())
        .collect()
}

#[test]
fn writes_land_on_the_feed_and_import_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    MemoryRepository::write_memory(
        &vault,
        &decision("retry-policy", "alpha retry policy", "slack/acme"),
    )
    .unwrap();
    MemoryRepository::write_memory(
        &vault,
        &decision("deploy-window", "friday deploy window", "slack/acme"),
    )
    .unwrap();

    let feed = MemoryRepository::changes(&vault, 0, &["slack/*".into()], 50).unwrap();
    assert!(feed.len() >= 2, "{feed:?}");
    assert!(feed.windows(2).all(|pair| pair[0].cursor < pair[1].cursor));

    let notes = MemoryRepository::export_notes(&vault, 0, &["slack/*".into()], 50).unwrap();
    assert!(notes.iter().any(|note| note.body.contains("alpha retry")));

    let other = tempfile::tempdir().unwrap();
    let follower = open_vault(other.path());
    let first = MemoryRepository::import_notes(&follower, &notes, false).unwrap();
    assert!(first.created >= 2, "{first:?}");
    let second = MemoryRepository::import_notes(&follower, &notes, false).unwrap();
    assert_eq!(second.created, 0);
    assert!(second.skipped >= 2, "{second:?}");
    let found = bodies(&follower, "retry policy", NodeLabel::Decision);
    assert!(
        found.iter().any(|body| body.contains("alpha retry")),
        "{found:?}"
    );
}

#[test]
fn a_foreign_replica_cannot_write_an_owned_scope() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    MemoryRepository::update_scope(
        &vault,
        &ScopeUpdate {
            scope: "slack/acme".into(),
            title: Some("Acme".into()),
            description: None,
            default_sensitivity: Some(Sensitivity::Internal),
            owner: Some("cluster".into()),
            extraction: None,
        },
    )
    .unwrap();
    let err = MemoryRepository::claim_scope(&vault, "slack/acme", "laptop").unwrap_err();
    assert!(matches!(err, Error::NotOwner(_)), "{err}");
    MemoryRepository::claim_scope(&vault, "slack/acme", "cluster").unwrap();
}

#[test]
fn deletes_stay_on_the_feed_as_tombstones() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let note = ExportedNote {
        op: "delete".into(),
        cursor: 1,
        id: "hippo://slack/acme/decision/old-policy".into(),
        revision: 1,
        scope: "slack/acme".into(),
        label: "Decision".into(),
        slug: "old-policy".into(),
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
    };
    let report =
        MemoryRepository::import_notes(&vault, std::slice::from_ref(&note), false).unwrap();
    assert_eq!(report.deleted, 1);
    let again = MemoryRepository::import_notes(&vault, &[note], false).unwrap();
    assert_eq!(again.deleted, 0);
    assert!(again.skipped >= 1);
    let feed = MemoryRepository::changes(&vault, 0, &[], 50).unwrap();
    assert!(feed.iter().any(|change| change.op == "delete"), "{feed:?}");
}

#[test]
fn a_document_batch_upserts_and_revises() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let documents = vec![
        ImportDocument {
            scope: "slack/acme".into(),
            label: "Episode".into(),
            external_id: "threads/standup".into(),
            title: None,
            body: "last reply mentions the deploy window".into(),
            summary: None,
            tags: vec![],
            sensitivity: None,
            audience: vec![],
            pinned: false,
            recorded_at: None,
            segments: vec![],
        },
        ImportDocument {
            scope: "slack/acme".into(),
            label: "Decision".into(),
            external_id: "retry-policy".into(),
            title: Some("Retry policy".into()),
            body: "alpha retry policy from another vault".into(),
            summary: None,
            tags: vec![],
            sensitivity: None,
            audience: vec![],
            pinned: false,
            recorded_at: None,
            segments: vec![],
        },
    ];
    let first = MemoryRepository::import_documents(
        &vault,
        "foreign",
        &documents,
        false,
        &RedactionConfig::default(),
        "",
    )
    .unwrap();
    assert_eq!(first.created, 2, "{first:?}");
    assert_eq!(first.updated, 0);
    assert_eq!(first.skipped, 0);

    let second = MemoryRepository::import_documents(
        &vault,
        "foreign",
        &documents,
        false,
        &RedactionConfig::default(),
        "",
    )
    .unwrap();
    assert_eq!(second.created, 0, "{second:?}");
    assert_eq!(second.updated, 0, "{second:?}");
    assert_eq!(second.skipped, 2, "{second:?}");

    let mut changed = documents[1].clone();
    changed.body = "beta retry policy after a revision".into();
    let third = MemoryRepository::import_documents(
        &vault,
        "foreign",
        &[documents[0].clone(), changed],
        false,
        &RedactionConfig::default(),
        "",
    )
    .unwrap();
    assert_eq!(third.created, 0, "{third:?}");
    assert_eq!(third.updated, 1, "{third:?}");
    assert_eq!(third.skipped, 1, "{third:?}");

    let episode =
        MemoryRepository::read_episode(&vault, None, Some("slack/acme"), Some("threads/standup"))
            .unwrap();
    assert!(episode.body.contains("deploy window"));
    let decisions = bodies(&vault, "retry policy", NodeLabel::Decision);
    assert!(
        decisions.iter().any(|body| body.contains("beta retry")),
        "{decisions:?}"
    );
}

#[test]
fn an_unchanged_episode_does_not_take_a_new_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let episode = EpisodeInput {
        idempotency_key: "thread-1".into(),
        source: EpisodeSource::Slack,
        body: "one standup note".into(),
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
        external_id: Some("thread-1".into()),
        scope: Some("slack/acme".into()),
        source_ref: None,
        segments: vec![],
        mode: Default::default(),
        sensitivity: None,
        audience: vec![],
    };
    MemoryRepository::ingest_episode(&vault, &episode).unwrap();
    let before = MemoryRepository::changes(&vault, 0, &[], 50).unwrap();
    let last = before.last().map(|change| change.cursor).unwrap_or(0);
    MemoryRepository::ingest_episode(&vault, &episode).unwrap();
    let after = MemoryRepository::changes(&vault, last, &[], 50).unwrap();
    assert!(after.is_empty(), "{after:?}");
}

#[test]
fn scoped_feed_pages_past_foreign_changes() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    for i in 0..5 {
        MemoryRepository::write_memory(
            &vault,
            &decision(
                &format!("foreign-{i}"),
                &format!("foreign body {i}"),
                "other/team",
            ),
        )
        .unwrap();
    }
    MemoryRepository::write_memory(
        &vault,
        &decision("local-choice", "keep this local note", "slack/acme"),
    )
    .unwrap();

    let page = MemoryRepository::changes(&vault, 0, &["slack/*".into()], 2).unwrap();
    assert!(
        page.iter().all(|change| change.scope.starts_with("slack/")),
        "{page:?}"
    );
    assert!(
        page.iter().any(|change| change.id.contains("local-choice")),
        "{page:?}"
    );

    let export = MemoryRepository::export_notes(&vault, 0, &["slack/*".into()], 2).unwrap();
    assert!(
        export
            .iter()
            .any(|note| note.body.contains("keep this local")),
        "{export:?}"
    );
    assert!(
        export.iter().all(|note| note.scope.starts_with("slack/")),
        "{export:?}"
    );
}

#[test]
fn document_dry_run_does_not_claim_scope() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let documents = vec![ImportDocument {
        scope: "slack/acme".into(),
        label: "Decision".into(),
        external_id: "dry-policy".into(),
        title: Some("Dry policy".into()),
        body: "would write on a real import".into(),
        summary: None,
        tags: vec![],
        sensitivity: None,
        audience: vec![],
        pinned: false,
        recorded_at: None,
        segments: vec![],
    }];
    let report = MemoryRepository::import_documents(
        &vault,
        "foreign",
        &documents,
        true,
        &RedactionConfig::default(),
        "laptop",
    )
    .unwrap();
    assert_eq!(report.created, 1, "{report:?}");
    let scope = MemoryRepository::read_scope(&vault, "slack/acme").unwrap();
    assert!(
        scope.owner.as_deref().unwrap_or("").is_empty(),
        "dry_run claimed owner {:?}",
        scope.owner
    );
    MemoryRepository::claim_scope(&vault, "slack/acme", "cluster").unwrap();
    let owned = MemoryRepository::read_scope(&vault, "slack/acme").unwrap();
    assert_eq!(owned.owner.as_deref(), Some("cluster"));
}
