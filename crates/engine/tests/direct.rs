//! The engine used as a library, without a terminal.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use rustcry_engine::{Engine, EngineError, Verdict};
use std::fs;
use tempfile::TempDir;

#[test]
fn a_client_gets_data_and_typed_errors() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fs::write(project.path().join(".envrc"), "x").unwrap();
    let engine = Engine::new(data.path().to_owned(), Vec::new());

    let opened = engine.open(project.path(), true).unwrap();
    assert_eq!(opened.report.totals.files, 1);
    assert!(opened.memory.unwrap().since_last.first_time);

    let map = engine.map(project.path()).unwrap();
    assert!(map.map.coverage.iter().any(|c| c.capability == "secrets"));

    let report = engine.findings(project.path()).unwrap();
    assert_eq!(report.verdict(), Verdict::Quiet);
    assert!(report.findings.is_empty() && report.ran.is_empty());

    let missing = engine
        .open(&project.path().join("nothing"), true)
        .unwrap_err();
    assert_eq!(missing.code(), "not_a_directory");
    let unknown = engine.check(project.path(), Some("nobody")).unwrap_err();
    assert!(
        matches!(unknown, EngineError::UnknownModule(_)),
        "{unknown}"
    );
}

/// The dependencies go one way: a part never comes to need one above it.
#[test]
fn each_part_depends_only_on_those_below_it() {
    let allowed: [(&str, &[&str]); 8] = [
        ("core", &[]),
        ("rooms", &[]),
        ("intake", &["core"]),
        ("store", &["core"]),
        ("modules", &["core", "intake", "rooms"]),
        ("engine", &["core", "intake", "modules", "rooms", "store"]),
        ("agent", &["core", "engine"]),
        ("cli", &["agent", "core", "engine"]),
    ];
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // A new part has to be given its place here.
    for folder in std::fs::read_dir(&crates).unwrap() {
        let name = folder.unwrap().file_name();
        assert!(
            allowed.iter().any(|(known, _)| name == *known),
            "{name:?} has no place in the layers"
        );
    }
    for (name, may) in allowed {
        let manifest = std::fs::read_to_string(crates.join(name).join("Cargo.toml")).unwrap();
        let uses: Vec<&str> = manifest
            .lines()
            .skip_while(|l| l.trim() != "[dependencies]")
            .skip(1)
            .take_while(|l| !l.starts_with('['))
            .filter_map(|l| l.strip_prefix("rustcry-")?.split(['.', ' ', '=']).next())
            .collect();
        assert!(uses.iter().all(|u| may.contains(u)), "{name}: {uses:?}");
    }
}
