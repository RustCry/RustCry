//! What the engine answers stays true when a run fails or another one writes.
//!
//! Memory is written directly, so no container is needed.

#![allow(clippy::unwrap_used)] // test helpers

use rustcry_core::finding::{Finding, Observation, RunStatus, Severity};
use rustcry_core::path::RelPath;
use rustcry_engine::{Channel, Engine, Labels, Source, View};
use rustcry_intake::{Limits, input_digest, rules::RuleSet};
use rustcry_store::{Check, Memory};
use std::{fs, path::Path};
use tempfile::TempDir;

fn module(data: &Path, name: &str) {
    let folder = data.join("modules").join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("module.toml"),
        format!(
            "name = \"{name}\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n[tool]\n\
             image = \"example.com/none@sha256:{}\"\nargs = [\"true\"]\n\
             [limits]\nmemory_mib = 64\ntimeout_seconds = 20\n",
            "0".repeat(64)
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

fn digest_of(data: &Path, project: &Path) -> String {
    let rules = RuleSet::builtin().unwrap();
    let opened = rustcry_intake::open(project, &rules, &Limits::default(), Some(data)).unwrap();
    input_digest(&opened.entries)
}

/// Writes into memory what a run of `name` over the project, as it is now,
/// would leave.
fn remember(data: &Path, project: &Path, name: &str, status: RunStatus, found: &[Observation]) {
    let loaded = rustcry_modules::load_dir(&data.join("modules")).unwrap();
    let module = loaded.modules.iter().find(|m| m.name == name).unwrap();
    let check = Check {
        module: name.to_owned(),
        module_version: Some(1),
        image: None,
        fingerprint: rustcry_modules::fingerprint(data, module),
        input_digest: digest_of(data, project),
        started_ms: 1,
        duration_ms: None,
        status,
        category: None,
        exit_code: None,
        reason: None,
        files: Some(1),
        left_out: 0,
        all_read: false,
    };
    let root = fs::canonicalize(project).unwrap();
    let mut memory = Memory::open(data, &root).unwrap();
    let since = memory.mark().unwrap();
    let started = memory.start_run(&check, since).unwrap();
    memory
        .record_run(started, &check, found, &[], &|_| false)
        .unwrap();
}

/// A run of `module` over the project as it is now, with nothing found.
fn record(data: &Path, project: &Path, module: &rustcry_modules::Module, status: RunStatus) {
    let check = Check {
        module: module.name.clone(),
        module_version: Some(module.version),
        image: None,
        fingerprint: rustcry_modules::fingerprint(data, module),
        input_digest: digest_of(data, project),
        started_ms: 1,
        duration_ms: None,
        status,
        category: None,
        exit_code: None,
        reason: None,
        files: Some(1),
        left_out: 0,
        all_read: false,
    };
    let root = fs::canonicalize(project).unwrap();
    let mut memory = Memory::open(data, &root).unwrap();
    let since = memory.mark().unwrap();
    let started = memory.start_run(&check, since).unwrap();
    memory
        .record_run(started, &check, &[], &[], &|_| false)
        .unwrap();
}

/// A result that names no file.
fn about_the_project(name: &str) -> Observation {
    Observation {
        finding: Finding {
            module: name.to_owned(),
            rule: "r".to_owned(),
            title: "about the whole project".to_owned(),
            severity: Severity::High,
            path: rustcry_core::path::RelPath::root(),
            line: None,
            message: None,
        },
        file_sha256: None,
        anchor: None,
    }
}

/// Whether each result of the folder is current.
fn current(engine: &Engine, project: &Path) -> Vec<bool> {
    let report = engine.findings(project).unwrap();
    report.findings.iter().map(|f| !f.stale).collect()
}

#[test]
fn a_later_failure_does_not_make_an_old_result_current_again() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    fs::write(project.path().join("a"), "one").unwrap();
    module(data.path(), "m");
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());
    let found = [about_the_project("m")];
    remember(
        data.path(),
        project.path(),
        "m",
        RunStatus::Complete,
        &found,
    );
    assert_eq!(current(&engine, project.path()), [true]);

    fs::write(project.path().join("b"), "two").unwrap();
    assert_eq!(current(&engine, project.path()), [false]);

    // A run over the changed project that gives no result says nothing of it.
    remember(data.path(), project.path(), "m", RunStatus::Failed, &[]);
    assert_eq!(current(&engine, project.path()), [false]);

    remember(
        data.path(),
        project.path(),
        "m",
        RunStatus::Complete,
        &found,
    );
    assert_eq!(current(&engine, project.path()), [true]);
}

#[test]
fn a_module_of_the_persons_is_used_only_as_they_approved_it() {
    let data = TempDir::new().unwrap();
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());
    let source = |name: &str| {
        engine
            .modules()
            .unwrap()
            .into_iter()
            .find(|m| m.name == name)
    };
    // Named as a built-in one, and not approved: the built-in one stays.
    let folder = data.path().join("modules/gitleaks");
    fs::create_dir_all(&folder).unwrap();
    let text = format!(
        "name = \"gitleaks\"\nversion = 1\ncapability = \"secrets\"\nlabel = \"x\"\nscope = \"y\"\n[tool]\n\
         image = \"example.com/none@sha256:{}\"\nargs = [\"true\"]\n\
         [limits]\nmemory_mib = 64\ntimeout_seconds = 20\n",
        "0".repeat(64)
    );
    fs::write(folder.join("module.toml"), &text).unwrap();
    assert_eq!(source("gitleaks").unwrap().source, Source::BuiltIn);
    assert!(engine.rejected_modules().unwrap()[0].contains("not approved"));

    let request = engine.module_request("gitleaks").unwrap();
    assert!(request.replaces_built_in);
    for channel in [Channel::Program, Channel::Ai] {
        let refused = engine.approve_module("gitleaks", &request.digest, channel);
        assert_eq!(refused.unwrap_err().code(), "by_the_person");
    }
    engine
        .approve_module("gitleaks", &request.digest, Channel::Terminal)
        .unwrap();
    assert_eq!(source("gitleaks").unwrap().source, Source::ReplacesBuiltIn);

    // Any change asks again, and the old approval is not used for the new file.
    fs::write(
        folder.join("module.toml"),
        text.replace("\"true\"", "\"false\""),
    )
    .unwrap();
    assert_eq!(source("gitleaks").unwrap().source, Source::BuiltIn);
    let stale = engine.approve_module("gitleaks", &request.digest, Channel::Terminal);
    assert_eq!(stale.unwrap_err().code(), "module_changed");

    // No module asks for more than a ceiling, or for no limit at all.
    for memory in ["0", "999999"] {
        let greedy = text.replace("memory_mib = 64", &format!("memory_mib = {memory}"));
        fs::write(folder.join("module.toml"), greedy).unwrap();
        assert!(engine.module_request("gitleaks").is_err(), "{memory}");
    }
}

#[test]
fn a_project_that_holds_the_data_folder_is_not_read() {
    let project = TempDir::new().unwrap();
    let data = project.path().join("planted");
    fs::create_dir_all(&data).unwrap();
    let engine = Engine::new(data, Vec::new());
    let refused = engine.open(project.path(), false);
    assert_eq!(refused.unwrap_err().code(), "data_in_project");
}

#[test]
fn the_ai_sees_how_every_file_is_made_and_no_value() {
    let data = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let root = project.path();
    fs::write(root.join("app.py"), "send(\"ana@example.com\")\nx = 1\n").unwrap();
    fs::write(root.join(".env"), "PORT=made-up-value\n").unwrap();
    fs::write(root.join("people.csv"), "name,city\nAna,made-up-value\n").unwrap();
    fs::write(
        root.join("seed.sql"),
        "create table t (a text);\ninsert into t values ('made-up-value');\n",
    )
    .unwrap();
    fs::write(root.join("server.pem"), "made-up-value\n").unwrap();
    fs::create_dir(root.join(".ssh")).unwrap();
    fs::write(root.join(".ssh/config"), "made-up-value\n").unwrap();
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());
    let read = |file: &str| {
        let file = RelPath::from_bytes(file.as_bytes());
        engine.ai_file(root, &file, 1, 5, &mut Labels::default())
    };
    let why = |file: &str| read(file).unwrap_err().to_string();
    let text = |file: &str| {
        let shown = read(file).unwrap();
        let lines: Vec<String> = shown.lines.into_iter().map(|l| l.text).collect();
        (shown.view, lines.join("\n"))
    };

    assert!(why("app.py").contains("check for secrets first"));
    assert!(why(".ssh/config").contains("logins and keys"));

    // The built-in module's run, as it would be left in memory.
    let module = rustcry_modules::builtin()
        .unwrap()
        .into_iter()
        .find(|m| m.name == "gitleaks")
        .unwrap();
    record(data.path(), root, &module, RunStatus::Complete);

    assert_eq!(
        text("app.py"),
        (View::Code, "send(\"[email_1]\")\nx = 1".to_owned())
    );
    assert_eq!(text(".env"), (View::Settings, "PORT=…".to_owned()));
    assert_eq!(text("people.csv"), (View::Sheet, "name,city\n…".to_owned()));
    let (view, queries) = text("seed.sql");
    assert_eq!(view, View::Queries);
    assert!(queries.starts_with("create table t (a text);\ninsert into t values"));
    assert_eq!(text("server.pem").0, View::Key);
    for file in [".env", "people.csv", "seed.sql", "server.pem"] {
        assert!(!text(file).1.contains("made-up-value"), "{file}");
    }
    assert!(read("missing.py").is_err());

    // Any change: it has not seen the files as they are now.
    fs::write(root.join("app.py"), "x = 2\n").unwrap();
    assert!(why("app.py").contains("check for secrets first"));
    record(data.path(), root, &module, RunStatus::Partial);
    assert!(why("app.py").contains("check for secrets first"));
}

#[test]
fn status_does_not_count_an_ai_suspicion_as_a_scanner_run() {
    use rustcry_engine::{Confidence, NextStep, Suspicion};

    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let engine = Engine::new(data.path().into(), Vec::new());
    let path = project.path();
    let file = RelPath::from_bytes("app.txt");
    fs::write(path.join("app.txt"), "example.com\n").unwrap();
    engine.ai_saw(path, &[(file.clone(), 1, 1)]).unwrap();
    engine
        .suspect(
            path,
            &Suspicion {
                file: &file,
                line: 1,
                cwe: 20,
                title: "Check input validation",
                impact: "Unexpected input may be accepted",
                confirm: "Review the input rules",
                change: "Apply the input rules consistently",
                severity: Severity::Medium,
                confidence: Confidence::Low,
            },
        )
        .unwrap();

    let status = engine.status(path).unwrap();
    assert_eq!(status.suspicions, 1);
    assert!(!status.checked);
    assert_eq!(status.next, NextStep::Check);
    assert!(engine.resume_whole(path).unwrap().runs.is_empty());
}

#[test]
fn every_place_counts_two_reports_of_one_thing_as_one() {
    let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (data, root) = (data.path(), project.path());
    fs::write(root.join("app.py"), "debug = True\n").unwrap();
    module(data, "scanner");
    let rules = RuleSet::builtin().unwrap();
    let opened = rustcry_intake::open(root, &rules, &Limits::default(), Some(data)).unwrap();
    let sha256 = opened.entries.iter().find_map(|e| e.sha256.clone());
    let said = |message: &str| Observation {
        finding: Finding {
            module: "scanner".into(),
            rule: "debug".into(),
            title: "Debug is on".into(),
            severity: Severity::High,
            path: RelPath::from_bytes("app.py"),
            line: Some(1),
            message: Some(message.into()),
        },
        file_sha256: sha256.clone(),
        anchor: None,
    };
    remember(
        data,
        root,
        "scanner",
        RunStatus::Complete,
        &[said("one way to say it"), said("another way")],
    );

    let engine = Engine::new(data.to_path_buf(), Vec::new());
    let report = engine.findings(root).unwrap();
    assert_eq!((report.findings.len(), report.causes()), (2, 1));
    let status = engine.status(root).unwrap();
    assert_eq!((status.tools, status.high), (1, 1));
    let results = engine.resume_whole(root).unwrap().results;
    assert_eq!(results.open + results.to_confirm, 1, "{results:?}");
}
