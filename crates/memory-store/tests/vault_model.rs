//! Scope keys, episode segments, and belief revisions.

use chrono::{DateTime, TimeZone, Utc};
use memory_core::{
    Config, DerivedFrom, EpisodeInput, EpisodeMode, EpisodeSource, Error, MemoryWrite, NodeLabel,
    RecallQuery, RetrievalConfig, SegmentInput, SegmentOp, Sensitivity, VaultConfig,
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

fn at(y: i32, m: u32, d: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
}

fn decision(name: &str, body: &str, scope: &str, when: DateTime<Utc>) -> MemoryWrite {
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
        valid_from: Some(when),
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

fn recall(
    vault: &Vault,
    query: &str,
    scope: Option<&str>,
    as_of: Option<DateTime<Utc>>,
) -> Vec<String> {
    let response = MemoryRepository::recall(
        vault,
        &RecallQuery {
            query: query.into(),
            labels: vec![NodeLabel::Decision],
            project: None,
            k: 10,
            include_superseded: false,
            as_of,
            as_of_recorded: None,
            answer: false,
            scopes: scope.map(|s| vec![s.into()]).unwrap_or_default(),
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
        .map(|h| h.body.unwrap_or_default())
        .collect()
}

#[test]
fn two_scopes_can_share_a_slug() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let when = at(2024, 1, 1);
    let mut alpha = decision("retry-policy", "alpha retry policy", "default/a", when);
    alpha.tags = vec!["ops".into()];
    let beta = decision("retry-policy", "beta retry policy", "default/b", when);
    let a = MemoryRepository::write_memory(&vault, &alpha).unwrap();
    let b = MemoryRepository::write_memory(&vault, &beta).unwrap();
    assert_eq!(a.name, "retry-policy");
    assert_eq!(b.name, "retry-policy");
    assert_ne!(a.id, b.id);
    assert_eq!(a.id, "hippo://default/a/decision/retry-policy");
    assert_ne!(a.storage_name, b.storage_name);

    let hits = recall(&vault, "retry policy", Some("default/a"), None);
    assert_eq!(hits, vec!["alpha retry policy".to_string()]);
}

#[test]
fn appending_the_same_segments_twice_keeps_three() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let segments: Vec<SegmentInput> = ["one", "two", "three"]
        .into_iter()
        .enumerate()
        .map(|(i, text)| SegmentInput {
            segment_key: format!("k{i}"),
            at: None,
            author: None,
            text: text.into(),
            op: SegmentOp::Append,
            sensitivity: None,
            audience: vec![],
        })
        .collect();
    let episode = |segments: Vec<SegmentInput>| EpisodeInput {
        idempotency_key: String::new(),
        source: EpisodeSource::Slack,
        body: String::new(),
        summary: None,
        agent: None,
        channel: Some("C1".into()),
        thread_ts: None,
        permalink: None,
        author: None,
        project: None,
        mentions: vec![],
        topics: vec![],
        started_at: Some(at(2024, 6, 1)),
        ended_at: None,
        extract_now: false,
        external_id: Some("thread-1".into()),
        scope: Some("slack/acme".into()),
        source_ref: None,
        segments,
        mode: EpisodeMode::Append,
        sensitivity: None,
        audience: vec![],
    };
    let first = MemoryRepository::ingest_episode(&vault, &episode(segments.clone())).unwrap();
    assert_eq!(first.segments_added, 3);
    let second = MemoryRepository::ingest_episode(&vault, &episode(segments)).unwrap();
    assert_eq!(second.segments_added, 0);
    assert_eq!(second.segments_skipped, 3);
    let stored =
        MemoryRepository::read_episode(&vault, None, Some("slack/acme"), Some("thread-1")).unwrap();
    assert_eq!(stored.segments.len(), 3);
    assert_eq!(stored.segments[2].text, "three");

    let found = MemoryRepository::recall(
        &vault,
        &RecallQuery {
            query: "three".into(),
            labels: vec![NodeLabel::Episode],
            project: None,
            k: 5,
            include_superseded: false,
            as_of: None,
            as_of_recorded: None,
            answer: false,
            scopes: vec!["slack/*".into()],
            sources: vec!["slack".into()],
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
    assert!(
        found
            .hits
            .iter()
            .any(|h| h.body.as_deref().unwrap_or("").contains("three")),
        "last segment should be findable, hits={found:?}"
    );
}

#[test]
fn revision_as_of_returns_the_body_that_was_valid() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let mut first = decision(
        "policy",
        "alpha policy body",
        "default/hippo",
        at(2024, 1, 1),
    );
    first.expected_revision = Some(0);
    let wrote = MemoryRepository::write_memory(&vault, &first).unwrap();
    assert_eq!(wrote.revision, 1);

    let mut second = decision(
        "policy",
        "beta policy body",
        "default/hippo",
        at(2024, 6, 1),
    );
    second.expected_revision = Some(1);
    let next = MemoryRepository::write_memory(&vault, &second).unwrap();
    assert_eq!(next.revision, 2);

    let stale = recall(
        &vault,
        "policy body",
        Some("default/hippo"),
        Some(at(2024, 3, 1)),
    );
    assert_eq!(stale, vec!["alpha policy body".to_string()]);
    let current = recall(&vault, "policy body", Some("default/hippo"), None);
    assert_eq!(current, vec!["beta policy body".to_string()]);

    let mut clash = second.clone();
    clash.body = "gamma policy body".into();
    clash.expected_revision = Some(1);
    let err = MemoryRepository::write_memory(&vault, &clash).unwrap_err();
    assert!(
        matches!(err, Error::Conflict(ref msg) if msg.starts_with("precondition_failed")),
        "{err}"
    );

    let mut only = decision("policy", "fresh", "default/hippo", at(2024, 7, 1));
    only.create_only = true;
    let err = MemoryRepository::write_memory(&vault, &only).unwrap_err();
    assert!(matches!(err, Error::Conflict(_)), "{err}");
}

#[test]
fn legacy_notes_gain_a_scope_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    {
        let mut conn = vault.connect().unwrap();
        conn.query(
            "CREATE (n:Decision {name: 'legacy-note', title: 'Legacy', body: 'legacy body'})",
        )
        .unwrap();
    }
    drop(vault);
    let vault = Vault::open(&cfg(dir.path())).unwrap();
    let node = MemoryRepository::read_node(
        &vault,
        Some("hippo://default/decision/legacy-note"),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(node["scope"], "default");
    assert_eq!(node["name"], "legacy-note");
    assert_eq!(node["body"], "legacy body");
}

#[test]
fn private_audience_stays_hidden_and_secrets_are_redacted() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let episode = EpisodeInput {
        idempotency_key: String::new(),
        source: EpisodeSource::Slack,
        body: String::new(),
        summary: None,
        agent: None,
        channel: Some("D1".into()),
        thread_ts: None,
        permalink: None,
        author: None,
        project: None,
        mentions: vec![],
        topics: vec![],
        started_at: Some(at(2024, 6, 1)),
        ended_at: None,
        extract_now: false,
        external_id: Some("dm-1".into()),
        scope: Some("slack/acme".into()),
        source_ref: None,
        segments: vec![SegmentInput {
            segment_key: "m1".into(),
            at: None,
            author: Some("slack:A".into()),
            text: "standup token xoxc-1234567890abcdef".into(),
            op: SegmentOp::Append,
            sensitivity: Some(Sensitivity::Private),
            audience: vec!["owner".into(), "slack:A".into()],
        }],
        mode: EpisodeMode::Append,
        sensitivity: Some(Sensitivity::Private),
        audience: vec!["owner".into(), "slack:A".into()],
    };
    let written = MemoryRepository::ingest_episode(&vault, &episode).unwrap();
    assert_eq!(written.redactions, 1);
    let stored = MemoryRepository::read_episode(&vault, Some(&written.id), None, None).unwrap();
    assert!(!stored.body.contains("xoxc-"));
    assert!(stored.body.contains("<redacted:slack_token>"));

    let mut derived = decision(
        "dm-fact",
        "private standup secret from A",
        "slack/acme",
        at(2024, 6, 2),
    );
    derived.derived_from = Some(DerivedFrom {
        episode: written.id.clone(),
        segment_keys: vec!["m1".into()],
        url: None,
    });
    MemoryRepository::apply_inherited_trust(&vault, &mut derived, false).unwrap();
    assert_eq!(derived.sensitivity, Some(Sensitivity::Private));
    assert_eq!(
        derived.audience,
        vec!["owner".to_string(), "slack:A".to_string()]
    );
    MemoryRepository::write_memory(&vault, &derived).unwrap();

    let mut lowered = derived.clone();
    lowered.sensitivity = Some(Sensitivity::Internal);
    let err = MemoryRepository::apply_inherited_trust(&vault, &mut lowered, false).unwrap_err();
    assert!(matches!(err, Error::Forbidden(_)), "{err}");

    let mut restricted = decision(
        "payroll",
        "restricted standup payroll",
        "slack/acme",
        at(2024, 6, 3),
    );
    restricted.sensitivity = Some(Sensitivity::Restricted);
    restricted.audience = vec!["owner".into()];
    MemoryRepository::write_memory(&vault, &restricted).unwrap();

    let mut internal = decision(
        "board",
        "internal standup board",
        "slack/acme",
        at(2024, 6, 4),
    );
    internal.sensitivity = Some(Sensitivity::Internal);
    MemoryRepository::write_memory(&vault, &internal).unwrap();

    let for_b = recall_for(&vault, &["slack:B"], Some(Sensitivity::Private));
    assert!(for_b.iter().any(|body| body.contains("internal standup")));
    assert!(!for_b.iter().any(|body| body.contains("private standup")));
    assert!(!for_b.iter().any(|body| body.contains("restricted standup")));

    let for_a = recall_for(&vault, &["slack:A"], Some(Sensitivity::Private));
    assert!(for_a.iter().any(|body| body.contains("private standup")));
    assert!(!for_a.iter().any(|body| body.contains("restricted standup")));
}

#[test]
fn episode_append_keeps_omitted_trust_and_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let first = EpisodeInput {
        idempotency_key: String::new(),
        source: EpisodeSource::Slack,
        body: "private first message".into(),
        summary: Some("standup".into()),
        agent: Some("hippo".into()),
        channel: Some("D1".into()),
        thread_ts: Some("1.0".into()),
        permalink: Some("https://example.test/1".into()),
        author: None,
        project: None,
        mentions: vec![],
        topics: vec![],
        started_at: Some(at(2024, 6, 1)),
        ended_at: Some(at(2024, 6, 1)),
        extract_now: false,
        external_id: Some("dm-keep".into()),
        scope: Some("slack/acme".into()),
        source_ref: None,
        segments: vec![],
        mode: EpisodeMode::Append,
        sensitivity: Some(Sensitivity::Private),
        audience: vec!["owner".into()],
    };
    MemoryRepository::ingest_episode(&vault, &first).unwrap();

    let second = EpisodeInput {
        idempotency_key: String::new(),
        source: EpisodeSource::Slack,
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
        external_id: Some("dm-keep".into()),
        scope: Some("slack/acme".into()),
        source_ref: None,
        segments: vec![SegmentInput {
            segment_key: "m2".into(),
            at: None,
            author: None,
            text: "follow-up without trust fields".into(),
            op: SegmentOp::Append,
            sensitivity: None,
            audience: vec![],
        }],
        mode: EpisodeMode::Append,
        sensitivity: None,
        audience: vec![],
    };
    MemoryRepository::ingest_episode(&vault, &second).unwrap();
    let stored =
        MemoryRepository::read_episode(&vault, None, Some("slack/acme"), Some("dm-keep")).unwrap();
    assert_eq!(stored.sensitivity, Sensitivity::Private);
    assert_eq!(stored.audience, vec!["owner".to_string()]);
    assert!(stored.body.contains("follow-up without trust fields"));
    let meta = MemoryRepository::read_cypher(
        &vault,
        "MATCH (e:Episode) WHERE e.externalKey = $key \
         RETURN e.agent AS agent, e.channel AS channel, e.threadTs AS threadTs, \
                e.permalink AS permalink, e.startedAt AS startedAt",
        BTreeMap::from([("key".into(), relate::Value::String("dm-keep".into()))]),
    )
    .unwrap();
    let row = meta["rows"]
        .as_array()
        .and_then(|rows| rows.first())
        .expect("episode row");
    assert_eq!(row["agent"], "hippo");
    assert_eq!(row["channel"], "D1");
    assert_eq!(row["threadTs"], "1.0");
    assert_eq!(row["permalink"], "https://example.test/1");
    assert_eq!(row["startedAt"], at(2024, 6, 1).to_rfc3339());
}

#[test]
fn lowering_sensitivity_without_curate_is_forbidden() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let mut private = decision(
        "secret-choice",
        "private body stays private",
        "slack/acme",
        at(2024, 7, 1),
    );
    private.sensitivity = Some(Sensitivity::Private);
    MemoryRepository::write_memory(&vault, &private).unwrap();

    let mut lowered = private.clone();
    lowered.sensitivity = Some(Sensitivity::Public);
    let err = MemoryRepository::write_memory_with(
        &vault,
        &lowered,
        &memory_core::RedactionConfig::default(),
        false,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Forbidden(_)), "{err}");

    let mut episode = EpisodeInput {
        idempotency_key: String::new(),
        source: EpisodeSource::Slack,
        body: "private episode".into(),
        summary: None,
        agent: None,
        channel: None,
        thread_ts: None,
        permalink: None,
        author: None,
        project: None,
        mentions: vec![],
        topics: vec![],
        started_at: Some(at(2024, 7, 1)),
        ended_at: None,
        extract_now: false,
        external_id: Some("priv-ep".into()),
        scope: Some("slack/acme".into()),
        source_ref: None,
        segments: vec![],
        mode: EpisodeMode::Append,
        sensitivity: Some(Sensitivity::Private),
        audience: vec!["owner".into()],
    };
    MemoryRepository::ingest_episode(&vault, &episode).unwrap();
    episode.body = String::new();
    episode.segments = vec![SegmentInput {
        segment_key: "m2".into(),
        at: None,
        author: None,
        text: "try to publish".into(),
        op: SegmentOp::Append,
        sensitivity: None,
        audience: vec![],
    }];
    episode.sensitivity = Some(Sensitivity::Public);
    let err = MemoryRepository::ingest_episode_with(
        &vault,
        &episode,
        &memory_core::RedactionConfig::default(),
        false,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Forbidden(_)), "{err}");
}

#[test]
fn identical_memory_write_does_not_phantom_revise() {
    let dir = tempfile::tempdir().unwrap();
    let vault = open_vault(dir.path());
    let note = decision(
        "stable-hash",
        "same body both times",
        "default",
        at(2024, 1, 1),
    );
    let first = MemoryRepository::write_memory(&vault, &note).unwrap();
    let second = MemoryRepository::write_memory(&vault, &note).unwrap();
    assert_eq!(first.revision, 1, "{first:?}");
    assert_eq!(second.revision, 1, "{second:?}");
}

fn recall_for(vault: &Vault, audience: &[&str], max: Option<Sensitivity>) -> Vec<String> {
    let response = MemoryRepository::recall(
        vault,
        &RecallQuery {
            query: "standup".into(),
            labels: vec![NodeLabel::Decision],
            project: None,
            k: 10,
            include_superseded: false,
            as_of: None,
            as_of_recorded: None,
            answer: false,
            scopes: vec!["slack/acme".into()],
            sources: vec![],
            tags: vec![],
            since: None,
            until: None,
            for_audience: audience.iter().map(|id| (*id).to_string()).collect(),
            max_sensitivity: max,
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
