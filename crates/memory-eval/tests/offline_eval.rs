use memory_eval::run_offline;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // crates/memory-eval -> repo root
    dir.pop();
    dir.pop();
    dir
}

#[test]
fn offline_eval_against_baseline() {
    let root = workspace_root();
    let cases = root.join("evals/cases/cases.yaml");
    let baseline = root.join("evals/baseline.json");
    assert!(cases.exists(), "missing {}", cases.display());
    let report = run_offline(None, &cases, Some(&baseline)).expect("eval");
    for c in &report.cases {
        eprintln!(
            "case {} kind={} passed={} hits={:?} notes={:?}",
            c.id, c.kind, c.passed, c.hit_names, c.notes
        );
    }
    eprintln!(
        "scores={:?} delta={:?}",
        report.scores, report.baseline_delta
    );
    assert!(report.passed, "eval failed: {:?}", report.notes);
    let _ = Path::new(".");
}
