//! What the AI may read in a project that has what real projects have: a git
//! folder and downloaded libraries, which are never read.
//!
//! Needs Podman and the image of the secrets module.

#![allow(clippy::unwrap_used)] // test helpers

use rustcry_core::path::RelPath;
use rustcry_engine::{Engine, Labels};
use std::fs;
use tempfile::TempDir;

#[test]
#[ignore = "needs Podman and the image of the secrets module"]
fn libraries_that_are_not_read_do_not_close_the_rest_to_the_ai() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    fs::create_dir_all(root.join("node_modules/made-up")).unwrap();
    fs::write(
        root.join("node_modules/made-up/index.js"),
        "module.exports = 1\n",
    )
    .unwrap();
    fs::write(root.join("app.js"), "const port = 8080\n").unwrap();
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());
    let file = RelPath::from_bytes("app.js");
    let read = || engine.ai_file(root, &file, 1, 5, &mut Labels::default());

    assert!(read().is_err(), "nothing is given before the check");
    engine.check(root, Some("gitleaks")).unwrap();
    assert_eq!(
        read().unwrap().lines.first().unwrap().text,
        "const port = 8080"
    );

    // A file the check never saw closes the door again.
    fs::write(root.join("new.js"), "let x = 1\n").unwrap();
    assert!(read().is_err());
}
