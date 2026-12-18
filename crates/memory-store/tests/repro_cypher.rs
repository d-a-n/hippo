use memory_core::{Config, MemoryStatus, MemoryWrite, NodeLabel, PersonRef, VaultConfig};
use memory_store::{init_vault, MemoryRepository, Vault};
use serde_json::json;
use std::collections::BTreeMap;
use tempfile::TempDir;

#[test]
fn seed_like_writes_succeed() {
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

    MemoryRepository::ensure_project(&vault, "hippo").unwrap();
    MemoryRepository::ensure_person(&vault, "dan", Some("Dan")).unwrap();
    MemoryRepository::ensure_topic(&vault, "retrieval").unwrap();

    let name = MemoryRepository::write_memory(
        &vault,
        &MemoryWrite {
            label: NodeLabel::Decision,
            name: "use-relatedb-markdown".into(),
            title: Some("Use RelateDB Markdown vault".into()),
            body: "Store agent memory as a RelateDB Markdown vault synced via git.".into(),
            sections: BTreeMap::from([("grounds".into(), "Git-friendly.".into())]),
            properties: BTreeMap::from([("decidedAt".into(), json!("2024-01-01T00:00:00Z"))]),
            project: Some("hippo".into()),
            topics: vec!["retrieval".into()],
            decided_by: vec![PersonRef {
                name: "dan".into(),
                role: Some("owner".into()),
            }],
            from_episode: None,
            supersedes: None,
            supersede_reason: None,
            slot: Some("storage-backend".into()),
            pinned: None,
            status: Some(MemoryStatus::Active),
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
        },
    );
    assert!(name.is_ok(), "write_memory failed: {:?}", name.err());

    let list = MemoryRepository::list_by_label(&vault, NodeLabel::Decision, Some("hippo"), &[], 10);
    assert!(list.is_ok(), "list_by_label failed: {:?}", list.err());

    let recall = MemoryRepository::recall(
        &vault,
        &memory_core::RecallQuery {
            query: "RelateDB Markdown vault".into(),
            labels: vec![NodeLabel::Decision],
            project: Some("hippo".into()),
            k: 5,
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
        &memory_core::RetrievalConfig::default(),
    );
    assert!(recall.is_ok(), "recall failed: {:?}", recall.err());

    let tl = MemoryRepository::timeline(
        &vault,
        &memory_core::TimelineQuery {
            since: chrono::Utc::now() - chrono::Duration::days(90),
            until: None,
            project: Some("hippo".into()),
            scopes: vec![],
            limit: 20,
        },
    );
    assert!(tl.is_ok(), "timeline failed: {:?}", tl.err());

    let arch = MemoryRepository::architecture(&vault, "hippo");
    assert!(arch.is_ok(), "architecture failed: {:?}", arch.err());
}
