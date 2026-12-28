//! What a tool is given: a copy that holds nothing that could mislead it.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use rustcry_intake::{Handling, Limits, input_digest, open, rules::RuleSet, stage};
use std::{collections::BTreeSet, fs, os::unix::fs::symlink, path::Path};
use tempfile::TempDir;

fn write(root: &Path, path: &str, content: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
}

fn list(dir: &Path, base: &Path, out: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let kind = fs::symlink_metadata(&path).unwrap().file_type();
        assert!(
            kind.is_file() || kind.is_dir(),
            "{} in the copy",
            path.display()
        );
        if kind.is_dir() {
            list(&path, base, out);
        } else {
            out.insert(path.strip_prefix(base).unwrap().display().to_string());
        }
    }
}

#[test]
fn links_stay_out_and_names_lose_their_power() {
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let root = project.path();
    write(outside.path(), "private", "not yours");
    write(root, "a/code.txt", "x # look-away");
    write(root, "a/.ignore-me", "everything");
    // A file that already has the name the copy would use.
    write(root, "a/.ignore-me.rustcry-renamed", "collision");
    write(root, "a/Picture.SKIPPED", "read me too");
    write(root, "node_modules/dep/x.js", "third party");
    write(root, "big.bin", &"x".repeat(2048));
    symlink(outside.path().join("private"), root.join("leak")).unwrap();
    symlink(outside.path(), root.join("a/dir-link")).unwrap();

    let rules = RuleSet::builtin().unwrap();
    let limits = Limits {
        max_file_bytes: 1024,
        ..Limits::default()
    };
    let opened = open(root, &rules, &limits, None).unwrap();

    let copy = TempDir::new().unwrap();
    let dest = copy.path().join("work");
    let handling = Handling {
        obeys: &[".ignore-me".into()],
        skips: &["*.skipped".into()],
        markers: &["look-away".into()],
        max_file_bytes: None,
        max_total_bytes: None,
    };
    let staged = stage(&opened.root, &opened.entries, &dest, handling).unwrap();

    let mut files = BTreeSet::new();
    list(&dest, &dest, &mut files);
    // The one that already had a name of that kind is left as it was.
    let expected = [
        "a/.ignore-me.rustcry-renamed",
        "a/code.txt",
        "rustcry-flat/1.rustcry-renamed",
        "rustcry-flat/2.rustcry-renamed",
    ];
    assert_eq!(files, expected.map(String::from).into());
    assert_eq!(
        fs::read_to_string(dest.join("a/.ignore-me.rustcry-renamed")).unwrap(),
        "collision"
    );
    assert_eq!(staged.files, 4);
    assert_eq!(
        staged.missing(),
        2,
        "the third-party file and the large one"
    );
    let neutralized: Vec<String> = staged.neutralized.iter().map(|p| p.escaped()).collect();
    assert_eq!(
        neutralized,
        ["a/.ignore-me"],
        "only settings count as an attempt to look away"
    );
    let back: Vec<(String, String)> = staged
        .renamed
        .iter()
        .map(|(a, b)| (a.escaped(), b.escaped()))
        .collect();
    // Each was given under a short name that says nothing of the old one.
    let came_from: BTreeSet<&str> = back.iter().map(|(_, from)| from.as_str()).collect();
    assert_eq!(
        came_from,
        BTreeSet::from(["a/.ignore-me", "a/Picture.SKIPPED"])
    );
    assert!(
        back.iter()
            .all(|(copy, _)| copy.starts_with("rustcry-flat/"))
    );
    assert_eq!(
        staged.marked.first().map(|(p, m)| (p.escaped(), m.clone())),
        Some(("a/code.txt".into(), "look-away".into()))
    );
    assert_eq!(staged.digest().len(), 64);
}

#[test]
fn the_copy_is_fingerprinted_as_it_was_copied() {
    let project = TempDir::new().unwrap();
    write(project.path(), "f", "first");
    let rules = RuleSet::builtin().unwrap();
    let opened = open(project.path(), &rules, &Limits::default(), None).unwrap();

    let copy = TempDir::new().unwrap();
    let same = stage(
        &opened.root,
        &opened.entries,
        &copy.path().join("a"),
        Handling::default(),
    )
    .unwrap();
    assert_eq!(same.digest(), input_digest(&opened.entries));
    assert_eq!(same.changed, 0);

    write(project.path(), "f", "changed after it was read, and longer");
    let later = stage(
        &opened.root,
        &opened.entries,
        &copy.path().join("b"),
        Handling::default(),
    )
    .unwrap();
    assert_ne!(later.digest(), input_digest(&opened.entries));
    assert_eq!(later.changed, 1);
    assert_eq!(
        fs::read_to_string(copy.path().join("b/f")).unwrap(),
        "changed after it was read, and longer"
    );
}

#[test]
fn a_folder_swapped_for_a_link_is_not_followed() {
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    write(outside.path(), "f", "not yours");
    write(project.path(), "d/f", "mine");
    let rules = RuleSet::builtin().unwrap();
    let opened = open(project.path(), &rules, &Limits::default(), None).unwrap();

    fs::remove_dir_all(project.path().join("d")).unwrap();
    symlink(outside.path(), project.path().join("d")).unwrap();

    let copy = TempDir::new().unwrap();
    let staged = stage(
        &opened.root,
        &opened.entries,
        &copy.path().join("work"),
        Handling::default(),
    )
    .unwrap();
    assert_eq!((staged.files, staged.missing()), (0, 1));
    assert!(!copy.path().join("work/d/f").exists());
}

#[test]
fn the_copy_stops_growing_at_its_total_limit() {
    let project = TempDir::new().unwrap();
    for name in ["a", "b", "c", "d"] {
        write(project.path(), name, "0123456789");
    }
    let rules = RuleSet::builtin().unwrap();
    let opened = open(project.path(), &rules, &Limits::default(), None).unwrap();
    let copy = TempDir::new().unwrap();
    let handling = Handling {
        max_total_bytes: Some(25),
        ..Handling::default()
    };

    let staged = stage(
        &opened.root,
        &opened.entries,
        &copy.path().join("work"),
        handling,
    )
    .unwrap();

    assert_eq!((staged.files, staged.missing()), (2, 2));
    assert_eq!(
        staged.left_out.keys().copied().collect::<Vec<_>>(),
        ["past the total size limit of the copy"]
    );
}

/// One long name or one deep folder must not leave the whole project without
/// an answer.
#[test]
fn a_name_or_folder_too_long_for_the_copy_is_still_given() {
    let project = TempDir::new().unwrap();
    let root = project.path();
    let long = format!("{}.png", "a".repeat(246));
    write(root, &long, "hidden in a picture");
    write(root, "x.txt", "plain");
    write(root, "env/lib/settings.py", "by place");
    let rules = RuleSet::builtin().unwrap();
    let opened = open(root, &rules, &Limits::default(), None).unwrap();
    let copy = TempDir::new().unwrap();
    let dest = copy.path().join("work");
    let handling = Handling {
        skips: &["*.png".into(), "**/env/lib/**".into()],
        ..Handling::default()
    };
    let staged = stage(root, &opened.entries, &dest, handling).unwrap();

    assert_eq!(staged.files, 3);
    assert_eq!(staged.missing(), 0);
    // Both went to short names that say where they came from.
    let came_from: BTreeSet<String> = staged.renamed.values().map(|p| p.display()).collect();
    assert_eq!(
        came_from,
        BTreeSet::from([long, "env/lib/settings.py".to_owned()])
    );
    for copied in staged.renamed.keys() {
        assert!(copied.display().starts_with("rustcry-flat/"));
        assert!(dest.join(copied.display()).is_file());
    }
}
