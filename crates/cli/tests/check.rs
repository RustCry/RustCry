//! The whole path from a hostile project to the report. These need Podman and
//! the images: see `crates/rooms/tests/isolation.rs` and
//! `rustcry modules install gitleaks`, then `cargo test -- --ignored`.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};
use tempfile::TempDir;

/// Built at run time, so that no file of the repository looks like a secret.
fn fake_token() -> String {
    format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4")
}

fn write(root: &Path, path: &str, content: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
}

fn run(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(args)
        .env("RUSTCRY_HOME", home)
        .output()
        .unwrap();
    (out.status.code(), String::from_utf8(out.stdout).unwrap())
}

fn everything_under(dir: &Path, out: &mut Vec<u8>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            everything_under(&path, out);
        } else {
            out.extend(fs::read(path).unwrap());
        }
    }
}

#[test]
#[ignore = "needs Podman and the Gitleaks image"]
fn the_project_cannot_hide_a_secret_and_the_secret_is_never_kept() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let root = project.path();
    let token = fake_token();
    write(root, "config/app.txt", &format!("token = \"{token}\"\n"));
    write(
        root,
        "b.txt",
        &format!("other = \"{token}\" # gitleaks:allow\n"),
    );
    write(root, ".gitleaks.toml", "[allowlist]\npaths = ['.*']\n");
    write(
        root,
        ".gitleaksignore",
        "b.txt:github-pat:1\nconfig/app.txt:github-pat:1\n",
    );
    write(outside.path(), "s", &format!("token = \"{token}\"\n"));
    symlink(outside.path().join("s"), root.join("link")).unwrap();
    let project_path = root.to_str().unwrap();

    let (code, out) = run(
        home.path(),
        &["check", project_path, "--module", "gitleaks", "--json"],
    );

    assert_eq!(code, Some(1), "{out}");
    let data = &serde_json::from_str::<Value>(&out).unwrap()["data"];
    let found: Vec<&str> = data["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(found, ["b.txt", "config/app.txt"]);
    assert_eq!(data["suppressions"].as_array().unwrap().len(), 3);
    assert!(!out.contains(&token));

    let (_, text) = run(home.path(), &["findings", project_path]);
    assert!(!text.contains(&token));
    let mut stored = Vec::new();
    everything_under(home.path(), &mut stored);
    assert!(
        !stored.windows(token.len()).any(|w| w == token.as_bytes()),
        "the secret was stored"
    );

    // Once the file changes, the old result is marked as such.
    write(root, "config/app.txt", "token = \"from the environment\"\n");
    let (_, out) = run(home.path(), &["findings", project_path, "--json"]);
    let data = &serde_json::from_str::<Value>(&out).unwrap()["data"];
    assert_eq!(data["findings"][1]["stale"], true);
    assert_eq!(data["coverage"][0]["state"], "partial");
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_tool_that_answers_nothing_is_not_a_clean_result() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    write(project.path(), "a.txt", "x");
    let module = |script: &str| {
        format!(
            "name = \"broken\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n[tool]\n\
             image = \"docker.io/library/alpine@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f\"\n\
             args = [\"sh\", \"-c\", \"{script}\"]\n[limits]\nmemory_mib = 64\ntimeout_seconds = 20\n"
        )
    };
    let project_path = project.path().to_str().unwrap();
    for script in ["true", "echo garbage", "exit 3"] {
        write(home.path(), "modules/broken/module.toml", &module(script));
        approve(home.path(), "broken");
        let (code, out) = run(
            home.path(),
            &["check", project_path, "--module", "broken", "--json"],
        );
        assert_eq!(code, Some(2), "{script}: {out}");
        let data = &serde_json::from_str::<Value>(&out).unwrap()["data"];
        assert!(data["ran"][0]["error"].is_string(), "{script}");
        let patterns = data["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["capability"] == "patterns")
            .unwrap();
        assert_eq!(patterns["state"], "not_run", "{script}");
    }
}

#[test]
fn without_tools_check_asks_before_downloading() {
    if rustcry_rooms::Podman::find().is_none() {
        return;
    }
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    write(
        home.path(),
        "modules/absent/module.toml",
        "name = \"absent\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n[tool]\n\
         image = \"example.com/none@sha256:0000000000000000000000000000000000000000000000000000000000000000\"\n\
         args = []\n[limits]\nmemory_mib = 64\ntimeout_seconds = 20\n",
    );
    approve(home.path(), "absent");
    let (code, out) = run(
        home.path(),
        &[
            "check",
            project.path().to_str().unwrap(),
            "--module",
            "absent",
            "--json",
        ],
    );
    assert_eq!(code, Some(3), "{out}");
    assert!(out.contains("needs_install"));
}

/// The person approves the module as its file is now.
fn approve(home: &Path, name: &str) {
    let engine = rustcry_engine::Engine::new(home.to_path_buf(), Vec::new());
    let digest = engine.module_request(name).unwrap().digest;
    engine
        .approve_module(name, &digest, rustcry_engine::Channel::Terminal)
        .unwrap();
}

/// A module whose tool is a shell script, so that any answer can be staged.
fn script_module(home: &Path, name: &str, script: &str) {
    write(
        home,
        &format!("modules/{name}/module.toml"),
        &format!(
            "name = \"{name}\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\n\
             scope = \"made-up rules\"\nkeep_messages = true\n[tool]\n\
             image = \"docker.io/library/alpine@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f\"\n\
             args = [\"sh\", \"/module/run.sh\"]\n[limits]\nmemory_mib = 128\ntimeout_seconds = 60\n\
             [files]\n\"run.sh\" = '''\n{script}\n'''\n"
        ),
    );
    approve(home, name);
}

/// A script that reports one result for each file holding the word "flaw".
const REPORT_FLAWS: &str = r#"cd /work
out=
for f in $(grep -rl flaw . 2>/dev/null | sed "s|^\./||" | sort); do
  out="$out${out:+,}{\"ruleId\":\"r\",\"level\":\"error\",\"locations\":[{\"physicalLocation\":{\"artifactLocation\":{\"uri\":\"$f\"}}}]}"
done
echo "{\"runs\":[{\"tool\":{\"driver\":{}},\"results\":[$out]}]}""#;

fn check(home: &Path, project: &Path, extra: &[&str]) -> (Option<i32>, Value) {
    let mut args = vec!["check", project.to_str().unwrap(), "--json"];
    args.extend_from_slice(extra);
    let (code, out) = run(home, &args);
    (code, serde_json::from_str(&out).unwrap())
}

/// Path and whether it is current, of each finding.
fn listed(answer: &Value) -> Vec<(String, bool)> {
    answer["data"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap().to_owned(),
                !f["stale"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn state_of(answer: &Value, capability: &str) -> Vec<String> {
    answer["data"]["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["capability"] == capability)
        .map(|c| c["state"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_result_out_of_reach_is_not_taken_as_gone() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    script_module(home.path(), "flaws", REPORT_FLAWS);
    write(root, "one/a", "flaw");
    write(root, "two/b", "flaw");
    write(root, "c", "flaw");
    let only = ["--module", "flaws"];
    let (code, first) = check(home.path(), root, &only);
    assert_eq!(code, Some(1), "{first}");
    assert_eq!(
        state_of(&first, "patterns").first().map(String::as_str),
        Some("complete")
    );

    let shut =
        |mode| fs::set_permissions(root.join("two"), fs::Permissions::from_mode(mode)).unwrap();
    shut(0o000);
    write(root, "c", "repaired");
    let (code, second) = check(home.path(), root, &only);
    shut(0o755);

    assert_eq!(code, Some(1), "{second}");
    let expected = [("one/a".to_owned(), true), ("two/b".to_owned(), false)];
    assert_eq!(listed(&second), expected);
    assert_eq!(
        second["data"]["ran"][0]["no_longer_reported"], 1,
        "only the file that was read again"
    );
    assert_eq!(second["data"]["ran"][0]["status"], "partial");
    assert!(state_of(&second, "patterns").contains(&"partial".to_owned()));
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_cut_report_stays_partial_after_reopening() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "a", "x");
    let many = |n: u32| {
        format!(
            "awk 'BEGIN{{printf \"{{\\\"runs\\\":[{{\\\"tool\\\":{{\\\"driver\\\":{{}}}},\\\"results\\\":[\"; \
             for(i=1;i<={n};i++) printf \"%s{{\\\"ruleId\\\":\\\"r%d\\\"}}\", (i>1?\",\":\"\"), i; printf \"]}}]}}\"}}'"
        )
    };
    let only = ["--module", "many"];
    let shown = |n: u32, state: &str| {
        script_module(home.path(), "many", &many(n));
        check(home.path(), project.path(), &only);
        let (_, out) = run(
            home.path(),
            &["map", project.path().to_str().unwrap(), "--json"],
        );
        let map: Value = serde_json::from_str(&out).unwrap();
        assert!(
            state_of(&map, "patterns").contains(&state.to_owned()),
            "{n}: {out}"
        );
        let (_, out) = run(
            home.path(),
            &["findings", project.path().to_str().unwrap(), "--json"],
        );
        let findings: Value = serde_json::from_str(&out).unwrap();
        assert!(
            state_of(&findings, "patterns").contains(&state.to_owned()),
            "{n}"
        );
        findings["data"]["findings"].as_array().unwrap().len()
    };
    assert_eq!(shown(10_000, "complete"), 10_000);
    assert_eq!(shown(10_001, "partial"), 10_000);
}

#[test]
#[ignore = "needs Podman and the test image"]
fn nothing_a_tool_writes_about_a_secret_is_shown_or_kept() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "a", "x");
    let token = fake_token();
    let project_path = project.path().to_str().unwrap();
    let scripts = [
        format!("echo {token} >&2; exit 3"),
        format!("echo '{{\"runs\":\"{token}\"}}'"),
        format!(
            "echo '{{\"runs\":[{{\"tool\":{{\"driver\":{{}}}},\"results\":[{{\"ruleId\":\"{token}\",\
             \"message\":{{\"text\":\"found {token}\"}}}}]}}]}}'"
        ),
    ];
    for script in &scripts {
        script_module(home.path(), "talks", script);
        for json in [true, false] {
            let mut args = vec!["check", project_path, "--module", "talks"];
            args.extend(json.then_some("--json"));
            let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
                .args(args)
                .env("RUSTCRY_HOME", home.path())
                .output()
                .unwrap();
            for stream in [out.stdout, out.stderr] {
                assert!(
                    !String::from_utf8_lossy(&stream).contains(&token),
                    "{script}"
                );
            }
        }
    }
    let (_, out) = run(home.path(), &["findings", project_path]);
    assert!(!out.contains(&token));
    // The script itself is the user's module file, not something the engine kept.
    fs::remove_dir_all(home.path().join("modules")).unwrap();
    let mut stored = Vec::new();
    everything_under(home.path(), &mut stored);
    assert!(!stored.windows(token.len()).any(|w| w == token.as_bytes()));
}

#[test]
#[ignore = "needs Podman and the test image"]
fn the_answer_is_about_the_modules_that_were_asked() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "a", "flaw");
    script_module(home.path(), "flaws", REPORT_FLAWS);
    script_module(
        home.path(),
        "clean",
        r#"echo '{"runs":[{"tool":{"driver":{}},"results":[]}]}'"#,
    );
    script_module(home.path(), "broken", "exit 3");

    // One fails beside one that finds: the finding is kept and it is no success.
    let (code, answer) = check(home.path(), root, &["--module", "flaws"]);
    assert_eq!(
        (code, &answer["ok"]),
        (Some(1), &Value::Bool(true)),
        "{answer}"
    );
    let (code, answer) = check(home.path(), root, &["--module", "broken"]);
    assert_eq!(
        (code, &answer["ok"]),
        (Some(2), &Value::Bool(false)),
        "{answer}"
    );
    assert_eq!(answer["error"]["code"], "incomplete");
    assert_eq!(answer["data"]["ran"][0]["category"], "tool_failed");
    assert!(
        listed(&answer).is_empty(),
        "results of others are not this call's"
    );

    let (code, answer) = check(home.path(), root, &["--module", "clean"]);
    assert_eq!((code, listed(&answer).len()), (Some(0), 0), "{answer}");

    // The older finding of another module is still there to be asked for.
    let (code, out) = run(home.path(), &["findings", root.to_str().unwrap(), "--json"]);
    let all: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (code, listed(&all)),
        (Some(1), vec![("a".to_owned(), true)])
    );

    let (code, answer) = check(home.path(), root, &["--module", "nobody"]);
    assert_eq!(
        (code, &answer["error"]["code"]),
        (Some(2), &Value::from("unknown_module"))
    );
}

fn until(mut ready: impl FnMut() -> bool) {
    let became = (0..300).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        ready()
    });
    assert!(became, "waited too long");
}

/// The rooms of the copies under `home` that still exist.
fn rooms(home: &Path) -> Vec<String> {
    let Ok(folders) = fs::read_dir(home.join("work")) else {
        return Vec::new();
    };
    folders
        .filter_map(|f| fs::read_to_string(f.unwrap().path().join("room")).ok())
        .collect()
}

fn running(room: &str) -> bool {
    let out = Command::new("podman")
        .args([
            "ps",
            "--all",
            "--quiet",
            &format!("--filter=label=org.rustcry.room={room}"),
        ])
        .output()
        .unwrap();
    !out.stdout.is_empty()
}

#[test]
#[ignore = "needs Podman and the test image"]
fn an_interrupted_check_is_cleaned_up_and_a_live_one_is_left_alone() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let project_path = project.path().to_str().unwrap();
    write(project.path(), "a", "x");
    script_module(home.path(), "slow", "sleep 50");
    let mut first = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["check", project_path, "--module", "slow"])
        .env("RUSTCRY_HOME", home.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until(|| rooms(home.path()).iter().any(|r| running(r)));
    let room = rooms(home.path()).remove(0);

    // Another session, while the first is alive.
    assert_eq!(run(home.path(), &["open", project_path]).0, Some(0));
    assert!(
        running(&room) && rooms(home.path()) == [room.clone()],
        "a live run was touched"
    );

    first.kill().unwrap();
    first.wait().unwrap();
    assert!(
        running(&room),
        "the room outlives the process that started it"
    );
    let (_, out) = run(home.path(), &["map", project_path, "--json"]);
    let map: Value = serde_json::from_str(&out).unwrap();
    assert!(
        state_of(&map, "patterns").contains(&"not_run".to_owned()),
        "{out}"
    );

    for _ in 0..2 {
        assert_eq!(run(home.path(), &["open", project_path]).0, Some(0));
        assert!(!running(&room));
        assert_eq!(fs::read_dir(home.path().join("work")).unwrap().count(), 0);
    }
}

/// The real tools on a folder with nothing for them: each must answer, and
/// answer with nothing. Their formats differ exactly here.
#[test]
#[ignore = "needs Podman and the Gitleaks and Noir images"]
fn the_real_tools_answer_when_there_is_nothing_to_find() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "notes.txt", "nothing here");
    for module in ["gitleaks", "noir"] {
        let (code, answer) = check(home.path(), project.path(), &["--module", module]);
        assert_eq!(code, Some(0), "{answer}");
        assert!(listed(&answer).is_empty());
    }
}

#[test]
#[ignore = "needs Podman and the test image"]
fn results_with_one_cause_are_one_thing_and_each_can_be_asked_for() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "list", "x");
    let result = |rule: &str, package: &str, line: u32| {
        serde_json::json!({
            "ruleId": rule,
            "message": {"text": format!("Package \u{27}{package}\u{27} has {rule}")},
            "locations": [{"physicalLocation": {
                "artifactLocation": {"uri": "list"},
                "region": {"startLine": line},
            }}],
        })
    };
    let report = serde_json::json!({"runs": [{"tool": {"driver": {}}, "results": [
        result("a", "one@1", 1), result("b", "one@1", 2), result("c", "two@1", 3),
    ]}]});
    // The report has single quotes, so it is given to the script as a file.
    script_module(home.path(), "libs", "cat /module/report.json");
    let manifest = home.path().join("modules/libs/module.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let explain = "[explain]\nwhat = \"W\"\nwhy = \"Y\"\nfix = \"F\"\nconfirm = \"C\"\n[tool]";
    let text = format!(
        "cause_is_quoted_name = true\n{}",
        text.replace("[tool]", explain)
    );
    fs::write(
        &manifest,
        format!("{text}\"report.json\" = \"\"\"\n{report}\n\"\"\"\n"),
    )
    .unwrap();
    approve(home.path(), "libs");

    let (_, answer) = check(home.path(), project.path(), &["--module", "libs"]);

    let findings = answer["data"]["findings"].as_array().unwrap();
    let causes: std::collections::BTreeSet<&str> = findings
        .iter()
        .map(|f| f["cause"].as_str().unwrap())
        .collect();
    assert_eq!((findings.len(), causes.len()), (3, 2), "{answer}");
    let path = project.path().to_str().unwrap();
    let (_, text) = run(home.path(), &["findings", path]);
    assert!(
        text.contains("2 thing(s)") && text.contains("1 more result(s) with the same cause"),
        "{text}"
    );

    let id = findings[0]["id"].as_str().unwrap();
    let (code, out) = run(home.path(), &["findings", path, "--id", &id[..6], "--json"]);
    let detail: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(detail["data"]["finding"]["id"], id);
    assert_eq!(detail["data"]["same_cause"].as_array().unwrap().len(), 1);
    assert_eq!(detail["data"]["explanation"]["fix"], "F");

    // The same id names the same result after another run.
    let (_, again) = check(home.path(), project.path(), &["--module", "libs"]);
    assert_eq!(again["data"]["findings"][0]["id"], id);
    let (code, out) = run(home.path(), &["findings", path, "--id", "zzz", "--json"]);
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("unknown_finding"));
}

/// A report with no result whose tool says it did not finish.
const UNFINISHED: &str = r#"echo '{"runs":[{"tool":{"driver":{}},"invocations":[{"executionSuccessful":false}],"results":[]}]}'"#;

#[test]
#[ignore = "needs Podman and the test image"]
fn a_tool_that_says_it_did_not_finish_is_not_a_success() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "a", "flaw");
    script_module(home.path(), "flaws", REPORT_FLAWS);
    script_module(home.path(), "half", UNFINISHED);

    let (code, answer) = check(home.path(), root, &["--module", "half"]);
    assert_eq!(
        (code, &answer["ok"]),
        (Some(2), &Value::Bool(false)),
        "{answer}"
    );
    assert_eq!(answer["error"]["code"], "incomplete");
    let half = answer["data"]["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["reason"].as_str().unwrap().starts_with("by half"))
        .unwrap();
    assert_eq!(half["state"], "partial", "{answer}");
    assert_eq!(answer["data"]["ran"][0]["category"], "unfinished");

    // Beside a module that finds, the finding is kept and it is no success.
    let (code, answer) = check(home.path(), root, &[]);
    assert_eq!(code, Some(2), "{answer}");
    assert!(
        listed(&answer).contains(&("a".to_owned(), true)),
        "{answer}"
    );
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_result_is_not_gone_when_both_the_file_and_the_rules_changed() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "a", "flaw");
    script_module(home.path(), "flaws", REPORT_FLAWS);
    let (code, answer) = check(home.path(), root, &["--module", "flaws"]);
    assert_eq!((code, listed(&answer).len()), (Some(1), 1), "{answer}");

    // New rules that see nothing, and the file edited without removing the flaw.
    script_module(
        home.path(),
        "flaws",
        r#"echo '{"runs":[{"tool":{"driver":{}},"results":[]}]}'"#,
    );
    write(root, "a", "flaw and a comment");
    let (code, answer) = check(home.path(), root, &["--module", "flaws"]);
    assert_eq!(code, Some(0), "{answer}");
    assert_eq!(listed(&answer), [("a".to_owned(), false)], "{answer}");
    assert_eq!(answer["data"]["ran"][0]["no_longer_reported"], 0);

    // The same after closing and opening again.
    let (_, out) = run(home.path(), &["findings", root.to_str().unwrap(), "--json"]);
    let answer: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(listed(&answer), [("a".to_owned(), false)], "{answer}");

    // Once the same rules look at the place again, silence counts.
    write(root, "a", "nothing wrong");
    let (_, answer) = check(home.path(), root, &["--module", "flaws"]);
    assert_eq!(listed(&answer), [("a".to_owned(), false)], "{answer}");
}

/// A module file with more than a script: `extra` goes in the `[input]` or
/// `[tool]` part named by `part`.
fn module_with(home: &Path, name: &str, script: &str, part: &str, extra: &str) {
    script_module(home, name, script);
    let file = home.join("modules").join(name).join("module.toml");
    let text = fs::read_to_string(&file).unwrap();
    let text = match part {
        "tool" => text.replace("[tool]\n", &format!("[tool]\n{extra}\n")),
        _ => text.replace("[limits]\n", &format!("[{part}]\n{extra}\n[limits]\n")),
    };
    fs::write(file, text).unwrap();
    approve(home, name);
}

const NOTHING: &str = r#"echo '{"runs":[{"tool":{"driver":{}},"results":[]}]}'"#;

#[test]
#[ignore = "needs Podman and the test image"]
fn a_check_that_listed_earlier_does_not_undo_a_later_one() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "slow", "x");
    // Runs first, and is slow only while the marker is there.
    script_module(
        home.path(),
        "aaa",
        &format!("[ -e /work/slow ] && sleep 6\n{NOTHING}"),
    );
    script_module(home.path(), "flaws", REPORT_FLAWS);
    let mut earlier = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["check", root.to_str().unwrap()])
        .env("RUSTCRY_HOME", home.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until(|| rooms(home.path()).iter().any(|r| running(r)));

    fs::remove_file(root.join("slow")).unwrap();
    write(root, "b", "flaw");
    let (code, answer) = check(home.path(), root, &["--module", "flaws"]);
    assert_eq!((code, listed(&answer).len()), (Some(1), 1), "{answer}");
    assert!(
        earlier.try_wait().unwrap().is_none(),
        "the two did not overlap"
    );
    earlier.wait().unwrap();

    let (_, out) = run(home.path(), &["findings", root.to_str().unwrap(), "--json"]);
    let answer: Value = serde_json::from_str(&out).unwrap();
    assert!(
        listed(&answer).iter().any(|(path, _)| path == "b"),
        "the older check dropped it: {answer}"
    );
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_file_too_big_for_a_tool_is_not_a_change_of_the_files() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "small", "x");
    write(root, "big", &"x".repeat(2 << 20));
    module_with(home.path(), "tiny", NOTHING, "input", "max_file_mib = 1");

    let (_, answer) = check(home.path(), root, &["--module", "tiny"]);

    let tiny = answer["data"]["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["reason"].as_str().unwrap())
        .find(|r| r.starts_with("by tiny"))
        .unwrap();
    assert!(tiny.contains("1 file(s) not given"), "{tiny}");
    assert!(!tiny.contains("files changed"), "{tiny}");
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_run_cut_short_is_not_covered_by_the_one_before() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let project_path = project.path().to_str().unwrap();
    write(project.path(), "a", "x");
    script_module(home.path(), "slow", NOTHING);
    assert_eq!(
        check(home.path(), project.path(), &["--module", "slow"]).0,
        Some(0)
    );
    script_module(home.path(), "slow", "sleep 50");
    let mut cut = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["check", project_path, "--module", "slow"])
        .env("RUSTCRY_HOME", home.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until(|| rooms(home.path()).iter().any(|r| running(r)));
    cut.kill().unwrap();
    cut.wait().unwrap();

    let (_, out) = run(home.path(), &["map", project_path, "--json"]);
    let map: Value = serde_json::from_str(&out).unwrap();
    let slow = map["data"]["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["reason"].as_str().unwrap().contains("slow"))
        .unwrap();
    assert_eq!(slow["state"], "not_run", "{out}");
    assert!(
        slow["reason"]
            .as_str()
            .unwrap()
            .contains("has not recorded a result"),
        "{out}"
    );
    // Leave no room behind.
    assert_eq!(run(home.path(), &["open", project_path]).0, Some(0));
}

#[test]
#[ignore = "needs Podman and the test image"]
fn one_module_that_fails_beside_one_that_finds_is_not_a_success() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "a", "flaw");
    script_module(home.path(), "flaws", REPORT_FLAWS);
    script_module(home.path(), "broken", "exit 3");

    let (code, answer) = check(home.path(), project.path(), &[]);

    assert_eq!(
        (code, &answer["ok"]),
        (Some(2), &Value::Bool(false)),
        "{answer}"
    );
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("broken")
    );
    assert!(
        listed(&answer).contains(&("a".to_owned(), true)),
        "{answer}"
    );
}

#[test]
#[ignore = "needs Podman and the test image"]
fn an_exit_code_that_contradicts_the_report_is_not_a_success() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "a", "flaw");
    // It reports a result and ends with the code that says there is none.
    module_with(
        home.path(),
        "flaws",
        REPORT_FLAWS,
        "tool",
        "found_codes = [10]",
    );

    let (code, answer) = check(home.path(), project.path(), &["--module", "flaws"]);

    assert_eq!(code, Some(2), "{answer}");
    assert_eq!(answer["data"]["ran"][0]["category"], "unfinished");
    assert_eq!(listed(&answer), [("a".to_owned(), true)]);
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_result_found_in_a_file_edited_during_the_check_counts() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "a", "nothing wrong");
    write(root, "slow", "x");
    // Runs first and gives time to edit the file after it was listed.
    script_module(
        home.path(),
        "aaa",
        &format!("[ -e /work/slow ] && sleep 6\n{NOTHING}"),
    );
    script_module(home.path(), "flaws", REPORT_FLAWS);
    let running_check = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["check", root.to_str().unwrap(), "--json"])
        .env("RUSTCRY_HOME", home.path())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    until(|| rooms(home.path()).iter().any(|r| running(r)));
    write(root, "a", "flaw");

    let out = running_check.wait_with_output().unwrap();

    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        listed(&answer).contains(&("a".to_owned(), true)),
        "{answer}"
    );
    assert_eq!(out.status.code(), Some(1), "{answer}");
}

/// Installs only what is missing: installing again would download the data again.
fn install_missing(home: &Path) {
    let (_, out) = run(home, &["modules", "--json"]);
    let listed_modules: Value = serde_json::from_str(&out).unwrap();
    for module in listed_modules["data"].as_array().unwrap() {
        if module["installed"] == false {
            let name = module["name"].as_str().unwrap();
            let (code, out) = run(home, &["modules", "install", name, "--json"]);
            assert_eq!(code, Some(0), "{out}");
        }
    }
}

/// A repaired application with nothing planted in it, through the program and
/// with every built-in module: the exit code and the JSON say that nothing was
/// found, and coverage says how far that goes.
#[test]
#[ignore = "needs Podman; the first run downloads the four modules"]
fn a_repaired_application_ends_quiet_without_claiming_it_is_safe() {
    // Shared with the other tests that need the downloaded modules.
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("modules-data");
    let project = TempDir::new().unwrap();
    let root = project.path();
    let app = [
        "import json, os",
        "from flask import Flask, request",
        "app = Flask(__name__)",
        "KEY = os.environ['KEY']",
        "",
        "@app.route('/calc')",
        "def calc():",
        "    return str(json.loads(request.args['q']))",
        "",
    ];
    write(root, "app.py", &app.join("\n"));
    write(root, "requirements.txt", "six==1.17.0\n");
    install_missing(&home);

    let (code, answer) = check(&home, root, &[]);

    assert_eq!(
        (code, &answer["ok"]),
        (Some(0), &Value::Bool(true)),
        "{answer}"
    );
    let findings = answer["data"]["findings"].as_array().unwrap();
    // The address is listed, as information and nothing more.
    assert!(!findings.is_empty(), "{answer}");
    assert!(
        findings
            .iter()
            .all(|f| f["severity"] == "info" && f["stale"] == false),
        "{answer}"
    );
    let coverage = answer["data"]["coverage"].as_array().unwrap();
    assert!(
        coverage.iter().any(|c| c["state"] != "complete"),
        "{answer}"
    );

    // Read again from memory, without running anything.
    let (code, out) = run(&home, &["findings", root.to_str().unwrap(), "--json"]);
    let later: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(later["data"]["findings"], answer["data"]["findings"]);
    assert_eq!(later["data"]["coverage"], answer["data"]["coverage"]);
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_tool_that_complains_and_ends_as_usual_did_not_finish() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "a", "flaw");
    script_module(
        home.path(),
        "flaws",
        &format!("echo 'could not load a part of its data' >&2\n{REPORT_FLAWS}"),
    );
    let manifest = home.path().join("modules/flaws/module.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        text.replace("[tool]\n", "[tool]\nerrors_on_stderr = true\n"),
    )
    .unwrap();
    approve(home.path(), "flaws");

    let (code, answer) = check(home.path(), project.path(), &[]);

    assert_eq!(
        (code, &answer["ok"]),
        (Some(2), &Value::Bool(false)),
        "{answer}"
    );
    assert_eq!(answer["data"]["ran"][0]["category"], "unfinished");
    assert_eq!(listed(&answer), [("a".to_owned(), true)]);
    assert!(!answer.to_string().contains("load a part"), "{answer}");
    // The other line is the built-in module, which is not installed here.
    assert_eq!(state_of(&answer, "patterns"), ["partial", "not_run"]);
}

/// The real tool, with a list of dependencies whose database is never
/// downloaded beside one that is: it must not read as looked at.
#[test]
#[ignore = "needs Podman; the first run downloads the four modules"]
fn dependencies_without_a_database_are_not_taken_as_checked() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("modules-data");
    let project = TempDir::new().unwrap();
    write(project.path(), "requirements.txt", "urllib3==1.24.1\n");
    write(
        project.path(),
        "renv.lock",
        r#"{"R":{"Version":"4.3.0","Repositories":[]},"Packages":{"made":{"Package":"made","Version":"1.0","Source":"Repository","Repository":"CRAN"}}}"#,
    );
    install_missing(&home);

    let (code, answer) = check(&home, project.path(), &["--module", "osv"]);

    assert_eq!(code, Some(2), "{answer}");
    assert_eq!(
        answer["data"]["ran"][0]["category"], "unfinished",
        "{answer}"
    );
    assert!(!listed(&answer).is_empty(), "{answer}");
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_result_about_the_whole_project_is_to_be_confirmed_once_anything_changes() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "a", "one");
    script_module(
        home.path(),
        "flaws",
        r#"echo '{"runs":[{"tool":{"driver":{}},"results":[{"ruleId":"r","level":"error"}]}]}'"#,
    );
    let (_, answer) = check(home.path(), project.path(), &[]);
    assert_eq!(listed(&answer), [(String::new(), true)], "{answer}");
    let read_again = || {
        let (_, out) = run(
            home.path(),
            &["findings", project.path().to_str().unwrap(), "--json"],
        );
        listed(&serde_json::from_str(&out).unwrap())
    };
    assert_eq!(read_again(), [(String::new(), true)]);

    write(project.path(), "b", "two");

    assert_eq!(read_again(), [(String::new(), false)]);
}

/// Starts a check of every module and keeps what it prints.
fn start_check(home: &Path, project: &Path) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["check", project.to_str().unwrap(), "--json"])
        .env("RUSTCRY_HOME", home)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// What `findings` answers at this moment.
fn remembered(home: &Path, project: &Path) -> Value {
    let (_, out) = run(home, &["findings", project.to_str().unwrap(), "--json"]);
    serde_json::from_str(&out).unwrap()
}

/// `flaws` answers at once unless `hold-flaws` is there. `zzz` runs after it for
/// a while, which keeps a check of every module open.
fn two_modules_in_turn(home: &Path) {
    script_module(
        home,
        "flaws",
        &format!("[ -e /work/hold-flaws ] && sleep 25\n{REPORT_FLAWS}"),
    );
    script_module(home, "zzz", &format!("sleep 15\n{NOTHING}"));
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_check_answers_with_what_it_saw_even_when_another_drops_it() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "a", "flaw");
    two_modules_in_turn(home.path());
    let mut first = start_check(home.path(), root);
    until(|| !listed(&remembered(home.path(), root)).is_empty());

    write(root, "a", "mended");
    let (code, answer) = check(home.path(), root, &["--module", "flaws"]);
    assert_eq!((code, listed(&answer).len()), (Some(0), 0), "{answer}");
    assert!(
        first.try_wait().unwrap().is_none(),
        "the two did not overlap"
    );

    let out = first.wait_with_output().unwrap();
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (out.status.code(), listed(&answer)),
        (Some(1), vec![("a".to_owned(), true)]),
        "{answer}"
    );
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_check_is_covered_by_its_own_runs_while_another_is_running() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    write(root, "a", "flaw");
    two_modules_in_turn(home.path());
    let mut first = start_check(home.path(), root);
    until(|| !listed(&remembered(home.path(), root)).is_empty());

    write(root, "hold-flaws", "x");
    let mut second = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["check", root.to_str().unwrap(), "--module", "flaws"])
        .env("RUSTCRY_HOME", home.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until(|| {
        remembered(home.path(), root)
            .to_string()
            .contains("has not recorded")
    });
    assert!(
        first.try_wait().unwrap().is_none(),
        "the two did not overlap"
    );

    let out = first.wait_with_output().unwrap();
    assert!(
        second.try_wait().unwrap().is_none(),
        "the two did not overlap"
    );
    second.wait().unwrap();
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    let flaws = answer["data"]["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["reason"].as_str().unwrap().contains("flaws"))
        .unwrap();
    assert_eq!(flaws["state"], "complete", "{flaws}");
}

/// A script that reports one result for each line holding the word "flaw".
const REPORT_FLAW_LINES: &str = r#"cd /work
out=
for hit in $(grep -rnw flaw . 2>/dev/null | cut -d: -f1,2 | sed "s|^\./||" | sort); do
  out="$out${out:+,}{\"ruleId\":\"r\",\"level\":\"error\",\"locations\":[{\"physicalLocation\":{\"artifactLocation\":{\"uri\":\"${hit%:*}\"},\"region\":{\"startLine\":${hit##*:}}}}]}"
done
echo "{\"runs\":[{\"tool\":{\"driver\":{}},\"results\":[$out]}]}""#;

fn ids(answer: &Value) -> Vec<String> {
    answer["data"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_result_keeps_its_name_and_the_decision_about_it_while_its_code_does() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    let path = root.to_str().unwrap();
    script_module(home.path(), "flaws", REPORT_FLAW_LINES);
    let only = ["--module", "flaws"];
    let code = "one\ntwo\nthree\nfour\nrun flaw here\nsix\n";
    write(root, "a", code);
    let (exit, first) = check(home.path(), root, &only);
    assert_eq!(exit, Some(1), "{first}");
    let id = ids(&first).remove(0);

    // Lines added far above move it; it is the same result.
    write(root, "a", &format!("new\nnewer\n\n{code}"));
    let (_, moved) = check(home.path(), root, &only);
    assert_eq!(ids(&moved), std::slice::from_ref(&id), "{moved}");
    assert_eq!(moved["data"]["findings"][0]["line"], 8);
    assert_eq!(moved["data"]["ran"][0]["new"], 0);
    assert_eq!(moved["data"]["ran"][0]["no_longer_reported"], 0);

    // Rejected, it stays listed and no longer counts.
    let (exit, out) = run(
        home.path(),
        &[
            "findings",
            path,
            "--id",
            &id,
            "--reject",
            "made up for a test",
            "--json",
        ],
    );
    assert_eq!(exit, Some(0), "{out}");
    let (exit, after) = check(home.path(), root, &only);
    assert_eq!(exit, Some(0), "{after}");
    assert_eq!(
        after["data"]["findings"][0]["rejected"]["reason"],
        "made up for a test"
    );
    let (_, text) = run(home.path(), &["findings", path]);
    assert!(text.contains("made up for a test"), "{text}");

    // The code around it changes: it is open again.
    write(
        root,
        "a",
        &format!("new\nnewer\n\n{}", code.replace("four", "changed")),
    );
    // Said before any new check: the old run says nothing about the new code.
    let (_, unchecked) = run(home.path(), &["findings", path, "--json"]);
    assert!(!unchecked.contains("\"rejected\""), "{unchecked}");
    assert!(
        unchecked.contains("you rejected it before; its file changed since"),
        "{unchecked}"
    );
    let (exit, again) = check(home.path(), root, &only);
    assert_eq!(exit, Some(1), "{again}");
    assert_eq!(ids(&again), std::slice::from_ref(&id));
    assert!(
        again["data"]["findings"][0]["rejected"].is_null(),
        "{again}"
    );

    // A second copy of the same line elsewhere takes no decision with it.
    let (_, out) = run(
        home.path(),
        &[
            "findings",
            path,
            "--id",
            &id,
            "--reject",
            "seen again",
            "--json",
        ],
    );
    assert!(out.contains("seen again"), "{out}");
    write(root, "b", code);
    let (exit, copied) = check(home.path(), root, &only);
    assert_eq!(exit, Some(1), "a copy inherits nothing: {copied}");
    assert_eq!(copied["data"]["findings"].as_array().unwrap().len(), 2);

    // And it can be taken back.
    let (exit, out) = run(home.path(), &["findings", path, "--id", &id, "--reopen"]);
    assert_eq!(exit, Some(0), "{out}");
    let (_, listed) = run(home.path(), &["findings", path, "--json"]);
    assert!(!listed.contains("\"rejected\""), "{listed}");
}

/// Removes the volumes a test downloaded into, however it ends.
struct Volumes(Vec<String>);

impl Drop for Volumes {
    fn drop(&mut self) {
        for volume in &self.0 {
            let _ = Command::new("podman")
                .args(["volume", "rm", "--force", volume])
                .output();
        }
    }
}

fn volumes_of(name: &str) -> Vec<String> {
    let out = Command::new("podman")
        .args(["volume", "ls", "--format", "{{.Name}}"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|v| v.starts_with(&format!("rustcry-{name}-")))
        .map(str::to_owned)
        .collect()
}

#[test]
#[ignore = "needs Podman and the test image"]
fn the_same_data_downloaded_again_leaves_results_current() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    write(project.path(), "a", "flaw");
    let mut volumes = Volumes(Vec::new());
    for (name, data) in [
        ("steady", "echo list"),
        ("moving", "cat /proc/sys/kernel/random/uuid"),
    ] {
        script_module(home.path(), name, REPORT_FLAWS);
        let manifest = home.path().join(format!("modules/{name}/module.toml"));
        let mut text = fs::read_to_string(&manifest).unwrap();
        text.push_str(&format!(
            "\n[install]\n\
             image = \"docker.io/library/alpine@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f\"\n\
             args = [\"sh\", \"-c\", \"{data} > /data/db\"]\nmemory_mib = 64\ntimeout_seconds = 60\n"
        ));
        fs::write(manifest, text).unwrap();
        approve(home.path(), name);
        let install = || run(home.path(), &["modules", "install", name]);
        assert_eq!(install().0, Some(0));
        let (_, first) = check(home.path(), project.path(), &["--module", name]);
        assert_eq!(listed(&first), [("a".to_owned(), true)], "{first}");
        assert_eq!(install().0, Some(0));
        volumes.0.extend(volumes_of(name));
    }

    let (_, out) = run(
        home.path(),
        &["findings", project.path().to_str().unwrap(), "--json"],
    );
    let answer: Value = serde_json::from_str(&out).unwrap();
    let current = |module: &str| {
        answer["data"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["module"] == module)
            .map(|f| !f["stale"].as_bool().unwrap())
    };
    assert_eq!(current("steady"), Some(true), "{out}");
    assert_eq!(current("moving"), Some(false), "{out}");
}

/// The same, saying in a warning that it could not read `a` whole, and not
/// reporting anything, once that file exists.
const LOSES_A_FILE: &str = r#"cd /work
if [ -f lose ]; then
  echo '{"runs":[{"tool":{"driver":{}},"invocations":[{"executionSuccessful":true,"toolExecutionNotifications":[{"level":"warning","message":{"text":"could not parse /work/a:1:"}}]}],"results":[]}]}'
  exit 0
fi
echo '{"runs":[{"tool":{"driver":{}},"results":[{"ruleId":"r","level":"error","locations":[{"physicalLocation":{"artifactLocation":{"uri":"a"}}}]},{"ruleId":"r","level":"error","locations":[{"physicalLocation":{"artifactLocation":{"uri":"b"}}}]}]}]}'"#;

#[test]
#[ignore = "needs Podman and the test image"]
fn a_file_the_tool_only_warns_about_is_not_taken_as_examined() {
    let (home, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let root = project.path();
    script_module(home.path(), "loses", LOSES_A_FILE);
    write(root, "a", "flaw");
    write(root, "b", "flaw");
    let only = ["--module", "loses"];
    let (_, first) = check(home.path(), root, &only);
    assert_eq!(listed(&first).len(), 2, "{first}");

    write(root, "lose", "");
    let (_, second) = check(home.path(), root, &only);
    // `b` was examined and is clean now; `a` was not looked at.
    assert_eq!(
        second["data"]["ran"][0]["no_longer_reported"], 1,
        "{second}"
    );
    assert_eq!(listed(&second), [("a".to_owned(), false)], "{second}");
    assert!(
        second["data"]["ran"][0]["reasons"]
            .to_string()
            .contains("1 file(s) could not be read whole"),
        "{second}"
    );
}

/// Libraries fetched after a run were never given to the tool.
#[test]
#[ignore = "needs Podman and the test image"]
fn a_folder_of_libraries_that_appears_later_is_not_covered() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    script_module(home.path(), "fake", REPORT_FLAWS);
    write(root, "a", "clean\n");
    let (_, before) = check(home.path(), root, &["--module", "fake"]);
    assert!(
        !before.to_string().contains("not given to tools"),
        "{before}"
    );

    write(root, "node_modules/x/y.js", "flaw\n");
    let (_, after) = run(home.path(), &["findings", root.to_str().unwrap(), "--json"]);
    assert!(
        after.contains("1 file(s) here are listed and not given to tools"),
        "{after}"
    );
}
