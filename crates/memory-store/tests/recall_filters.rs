use chrono::{DateTime, Utc};
use memory_core::{
    Config, MemoryStatus, MemoryWrite, NodeLabel, RecallQuery, RetrievalConfig, VaultConfig,
};
use memory_store::{init_vault, MemoryRepository, Vault};
use std::collections::BTreeMap;
use tempfile::TempDir;

fn vault() -> (TempDir, Vault) {
    let dir = TempDir::new().unwrap();
    init_vault(dir.path()).unwrap();
    let cfg = Config {
        vault: VaultConfig {
            path: dir.path().to_path_buf(),
            ..Default::default()
        },
        ..Default::default()
    };
    let vault = Vault::open(&cfg).unwrap();
    (dir, vault)
}

fn decision(
    name: &str,
    body: &str,
    project: Option<&str>,
    valid_from: Option<&str>,
) -> MemoryWrite {
    decision_in_scope(name, body, project, valid_from, None)
}

fn decision_in_scope(
    name: &str,
    body: &str,
    project: Option<&str>,
    valid_from: Option<&str>,
    scope: Option<&str>,
) -> MemoryWrite {
    MemoryWrite {
        label: NodeLabel::Decision,
        name: name.into(),
        title: Some(name.into()),
        body: body.into(),
        sections: BTreeMap::new(),
        properties: BTreeMap::new(),
        project: project.map(str::to_string),
        topics: vec![],
        decided_by: vec![],
        from_episode: None,
        supersedes: None,
        supersede_reason: None,
        slot: None,
        pinned: None,
        status: Some(MemoryStatus::Active),
        valid_from: valid_from.map(at),
        expires_at: None,
        embedding: None,
        scope: scope.map(str::to_string),
        expected_revision: None,
        create_only: false,
        append_sections: Default::default(),
        tags: vec![],
        derived_from: None,
        sensitivity: None,
        audience: vec![],
    }
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn recall(
    vault: &Vault,
    query: &str,
    project: Option<&str>,
    as_of: Option<&str>,
    as_of_recorded: Option<&str>,
) -> Vec<String> {
    let response = MemoryRepository::recall(
        vault,
        &RecallQuery {
            query: query.into(),
            k: 8,
            project: project.map(str::to_string),
            labels: vec![NodeLabel::Decision],
            as_of: as_of.map(at),
            as_of_recorded: as_of_recorded.map(at),
            include_superseded: false,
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
    response.hits.into_iter().map(|hit| hit.name).collect()
}

#[test]
fn project_filter_hides_unscoped_notes() {
    let (_dir, vault) = vault();
    MemoryRepository::write_memory(
        &vault,
        &decision(
            "scoped-note",
            "scopedtoken belongs to hippo",
            Some("hippo"),
            None,
        ),
    )
    .unwrap();
    MemoryRepository::write_memory(
        &vault,
        &decision("global-note", "unscopedtoken belongs nowhere", None, None),
    )
    .unwrap();

    let scoped = recall(&vault, "scopedtoken", Some("hippo"), None, None);
    assert_eq!(scoped, vec!["scoped-note".to_string()]);

    let leaked = recall(&vault, "unscopedtoken", Some("hippo"), None, None);
    assert!(
        leaked.is_empty(),
        "unscoped note leaked into hippo: {leaked:?}"
    );

    let global = recall(&vault, "unscopedtoken", None, None, None);
    assert_eq!(global, vec!["global-note".to_string()]);
}

#[test]
fn as_of_uses_valid_time_and_record_time() {
    let (_dir, vault) = vault();
    MemoryRepository::write_memory(
        &vault,
        &decision(
            "policy-v1",
            "deploypolicy alpha",
            Some("hippo"),
            Some("2024-01-01T00:00:00Z"),
        ),
    )
    .unwrap();
    let mut next = decision(
        "policy-v2",
        "deploypolicy beta",
        Some("hippo"),
        Some("2025-06-01T00:00:00Z"),
    );
    next.supersedes = Some("policy-v1".into());
    next.supersede_reason = Some("window moved".into());
    MemoryRepository::write_memory(&vault, &next).unwrap();

    let mid_2024 = recall(
        &vault,
        "deploypolicy",
        Some("hippo"),
        Some("2024-06-01T00:00:00Z"),
        None,
    );
    assert_eq!(mid_2024, vec!["policy-v1".to_string()]);

    let late_2025 = recall(
        &vault,
        "deploypolicy",
        Some("hippo"),
        Some("2025-12-01T00:00:00Z"),
        None,
    );
    assert_eq!(late_2025, vec!["policy-v2".to_string()]);

    let current = recall(&vault, "deploypolicy", Some("hippo"), None, None);
    assert_eq!(current, vec!["policy-v2".to_string()]);

    let not_yet_recorded = recall(
        &vault,
        "deploypolicy",
        Some("hippo"),
        Some("2024-06-01T00:00:00Z"),
        Some("2020-01-01T00:00:00Z"),
    );
    assert!(
        not_yet_recorded.is_empty(),
        "valid in 2024 but recorded later should be hidden: {not_yet_recorded:?}"
    );

    let recorded_later = recall(
        &vault,
        "deploypolicy",
        Some("hippo"),
        None,
        Some("2099-01-01T00:00:00Z"),
    );
    assert_eq!(recorded_later, vec!["policy-v2".to_string()]);
}

#[test]
fn scoped_recall_overfetches_past_foreign_hits() {
    let (_dir, vault) = vault();
    for i in 0..12 {
        MemoryRepository::write_memory(
            &vault,
            &decision_in_scope(
                &format!("code-kangaroo-{i}"),
                "kangaroo appears in code notes",
                None,
                None,
                Some("code/acme"),
            ),
        )
        .unwrap();
    }
    MemoryRepository::write_memory(
        &vault,
        &decision_in_scope(
            "slack-kangaroo",
            "kangaroo appears in a slack note",
            None,
            None,
            Some("slack/acme"),
        ),
    )
    .unwrap();

    let response = MemoryRepository::recall(
        &vault,
        &RecallQuery {
            query: "kangaroo".into(),
            k: 3,
            project: None,
            labels: vec![NodeLabel::Decision],
            as_of: None,
            as_of_recorded: None,
            include_superseded: false,
            answer: false,
            scopes: vec!["slack/*".into()],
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
    assert!(
        response.hits.iter().any(|hit| hit.name == "slack-kangaroo"),
        "scoped hit missing after foreign crowding: {:?}",
        response.hits
    );
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.scope.as_deref() == Some("slack/acme")),
        "{:?}",
        response.hits
    );
}

#[test]
fn scoped_recall_survives_hundreds_of_foreign_hits() {
    let (_dir, vault) = vault();
    for i in 0..250 {
        MemoryRepository::write_memory(
            &vault,
            &decision_in_scope(
                &format!("code-roo-{i}"),
                "kangaroo crowds the index from code",
                None,
                None,
                Some("code/acme/api"),
            ),
        )
        .unwrap();
    }
    MemoryRepository::write_memory(
        &vault,
        &decision_in_scope(
            "slack-roo",
            "kangaroo lives only in slack",
            None,
            None,
            Some("slack/platform"),
        ),
    )
    .unwrap();

    let response = MemoryRepository::recall(
        &vault,
        &RecallQuery {
            query: "kangaroo".into(),
            k: 3,
            project: None,
            labels: vec![NodeLabel::Decision],
            as_of: None,
            as_of_recorded: None,
            include_superseded: false,
            answer: false,
            scopes: vec!["slack/**".into()],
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
    assert!(
        response.hits.iter().any(|hit| hit.name == "slack-roo"),
        "in-scope hit missing under foreign flood: {:?}",
        response.hits
    );
}

#[test]
fn for_audience_filters_private_notes_in_search() {
    use memory_core::Sensitivity;
    let (_dir, vault) = vault();
    for i in 0..80 {
        let mut mem = decision_in_scope(
            &format!("private-crowd-{i}"),
            "secret kangaroo for alice",
            None,
            None,
            Some("slack/dm"),
        );
        mem.sensitivity = Some(Sensitivity::Private);
        mem.audience = vec!["slack:UA".into()];
        MemoryRepository::write_memory(&vault, &mem).unwrap();
    }
    let mut visible = decision_in_scope(
        "private-bob",
        "secret kangaroo for bob",
        None,
        None,
        Some("slack/dm"),
    );
    visible.sensitivity = Some(Sensitivity::Private);
    visible.audience = vec!["slack:UB".into()];
    MemoryRepository::write_memory(&vault, &visible).unwrap();

    let response = MemoryRepository::recall(
        &vault,
        &RecallQuery {
            query: "kangaroo".into(),
            k: 3,
            project: None,
            labels: vec![NodeLabel::Decision],
            as_of: None,
            as_of_recorded: None,
            include_superseded: false,
            answer: false,
            scopes: vec!["slack/**".into()],
            sources: vec![],
            tags: vec![],
            since: None,
            until: None,
            for_audience: vec!["slack:UB".into()],
            max_sensitivity: Some(Sensitivity::Private),
        },
        None,
        &RetrievalConfig::default(),
    )
    .unwrap();
    assert!(
        response.hits.iter().any(|hit| hit.name == "private-bob"),
        "audience-visible hit missing: {:?}",
        response.hits
    );
    assert!(
        response
            .hits
            .iter()
            .all(|hit| hit.name == "private-bob" || hit.audience.iter().any(|a| a == "slack:UB")),
        "{:?}",
        response.hits
    );
}
