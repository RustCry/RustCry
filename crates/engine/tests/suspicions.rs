//! What the AI suspects, as the person is left with it.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use rustcry_core::{finding::Severity, path::RelPath};
use rustcry_engine::{Confidence, Engine, Suspicion, said};
use std::fs;
use tempfile::TempDir;

#[test]
fn the_same_suspicion_in_other_words_is_one_and_keeps_its_parts() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fs::write(
        project.path().join("a.py"),
        "def read(id):\n    return db[id]\n",
    )
    .unwrap();
    let engine = Engine::new(data.path().to_owned(), Vec::new());
    let file = RelPath::from_bytes(b"a.py".to_vec());
    engine
        .ai_saw(project.path(), &[(file.clone(), 1, 2)])
        .unwrap();
    let suspect = |impact: &str| {
        engine
            .suspect(
                project.path(),
                &Suspicion {
                    file: &file,
                    line: 2,
                    cwe: 639,
                    title: "Any row can be read",
                    impact,
                    confirm: "ask for a row of another person",
                    change: "compare the owner",
                    severity: Severity::High,
                    confidence: Confidence::Medium,
                },
            )
            .unwrap()
    };
    assert_eq!(suspect("read another row"), suspect("see what others keep"));

    let findings = engine.findings(project.path()).unwrap().findings;
    assert_eq!(findings.len(), 1, "{findings:?}");
    let kept = said(&findings[0].finding).unwrap();
    assert_eq!(
        (kept.impact, kept.confirm, kept.confidence),
        (
            "see what others keep",
            "ask for a row of another person",
            "medium"
        )
    );

    // Too long to keep whole is marked as cut.
    let long = "word ".repeat(1000);
    suspect(&long);
    let findings = engine.findings(project.path()).unwrap().findings;
    assert!(said(&findings[0].finding).unwrap().impact.ends_with('…'));
}
