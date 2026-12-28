//! A check answers for what ran in it, not for what memory holds from before.
//!
//! Needs Podman and the test image.

#![allow(clippy::unwrap_used)] // test helpers

use rustcry_core::{
    finding::{Finding, Observation, RunStatus, Severity},
    path::RelPath,
};
use rustcry_engine::{Channel, Engine, Labels, Verdict};
use rustcry_store::{Check, Memory};
use std::{fs, path::Path};
use tempfile::TempDir;

const IMAGE: &str = "docker.io/library/alpine@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f";
const ABSENT: &str =
    "example.com/none@sha256:0000000000000000000000000000000000000000000000000000000000000000";

fn module(data: &Path, name: &str, image: &str) {
    let folder = data.join("modules").join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("module.toml"),
        format!(
            "name = \"{name}\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n[tool]\n\
             image = \"{image}\"\nargs = [\"echo\", '{{\"runs\":[{{\"tool\":{{\"driver\":{{}}}},\"results\":[]}}]}}']\n\
             [limits]\nmemory_mib = 64\ntimeout_seconds = 20\n"
        ),
    )
    .unwrap();
    approve(data, name);
}

/// The person approves the module as its file is now.
fn approve(data: &Path, name: &str) {
    let engine = Engine::new(data.to_path_buf(), Vec::new());
    let digest = engine.module_request(name).unwrap().digest;
    engine
        .approve_module(name, &digest, Channel::Terminal)
        .unwrap();
}

/// Writes into memory what an earlier run of `name` would have left.
fn remember(data: &Path, project: &Path, name: &str, file_sha256: &str) {
    let loaded = rustcry_modules::load_dir(&data.join("modules")).unwrap();
    let module = loaded.modules.iter().find(|m| m.name == name).unwrap();
    let fingerprint = rustcry_modules::fingerprint(data, module);
    let root = fs::canonicalize(project).unwrap();
    let mut memory = Memory::open(data, &root).unwrap();
    let finding = Finding {
        module: name.to_owned(),
        rule: "r".to_owned(),
        title: "an earlier result".to_owned(),
        severity: Severity::High,
        path: RelPath::from_bytes(b"a".to_vec()),
        line: Some(1),
        message: None,
    };
    let check = Check {
        module: name.to_owned(),
        module_version: Some(1),
        image: None,
        fingerprint,
        input_digest: String::new(),
        started_ms: 1,
        duration_ms: None,
        status: RunStatus::Complete,
        category: None,
        exit_code: None,
        reason: None,
        files: Some(1),
        left_out: 0,
        all_read: false,
    };
    let observation = Observation {
        finding,
        file_sha256: Some(file_sha256.to_owned()),
        anchor: None,
    };
    let since = memory.mark().unwrap();
    let started = memory.start_run(&check, since).unwrap();
    memory
        .record_run(started, &check, &[observation], &[], &|_| false)
        .unwrap();
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_module_that_did_not_run_does_not_decide_the_answer() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fs::write(project.path().join("a"), "x").unwrap();
    module(data.path(), "quiet", IMAGE);
    module(data.path(), "gone", ABSENT);
    let sha = "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
    remember(data.path(), project.path(), "gone", sha);
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());

    // Asked for directly, memory says it is current.
    let before = engine.findings(project.path()).unwrap();
    assert!(
        before.findings.iter().all(|f| !f.stale),
        "{:?}",
        before.findings
    );
    assert_eq!(before.verdict(), Verdict::Findings);

    let report = engine.check(project.path(), None).unwrap();

    assert!(report.not_installed.iter().any(|m| m == "gone"));
    let old = report
        .findings
        .iter()
        .find(|f| f.finding.module == "gone")
        .unwrap();
    assert!(old.stale, "it was not looked at in this check");
    assert!(old.why.unwrap().contains("did not run"), "{:?}", old.why);
    assert_eq!(report.verdict(), Verdict::Quiet);
    // Memory is as it was.
    let after = engine.findings(project.path()).unwrap();
    assert!(
        after
            .findings
            .iter()
            .any(|f| f.finding.module == "gone" && !f.stale)
    );
}

#[test]
#[ignore = "needs Podman and the test image"]
fn what_a_failed_module_said_before_is_to_be_confirmed() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fs::write(project.path().join("a"), "x").unwrap();
    module(data.path(), "broken", IMAGE);
    let file = data.path().join("modules/broken/module.toml");
    let text = fs::read_to_string(&file).unwrap();
    let failing = text.replace("args = [\"echo\",", "args = [\"false\",");
    fs::write(&file, failing).unwrap();
    approve(data.path(), "broken");
    let sha = "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
    remember(data.path(), project.path(), "broken", sha);
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());

    let report = engine.check(project.path(), None).unwrap();

    let old = report
        .findings
        .iter()
        .find(|f| f.finding.module == "broken")
        .unwrap();
    assert!(old.stale);
    assert!(old.why.unwrap().contains("no result"), "{:?}", old.why);
    assert!(matches!(report.verdict(), Verdict::Incomplete(_)));
}

#[test]
#[ignore = "needs Podman and the image of the secrets module"]
fn after_a_real_secrets_check_the_ai_may_read_and_sees_no_secret() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    // Made-up, and put together here so that no scanner takes it for a leak.
    let token = format!("ghp_{}", "u8jzPde0IgxLd6GncfBAepfJBd0Kh8oOOL8d");
    fs::write(
        project.path().join("a.py"),
        format!("x = 1\nKEY = \"{token}\"\n"),
    )
    .unwrap();
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());
    let file = RelPath::from_bytes(b"a.py".to_vec());
    let read = || engine.ai_file(project.path(), &file, 2, 3, &mut Labels::default());
    assert_eq!(read().unwrap_err().code(), "withheld");

    engine.check(project.path(), Some("gitleaks")).unwrap();

    let lines = read().unwrap().lines;
    assert_eq!(lines[0].text, "x = 1");
    assert!(lines.iter().all(|l| !l.text.contains(&token)), "{lines:?}");
}
