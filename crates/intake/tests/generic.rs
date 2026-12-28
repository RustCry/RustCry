//! The engine must work on any folder, and learn technologies from data.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use proptest::prelude::*;
use rustcry_intake::{Limits, open, rules::RuleSet};
use std::{fs, path::Path};
use tempfile::TempDir;

fn folder(files: &[(&str, &[u8])]) -> TempDir {
    let dir = TempDir::new().unwrap();
    for (path, content) in files {
        let file = dir.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    dir
}

#[test]
fn any_kind_of_folder_opens() {
    let cases: [&[(&str, &[u8])]; 6] = [
        &[],
        &[("notes/letter.txt", b"hello"), ("photo.raw", &[0, 1, 2, 3])],
        &[
            ("web/app.js", b"let a;"),
            ("api/main.go", b"package main"),
            ("db/schema.sql", b"select 1;"),
        ],
        &[("main.zzz", b"unknown language"), ("Makefile", b"all:\n")],
        &[
            ("infra/main.tf", b"resource {}"),
            ("Dockerfile", b"FROM scratch\n"),
        ],
        &[("bin/tool", b"#!/usr/bin/env python3\nprint(1)\n")],
    ];
    let rules = RuleSet::builtin().unwrap();
    for files in cases {
        let dir = folder(files);
        let report = open(dir.path(), &rules, &Limits::default(), None)
            .unwrap()
            .report;
        assert_eq!(report.totals.files, files.len() as u64);
        assert_eq!(
            report.totals.by_status.values().sum::<u64>(),
            report.totals.entries
        );
        let guessed: u64 = report.languages.values().sum();
        assert!(guessed <= report.totals.files);
    }
}

#[test]
fn unknown_stays_unknown_until_a_pack_teaches_it() {
    let dir = folder(&[("main.zzz", b"x"), ("zzz.boot", b"start = run me")]);
    let mut rules = RuleSet::builtin().unwrap();
    let before = open(dir.path(), &rules, &Limits::default(), None)
        .unwrap()
        .report;
    assert!(before.languages.is_empty());
    assert!(before.autorun.is_empty());

    let pack = folder(&[(
        "zzz/pack.toml",
        br#"
name = "zzz"
version = 1

[[language]]
name = "Zed"
extensions = ["zzz"]

[[part]]
kind = "package"
label = "Zed package"
files = ["**/zzz.boot"]

[[autorun]]
id = "zzz.boot"
title = "The lock file runs on install"
trigger = "install"
files = ["**/zzz.boot"]
format = "toml"
select = ["start"]
"#,
    )]);
    rules.add_dir(pack.path()).unwrap();
    let after = open(dir.path(), &rules, &Limits::default(), None)
        .unwrap()
        .report;
    assert_eq!(after.languages.get("Zed"), Some(&1));
    assert_eq!(
        after.autorun.len(),
        1,
        "an unparsable file is still reported"
    );
    let parts = open(dir.path(), &rules, &Limits::default(), None)
        .unwrap()
        .parts;
    assert_eq!(
        parts.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(),
        ["Zed package"]
    );
}

#[test]
fn a_bad_pack_is_rejected_with_its_name() {
    let mut rules = RuleSet::default();
    for source in [
        "name = 1",
        "name = \"x\"\nversion = 1\nunknown = true",
        "name = \"x\"\nversion = 1\n[[zone]]\nname=\"z\"\nglobs=[\"[\"]",
    ] {
        let error = rules.add("broken-pack", source).unwrap_err();
        assert!(error.to_string().contains("broken-pack"));
    }
}

/// Knowledge about technologies belongs in packs. This fails if the reader or
/// the core start naming them.
#[test]
fn source_code_names_no_technology() {
    let banned = [
        "javascript",
        "typescript",
        "python",
        "php",
        "ruby",
        "kotlin",
        "swift",
        "golang",
        "node_modules",
        "package.json",
        "composer",
        "django",
        "laravel",
        "supabase",
        "next.js",
        "react",
        "vscode",
        "claude",
        "codex",
    ];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut pending: Vec<_> = ["core", "intake", "engine", "modules", "store", "rooms"]
        .iter()
        .map(|name| crates.join(name).join("src"))
        .collect();
    let mut checked = 0;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            // Unit tests may use real examples.
            let code = source.split("#[cfg(test)]").next().unwrap().to_lowercase();
            for word in banned {
                assert!(!code.contains(word), "{} names \"{word}\"", path.display());
            }
            checked += 1;
        }
    }
    assert!(checked > 5);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn random_settings_never_break_the_reader(content in any::<Vec<u8>>(), which in 0..6_usize) {
        let name = [".git/config", ".mcp.json", ".codex/config.toml", "package.json", ".vscode/tasks.json", "a/b.zzz"];
        let dir = folder(&[(name[which], &content)]);
        let rules = RuleSet::builtin().unwrap();
        let report = open(dir.path(), &rules, &Limits::default(), None).unwrap().report;
        prop_assert_eq!(report.totals.by_status.values().sum::<u64>(), report.totals.entries);
    }
}
