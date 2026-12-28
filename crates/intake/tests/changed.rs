//! The folder changes between being listed and being copied.

#![allow(clippy::unwrap_used)] // test helpers

use rustcry_intake::{Handling, Limits, open, rules::RuleSet, stage};
use std::fs;
use tempfile::TempDir;

#[test]
fn a_file_that_grew_past_the_module_limit_is_left_out() {
    let project = TempDir::new().unwrap();
    fs::write(project.path().join("f"), "small").unwrap();
    let opened = open(
        project.path(),
        &RuleSet::builtin().unwrap(),
        &Limits::default(),
        None,
    )
    .unwrap();
    fs::write(project.path().join("f"), "x".repeat(100)).unwrap();
    let out = TempDir::new().unwrap();
    let handling = Handling {
        max_file_bytes: Some(10),
        ..Handling::default()
    };
    let staged = stage(
        &opened.root,
        &opened.entries,
        &out.path().join("copy"),
        handling,
    )
    .unwrap();
    assert_eq!(staged.files, 0, "the tool would skip it without saying");
    assert_eq!(staged.missing(), 1);
}
