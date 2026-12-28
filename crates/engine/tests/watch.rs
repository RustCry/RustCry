//! A check that is asked to stop, with a real room.

use rustcry_engine::{Engine, EngineError, Progress, Watch};
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[test]
#[ignore = "needs Podman and the image of a built-in module"]
fn a_check_that_is_stopped_is_an_error_and_says_what_it_did() {
    let data = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("a.txt"), "nothing to see\n").unwrap();
    let engine = Engine::new(data.path().into(), Vec::new());

    let stop = Arc::new(AtomicBool::new(false));
    let told = RefCell::new(Vec::new());
    let asked = Arc::clone(&stop);
    let watch = Watch::new(stop, |step| {
        if matches!(step, Progress::Started { .. }) {
            asked.store(true, Ordering::SeqCst);
        }
        told.borrow_mut().push(step);
    });
    let outcome = engine.check_watched(project.path(), Some("gitleaks"), &watch);
    assert!(
        matches!(outcome, Err(EngineError::Cancelled)),
        "{outcome:?}"
    );
    assert_eq!(told.borrow().first(), Some(&Progress::Reading));
    assert!(
        matches!(told.borrow().last(), Some(Progress::Ended { .. })),
        "{:?}",
        told.borrow()
    );
    drop(watch);

    // What it left behind is a run with no result, never a clean one.
    let after = engine.findings(project.path()).unwrap();
    assert!(after.findings.is_empty());
    let secrets = after
        .coverage
        .iter()
        .find(|c| c.capability == "secrets")
        .unwrap();
    assert!(secrets.reason.contains("cancelled"), "{secrets:?}");
}
