use crate::value::map_err;
use memory_core::Result;
use relate::Connection;

/// Create uniqueness constraints and full-text / vector indexes used by retrieval.
/// Embed dimensions are stored in Cypher as FLOAT32; vector properties live in the markdown sidecar.
pub fn bootstrap_schema(conn: &mut Connection, embed_dims: usize) -> Result<()> {
    let stmts = [
        "CREATE CONSTRAINT person_name IF NOT EXISTS FOR (n:Person) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT project_name IF NOT EXISTS FOR (n:Project) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT topic_name IF NOT EXISTS FOR (n:Topic) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT decision_name IF NOT EXISTS FOR (n:Decision) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT architecture_name IF NOT EXISTS FOR (n:Architecture) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT gotcha_name IF NOT EXISTS FOR (n:Gotcha) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT standard_name IF NOT EXISTS FOR (n:Standard) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT fact_name IF NOT EXISTS FOR (n:Fact) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT episode_name IF NOT EXISTS FOR (n:Episode) REQUIRE n.name IS UNIQUE",
        "CREATE CONSTRAINT episode_idem IF NOT EXISTS FOR (n:Episode) REQUIRE n.idempotencyKey IS UNIQUE",
        "CREATE CONSTRAINT episode_external IF NOT EXISTS FOR (n:Episode) REQUIRE n.externalId IS UNIQUE",
        "CREATE INDEX decision_slot IF NOT EXISTS FOR (n:Decision) ON (n.slot)",
        "CREATE INDEX fact_slot IF NOT EXISTS FOR (n:Fact) ON (n.slot)",
        "CREATE INDEX episode_started IF NOT EXISTS FOR (n:Episode) ON (n.startedAt)",
        "CREATE INDEX decision_decided IF NOT EXISTS FOR (n:Decision) ON (n.decidedAt)",
        "CREATE FULLTEXT INDEX decision_text IF NOT EXISTS FOR (n:Decision) ON EACH [n.title, n.body, n.grounds] OPTIONS {indexConfig: {`fulltext.analyzer`: 'english'}}",
        "CREATE FULLTEXT INDEX architecture_text IF NOT EXISTS FOR (n:Architecture) ON EACH [n.title, n.body, n.components] OPTIONS {indexConfig: {`fulltext.analyzer`: 'english'}}",
        "CREATE FULLTEXT INDEX gotcha_text IF NOT EXISTS FOR (n:Gotcha) ON EACH [n.title, n.body, n.symptom, n.fix] OPTIONS {indexConfig: {`fulltext.analyzer`: 'english'}}",
        "CREATE FULLTEXT INDEX standard_text IF NOT EXISTS FOR (n:Standard) ON EACH [n.title, n.body, n.rationale] OPTIONS {indexConfig: {`fulltext.analyzer`: 'english'}}",
        "CREATE FULLTEXT INDEX fact_text IF NOT EXISTS FOR (n:Fact) ON EACH [n.text, n.body] OPTIONS {indexConfig: {`fulltext.analyzer`: 'english'}}",
        "CREATE FULLTEXT INDEX episode_text IF NOT EXISTS FOR (n:Episode) ON EACH [n.summary, n.body] OPTIONS {indexConfig: {`fulltext.analyzer`: 'english'}}",
        "CREATE FULLTEXT INDEX concept_text IF NOT EXISTS FOR (n:Concept) ON EACH [n.title, n.body] OPTIONS {indexConfig: {`fulltext.analyzer`: 'english'}}",
    ];

    for s in stmts {
        // Ontology `key: true` may already install uniqueness; tolerate re-bootstrap.
        if let Err(e) = conn.query(s) {
            let msg = e.to_string();
            if msg.contains("ConstraintAlreadyExists")
                || msg.contains("EquivalentSchemaRuleAlreadyExists")
            {
                continue;
            }
            return Err(map_err(e));
        }
    }

    // Vector indexes with closedAt filter support (RelateDB WITH [...]).
    let vector_indexes = [
        ("decision_embedding", "Decision"),
        ("architecture_embedding", "Architecture"),
        ("gotcha_embedding", "Gotcha"),
        ("standard_embedding", "Standard"),
        ("fact_embedding", "Fact"),
        ("episode_embedding", "Episode"),
        ("concept_embedding", "Concept"),
    ];
    for (name, label) in vector_indexes {
        let q = format!(
            "CREATE VECTOR INDEX {name} IF NOT EXISTS FOR (n:{label}) ON (n.embedding) WITH [n.closedAt] \
             OPTIONS {{indexConfig: {{`vector.dimensions`: {embed_dims}, `vector.similarity_function`: 'cosine'}}}}"
        );
        // If dimensions mismatch an existing index, leave it; callers can rebuild.
        if let Err(e) = conn.query(&q) {
            tracing::warn!(error = %e, index = name, "vector index create skipped/failed");
        }
    }
    Ok(())
}
