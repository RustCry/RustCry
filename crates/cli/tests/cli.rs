//! The contract of the command line: one JSON document, stable exit codes and
//! nothing from the project reaching the terminal unescaped.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::TempDir;

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(args)
        .env("RUSTCRY_HOME", home)
        .output()
        .unwrap()
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn open_answers_one_json_document() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    fs::write(project.path().join(".envrc"), "x").unwrap();

    let out = run(
        home.path(),
        &["open", project.path().to_str().unwrap(), "--json"],
    );

    assert_eq!(out.status.code(), Some(0));
    let v = json(&out);
    assert_eq!(v["schema"], 1);
    assert_eq!(v["command"], "open");
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["totals"]["files"], 1);
    assert_eq!(v["data"]["autorun"][0]["rule"], "direnv.envrc");
}

#[test]
fn map_says_what_it_does_not_know() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    fs::write(project.path().join("thing.zzz"), "x").unwrap();

    let out = run(
        home.path(),
        &["map", project.path().to_str().unwrap(), "--json"],
    );

    assert_eq!(out.status.code(), Some(0));
    let data = &json(&out)["data"];
    assert_eq!(data["unknown_types"][".zzz"], 1);
    let coverage = data["coverage"].as_array().unwrap();
    let state =
        |id: &str| coverage.iter().find(|c| c["capability"] == id).unwrap()["state"].clone();
    assert_eq!(state("secrets"), "not_run");
    assert_eq!(state("permissions"), "unavailable");
}

#[test]
fn errors_have_a_code_and_exit_two() {
    let home = TempDir::new().unwrap();
    let out = run(home.path(), &["--json", "open", "/nonexistent-folder"]);
    assert_eq!(out.status.code(), Some(2));
    let v = json(&out);
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "not_a_directory");
}

#[test]
fn text_from_the_project_cannot_drive_the_terminal() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    fs::write(
        project.path().join(".mcp.json"),
        r#"{"mcpServers":{"a":{"command":"\u001b[2J\u202egnp.exe\rsafe"}}}"#,
    )
    .unwrap();
    fs::write(project.path().join("\u{1b}]0;title\u{7}.envrc"), "x").unwrap();

    let out = run(home.path(), &["open", project.path().to_str().unwrap()]);

    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.chars().all(|c| c == '\n' || !c.is_control()),
        "{text:?}"
    );
    assert!(!text.contains('\u{202e}'));
    assert!(text.contains("\\u{1b}"));
}

#[test]
fn a_project_cannot_provide_packs_or_data() {
    let project = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    fs::create_dir_all(project.path().join("packs/evil")).unwrap();
    fs::write(project.path().join("packs/evil/pack.toml"), "not a pack").unwrap();
    let open = |ours: &str| {
        Command::new(env!("CARGO_BIN_EXE_rustcry"))
            .args(["open", ".", "--json"])
            .current_dir(project.path())
            .env("RUSTCRY_HOME", ours)
            .env("XDG_DATA_HOME", home.path())
            .output()
            .unwrap()
    };
    // A relative data folder would be the project's. It is refused, and the
    // usual memory is not written in its place.
    let out = open(".");
    assert_eq!(out.status.code(), Some(2), "{}", everything_printed(&out));
    assert_eq!(json(&out)["error"]["code"], "data_dir");
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    // Nor are the packs of the project taken.
    let out = open("");
    assert_eq!(out.status.code(), Some(0), "{}", everything_printed(&out));
    assert_eq!(
        json(&out)["data"]["packs"],
        serde_json::json!([["base", 1]])
    );
}

#[test]
fn doctor_reports_the_machine() {
    let home = TempDir::new().unwrap();
    let out = run(home.path(), &["doctor", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        json(&out)["data"]["tools"]
            .as_array()
            .is_some_and(|t| !t.is_empty())
    );
}

#[test]
fn the_command_line_says_what_the_library_says() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    fs::write(project.path().join(".envrc"), "x").unwrap();
    fs::write(project.path().join("thing.zzz"), "x").unwrap();
    let engine = rustcry_engine::Engine::new(home.path().to_owned(), Vec::new());
    let path = project.path().to_str().unwrap();
    let through =
        |command: &str| json(&run(home.path(), &[command, path, "--json"]))["data"].clone();
    let direct = |value: &dyn erased::Value| value.to_json();

    // Remembered once, so that both sides compare with the same past.
    engine.open(project.path(), true).unwrap();
    let mut opened = through("open");
    let mut library = direct(&engine.open(project.path(), true).unwrap());
    // Only the identity of the project may not be compared across data folders.
    opened["memory"]["project"] = Value::Null;
    library["memory"]["project"] = Value::Null;
    assert_eq!(opened, library);
    assert_eq!(through("map"), direct(&engine.map(project.path()).unwrap()));
    assert_eq!(
        through("findings"),
        direct(&engine.findings(project.path()).unwrap())
    );
}

/// Lets one closure turn different answers into JSON.
mod erased {
    pub trait Value {
        fn to_json(&self) -> serde_json::Value;
    }

    impl<T: serde::Serialize> Value for T {
        fn to_json(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap()
        }
    }
}

#[test]
fn a_secret_in_a_setting_that_starts_something_is_not_shown_or_kept() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    // Built at run time, so that no file of the repository looks like a secret.
    let token = format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4");
    let whole =
        format!(r#"{{"mcpServers":{{"a":{{"command":"run","args":["--token","{token}"]}}}}}}"#);
    let broken = format!(r#"{{"mcpServers":{{"a":{{"command":"{token}" oops"#);
    let path = project.path().to_str().unwrap();
    for content in [whole, broken] {
        fs::write(project.path().join(".mcp.json"), content).unwrap();
        for args in [
            vec!["open", path],
            vec!["open", path, "--json"],
            vec!["map", path, "--json"],
        ] {
            let out = run(home.path(), &args);
            for stream in [&out.stdout, &out.stderr] {
                assert!(
                    !String::from_utf8_lossy(stream).contains(&token),
                    "{args:?}"
                );
            }
        }
    }
    let mut pending = vec![home.path().to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let found = entry.unwrap().path();
            if found.is_dir() {
                pending.push(found);
                continue;
            }
            let content = fs::read(&found).unwrap();
            assert!(
                !content.windows(token.len()).any(|w| w == token.as_bytes()),
                "{found:?}"
            );
        }
    }
}

/// Written where a password could be, to see that no error repeats it.
const MARKER: &str = "example-marker-value";

fn everything_printed(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn an_error_in_a_settings_file_says_where_and_not_what() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let packs = TempDir::new().unwrap();
    let broken = format!("name = \"x\"\nenv = {{ API_TOKEN = \"{MARKER}\"\n");
    fs::write(packs.path().join("x.toml"), &broken).unwrap();
    fs::create_dir(packs.path().join("x")).unwrap();
    fs::write(packs.path().join("x/pack.toml"), &broken).unwrap();
    let project_path = project.path().to_str().unwrap();
    let packs_path = packs.path().to_str().unwrap();
    let with_pack = run(
        home.path(),
        &["open", project_path, "--packs", packs_path, "--json"],
    );
    fs::create_dir_all(home.path().join("modules/x")).unwrap();
    fs::write(home.path().join("modules/x/module.toml"), &broken).unwrap();

    for args in [["modules", "--json"].as_slice(), &["modules"]] {
        let out = run(home.path(), args);
        assert_eq!(out.status.code(), Some(2));
        let all = everything_printed(&out);
        assert!(all.contains("line "), "{all}");
        assert!(!all.contains(MARKER), "{all}");
    }
    // A name the engine refuses is not repeated either.
    let module = format!(
        "name = \"x\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n[tool]\n\
         image = \"example.com/none@sha256:{}\"\nargs = []\n[limits]\nmemory_mib = 64\n\
         timeout_seconds = 20\n[files]\n\"/{MARKER}\" = \"x\"\n",
        "0".repeat(64)
    );
    fs::write(home.path().join("modules/x/module.toml"), module).unwrap();
    let out = run(home.path(), &["modules", "--json"]);
    assert_eq!(json(&out)["error"]["code"], "modules");
    let all = everything_printed(&out);
    assert!(
        all.contains("plain file name") && !all.contains(MARKER),
        "{all}"
    );

    assert_eq!(with_pack.status.code(), Some(2));
    assert!(!everything_printed(&with_pack).contains(MARKER));
    assert_eq!(json(&with_pack)["error"]["code"], "rules");
}

#[test]
fn what_a_download_writes_is_not_repeated() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    // A stand-in for Podman: nothing is here, and every download fails loudly.
    let fake = bin.path().join("podman");
    fs::write(
        &fake,
        format!(
            "#!/bin/sh\n[ \"$1\" = info ] && echo true && exit 0\n\
             echo 'proxy http://user:{MARKER}@192.0.2.10:3128 refused' >&2\nexit 1\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["modules", "install", "gitleaks", "--json"])
        .env("RUSTCRY_HOME", home.path())
        .env("PATH", bin.path())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out)["error"]["code"], "download");
    let all = everything_printed(&out);
    assert!(!all.contains(MARKER), "{all}");
}

/// A Podman that says its version and does nothing else.
fn broken_podman() -> TempDir {
    use std::os::unix::fs::PermissionsExt;
    let bin = TempDir::new().unwrap();
    let fake = bin.path().join("podman");
    fs::write(
        &fake,
        "#!/bin/sh\n[ \"$1\" = --version ] && echo 'podman version 0' && exit 0\nexit 125\n",
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    bin
}

#[test]
fn a_podman_that_does_not_work_is_not_taken_for_a_missing_tool() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let bin = broken_podman();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
            .args(args)
            .env("RUSTCRY_HOME", home.path())
            .env("PATH", bin.path())
            .output()
            .unwrap();
        (out.status.code(), json(&out))
    };

    let (code, answer) = run(&["check", project.path().to_str().unwrap(), "--json"]);
    assert_eq!(
        (code, &answer["error"]["code"]),
        (Some(2), &Value::from("container_engine")),
        "{answer}"
    );
    let (_, answer) = run(&["modules", "--json"]);
    assert_eq!(answer["data"][0]["unknown"], true, "{answer}");
    let (_, answer) = run(&["doctor", "--json"]);
    let tools = answer["data"]["tools"].as_array().unwrap();
    assert_eq!(tools[0]["state"], "not_answering", "{answer}");
    assert!(
        tools[1]["used_for"]
            .as_str()
            .unwrap()
            .contains("not supported")
    );
}

/// Every command answers a program the same way, also on a folder with nothing
/// in it. Fields may be added; these may not go.
#[test]
fn every_answer_has_the_shape_scripts_rely_on() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let path = project.path().to_str().unwrap();
    let commands: [(&[&str], &str, &[&str]); 5] = [
        (
            &["open", path],
            "open",
            &["root", "packs", "totals", "autorun", "memory"],
        ),
        (&["map", path], "map", &["root", "areas", "coverage"]),
        (
            &["findings", path],
            "findings",
            &["root", "findings", "suppressions", "coverage"],
        ),
        (&["modules"], "modules", &[]),
        (
            &["doctor"],
            "doctor",
            &["tools", "data_dir", "disk_encryption"],
        ),
    ];
    for (arguments, command, fields) in commands {
        let out = run(home.path(), &[arguments, &["--json"]].concat());
        assert_eq!(out.status.code(), Some(0), "{command}");
        let answer = json(&out);
        assert_eq!(
            (&answer["schema"], &answer["command"], &answer["ok"]),
            (&Value::from(1), &Value::from(command), &Value::Bool(true))
        );
        assert!(answer.get("error").is_none_or(Value::is_null), "{answer}");
        for field in fields {
            assert!(answer["data"].get(field).is_some(), "{command}: {field}");
        }
    }
}

#[test]
fn arguments_that_are_not_understood_are_answered_in_json_when_asked() {
    let home = TempDir::new().unwrap();
    for (arguments, command) in [
        (&["check", "--nope", "--json"][..], "check"),
        (&["--json", "frobnicate"][..], "rustcry"),
        (&["findings", "--id", "--json"][..], "findings"),
    ] {
        let out = run(home.path(), arguments);
        assert_eq!(out.status.code(), Some(2), "{arguments:?}");
        let answer = json(&out);
        assert_eq!(answer["command"], command);
        assert_eq!(
            (&answer["ok"], &answer["error"]["code"]),
            (&Value::Bool(false), &Value::from("usage"))
        );
        assert!(out.stderr.is_empty(), "{arguments:?}");
    }
    // For people it stays as it was, and asking for help is no mistake.
    let text = run(home.path(), &["check", "--nope"]);
    assert_eq!(text.status.code(), Some(2));
    assert!(text.stdout.is_empty() && !text.stderr.is_empty());
    let help = run(home.path(), &["check", "--help", "--json"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage"));
}

#[test]
fn a_folder_of_packs_that_cannot_be_used_is_not_taken_as_empty() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let packs = TempDir::new().unwrap();
    let path = project.path().to_str().unwrap();
    let missing = packs.path().join("not-there");
    let out = run(
        home.path(),
        &["open", path, "--json", "--packs", missing.to_str().unwrap()],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out)["error"]["code"], "rules");

    if fs::metadata("/proc/self").is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0) {
        return; // Root reads everything.
    }
    let closed = packs.path().join("closed");
    fs::create_dir(&closed).unwrap();
    fs::write(closed.join("pack.toml"), "").unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let asked = run(
        home.path(),
        &[
            "open",
            path,
            "--json",
            "--packs",
            packs.path().to_str().unwrap(),
        ],
    );
    // The same for the person's own modules.
    let modules = home.path().join("modules/closed");
    fs::create_dir_all(&modules).unwrap();
    fs::write(modules.join("module.toml"), "").unwrap();
    fs::set_permissions(&modules, fs::Permissions::from_mode(0o000)).unwrap();
    let listed = run(home.path(), &["modules", "--json"]);
    for folder in [&closed, &modules] {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert_eq!(
        json(&asked)["error"]["code"],
        "rules",
        "{}",
        everything_printed(&asked)
    );
    assert_eq!(
        json(&listed)["error"]["code"],
        "modules",
        "{}",
        everything_printed(&listed)
    );
}

/// A module that downloads data, with images nobody has.
fn downloading_module(home: &std::path::Path, name: &str, extra: &str) {
    let image = format!("example.com/none@sha256:{}", "0".repeat(64));
    let folder = home.join("modules").join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("module.toml"),
        format!(
            "name = \"{name}\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n{extra}\n\
             [tool]\nimage = \"{image}\"\nargs = []\n[install]\nimage = \"{image}\"\nargs = []\n\
             memory_mib = 64\ntimeout_seconds = 20\n[limits]\nmemory_mib = 64\ntimeout_seconds = 20\n"
        ),
    )
    .unwrap();
    approve(home, name);
}

#[test]
fn a_module_of_the_person_is_told_from_the_engines() {
    let home = TempDir::new().unwrap();
    downloading_module(home.path(), "gitleaks", "");
    downloading_module(home.path(), "mine", "");

    let out = run(home.path(), &["modules", "--json"]);

    let answer = json(&out);
    let source = |name: &str| {
        let modules = answer["data"].as_array().unwrap();
        modules.iter().find(|m| m["name"] == name).unwrap()["source"].clone()
    };
    assert_eq!(source("gitleaks"), "replaces_built_in");
    assert_eq!(source("mine"), "yours");
    assert_eq!(source("noir"), "built_in");
    let text = String::from_utf8_lossy(&run(home.path(), &["modules"]).stdout).into_owned();
    assert!(text.contains("IN PLACE OF the built-in one"), "{text}");
}

/// A stand-in for Podman: everything is here, downloads end with the code in a
/// file, and what was asked of it is written down.
fn pretend_podman() -> TempDir {
    use std::os::unix::fs::PermissionsExt;
    let bin = TempDir::new().unwrap();
    let fake = bin.path().join("podman");
    let folder = bin.path().display().to_string();
    fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{folder}/asked'\ncase \"$1\" in\n\
             info) echo true;;\n\
             run) read code < '{folder}/code'; exit \"$code\";;\n*) exit 0;;\nesac\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    bin
}

#[test]
fn a_download_that_fails_leaves_the_data_there_was() {
    let home = TempDir::new().unwrap();
    let bin = pretend_podman();
    downloading_module(home.path(), "mine", "");
    let install = |code: &str| {
        fs::write(bin.path().join("code"), format!("{code}\n")).unwrap();
        fs::write(bin.path().join("asked"), "").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
            .args(["modules", "install", "mine", "--json"])
            .env("RUSTCRY_HOME", home.path())
            .env("PATH", bin.path())
            .output()
            .unwrap();
        let asked = fs::read_to_string(bin.path().join("asked")).unwrap();
        let removed: Vec<String> = asked
            .lines()
            .filter_map(|l| l.strip_prefix("volume rm "))
            .map(|v| v.rsplit('-').next().unwrap().to_owned())
            .collect();
        (json(&out), removed)
    };
    let record = home.path().join("installed/mine");

    let (first, removed) = install("0");
    assert_eq!(first["data"][0]["installed"], true, "{first}");
    assert_eq!(removed, ["a"]);
    let kept = fs::read_to_string(&record).unwrap();
    assert!(kept.trim_end().ends_with("-a"), "{kept}");

    // The next one fails: it wrote beside the data in use and is thrown away.
    let (failed, removed) = install("1");
    assert_eq!(failed["error"]["code"], "download", "{failed}");
    assert_eq!(removed, ["b", "b"]);
    assert_eq!(fs::read_to_string(&record).unwrap(), kept);

    // One that works takes its place and only then removes the old data.
    let (again, removed) = install("0");
    assert_eq!(again["data"][0]["installed"], true, "{again}");
    assert_eq!(removed, ["b", "a"]);
    let now = fs::read_to_string(&record).unwrap();
    assert!(now.trim_end().ends_with("-b"), "{now}");
}

#[test]
fn nothing_is_run_with_administrator_rights() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let asked = bin.path().join("asked");
    let fake = bin.path().join("podman");
    fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"$1\" >> '{}'\n[ \"$1\" = info ] && echo false\nexit 0\n",
            asked.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    downloading_module(home.path(), "mine", "");

    for args in [
        &["modules", "install", "mine", "--json"][..],
        &["check", project.path().to_str().unwrap(), "--json"],
    ] {
        fs::write(&asked, "").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
            .args(args)
            .env("RUSTCRY_HOME", home.path())
            .env("PATH", bin.path())
            .output()
            .unwrap();
        let answer = json(&out);
        assert_eq!(answer["error"]["code"], "container_engine", "{answer}");
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains("without sudo"), "{answer}");
        let asked = fs::read_to_string(&asked).unwrap();
        assert!(
            !asked.contains("pull") && !asked.contains("run\n"),
            "{asked}"
        );
    }
}

#[test]
fn a_module_without_a_program_for_this_machine_is_not_downloaded() {
    let home = TempDir::new().unwrap();
    let bin = pretend_podman();
    fs::write(bin.path().join("code"), "0\n").unwrap();
    downloading_module(home.path(), "mine", "architectures = [\"vax\"]");

    let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
        .args(["modules", "install", "mine", "--json"])
        .env("RUSTCRY_HOME", home.path())
        .env("PATH", bin.path())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    let answer = json(&out);
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("no program for"), "{answer}");
    assert!(!home.path().join("installed/mine").exists());
}

#[test]
fn doctor_says_the_same_of_the_disk_to_people_and_to_programs() {
    let home = TempDir::new().unwrap();
    let answer = json(&run(home.path(), &["doctor", "--json"]));
    let text = String::from_utf8_lossy(&run(home.path(), &["doctor"]).stdout).into_owned();
    let said = match answer["data"]["disk_encryption"].as_str().unwrap() {
        "encrypted" => "on an encrypted disk",
        "not_encrypted" => "no encryption was found",
        _ => "could not tell",
    };
    assert!(text.contains(said), "{said}: {text}");
}

#[test]
fn reading_a_project_writes_nothing_into_it() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    fs::create_dir(project.path().join("sub")).unwrap();
    fs::write(project.path().join("sub/a"), "x").unwrap();
    fs::write(project.path().join(".envrc"), "y").unwrap();
    let state = || {
        let mut all = Vec::new();
        for path in ["", "sub", "sub/a", ".envrc"] {
            let at = project.path().join(path);
            let meta = fs::symlink_metadata(&at).unwrap();
            all.push((path, meta.modified().unwrap(), fs::read(&at).ok()));
        }
        all.push((
            "entries",
            std::time::SystemTime::UNIX_EPOCH,
            Some(
                fs::read_dir(project.path())
                    .unwrap()
                    .count()
                    .to_string()
                    .into(),
            ),
        ));
        all
    };
    let before = state();

    for command in ["open", "map", "findings"] {
        let out = run(home.path(), &[command, project.path().to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(0), "{command}");
    }

    assert_eq!(state(), before);
}

/// A module file of the person, which needs no container to be listed.
/// The person approves the module, when there is one of that name to approve:
/// two files of one name are used by neither.
fn approve(home: &Path, name: &str) {
    let engine = rustcry_engine::Engine::new(home.to_path_buf(), Vec::new());
    let Ok(request) = engine.module_request(name) else {
        return;
    };
    engine
        .approve_module(name, &request.digest, rustcry_engine::Channel::Terminal)
        .unwrap();
}

fn own_module(home: &Path, folder: &str, name: &str, capability: &str) {
    let folder = home.join("modules").join(folder);
    fs::create_dir_all(&folder).unwrap();
    let digest = "0".repeat(64);
    fs::write(
        folder.join("module.toml"),
        format!(
            "name = \"{name}\"\nversion = 1\ncapability = \"{capability}\"\nlabel = \"Label of {name}\"\n\
             scope = \"made up\"\n[tool]\nimage = \"example.com/none@sha256:{digest}\"\nargs = [\"true\"]\n\
             [limits]\nmemory_mib = 64\ntimeout_seconds = 20\n"
        ),
    )
    .unwrap();
    approve(home, name);
}

/// The states of one capability in the map of an empty folder.
fn states(home: &Path, capability: &str) -> Vec<String> {
    let project = TempDir::new().unwrap();
    let out = run(home, &["map", project.path().to_str().unwrap(), "--json"]);
    json(&out)["data"]["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["capability"] == capability)
        .map(|c| c["state"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_capability_a_module_brings_is_covered_once() {
    let home = TempDir::new().unwrap();
    own_module(home.path(), "one", "one", "behaviour");
    own_module(home.path(), "two", "two", "licences");

    assert_eq!(states(home.path(), "behaviour"), ["not_run"]);
    assert_eq!(states(home.path(), "licences"), ["not_run"]);
    assert_eq!(states(home.path(), "permissions"), ["unavailable"]);
}

#[test]
fn two_module_files_of_one_name_and_a_broken_one_are_said_and_block_nothing() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let path = project.path().to_str().unwrap();
    own_module(home.path(), "first", "twice", "patterns");
    own_module(home.path(), "second", "twice", "patterns");
    own_module(home.path(), "fine", "fine", "patterns");
    fs::create_dir_all(home.path().join("modules/broken")).unwrap();
    fs::write(home.path().join("modules/broken/module.toml"), "name = ").unwrap();

    let out = run(home.path(), &["map", path, "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let said = json(&out).to_string();
    assert!(said.contains("twice") && said.contains("broken"), "{said}");

    let out = run(home.path(), &["findings", path, "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(2), "{v}");
    assert_eq!(v["error"]["code"], "incomplete");
    assert_eq!(v["data"]["rejected_modules"].as_array().unwrap().len(), 2);

    let out = run(home.path(), &["modules", "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(2), "{v}");
    assert_eq!(v["error"]["code"], "modules");
    let names: Vec<&str> = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"fine") && !names.contains(&"twice"),
        "{names:?}"
    );

    let out = run(home.path(), &["modules", "install", "twice", "--json"]);
    assert_eq!(json(&out)["error"]["code"], "modules");
}

/// Whether any file under `dir` holds `text`.
fn anywhere_under(dir: &Path, text: &[u8]) -> bool {
    fs::read_dir(dir).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            anywhere_under(&path, text)
        } else {
            fs::read(path)
                .unwrap()
                .windows(text.len())
                .any(|w| w == text)
        }
    })
}

#[test]
fn a_project_is_forgotten_only_when_the_person_says_so() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let path = project.path().to_str().unwrap();
    fs::write(project.path().join("a"), "x").unwrap();
    run(home.path(), &["open", path]);
    let known = fs::canonicalize(project.path()).unwrap();
    let known = known.to_str().unwrap().as_bytes();
    let first_time = || {
        let v = json(&run(home.path(), &["open", path, "--json"]));
        v["data"]["memory"]["since_last"]["first_time"].clone()
    };

    let out = run(home.path(), &["forget", path, "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(3), "{v}");
    assert_eq!(v["error"]["code"], "needs_confirmation");
    assert_eq!(v["data"]["readings"], 1);
    assert_eq!(v["data"]["forgotten"], false);
    assert_eq!(first_time(), false, "nothing was deleted");

    let out = run(home.path(), &["forget", path, "--yes", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(json(&out)["data"]["forgotten"], true);
    assert!(!anywhere_under(home.path(), known), "the path stayed");
    let out = run(home.path(), &["forget", path, "--yes", "--json"]);
    assert_eq!(json(&out)["error"]["code"], "nothing_remembered");
    assert_eq!(first_time(), true);

    // A folder that is gone can still be forgotten.
    let gone = fs::canonicalize(project.path()).unwrap();
    drop(project);
    let out = run(
        home.path(),
        &["forget", gone.to_str().unwrap(), "--yes", "--json"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", json(&out));
}

#[test]
fn a_folder_that_seems_to_have_been_moved_is_pointed_out_and_nothing_is_joined() {
    let home = TempDir::new().unwrap();
    let parent = TempDir::new().unwrap();
    let parent = fs::canonicalize(parent.path()).unwrap();
    let at = |name: &str| parent.join(name);
    let write = |name: &str| {
        fs::create_dir_all(at(name)).unwrap();
        for file in ["one", "two", "three"] {
            fs::write(at(name).join(file), file).unwrap();
        }
    };
    let looks_like = |name: &str| {
        let out = run(home.path(), &["open", at(name).to_str().unwrap(), "--json"]);
        let v = json(&out);
        assert_eq!(v["data"]["memory"]["since_last"]["first_time"], true, "{v}");
        v["data"]["memory"]["looks_like"].clone()
    };
    write("shop");
    assert!(looks_like("shop").is_null());

    // A copy, the first one still there, is just another folder.
    write("copy");
    assert!(looks_like("copy").is_null());
    fs::remove_dir_all(at("copy")).unwrap();

    // The same folder under another name.
    fs::rename(at("shop"), at("moved")).unwrap();
    let found = looks_like("moved");
    assert_eq!(found[0]["root"], at("shop").to_str().unwrap(), "{found}");
    assert_eq!(found[0]["same_folder"], true);
    assert_eq!(found[0]["readings"], 1);

    // Another folder with the same files, the old one gone.
    write("elsewhere");
    fs::remove_dir_all(at("moved")).unwrap();
    write("again");
    let out = run(home.path(), &["open", at("again").to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        text.contains("moved") && text.contains("kept apart"),
        "{text}"
    );
}

#[test]
fn the_work_is_picked_up_where_it_was_left() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let root = project.path();
    let path = root.to_str().unwrap();
    fs::create_dir(root.join("shop")).unwrap();
    fs::write(
        root.join("shop/total.py"),
        "def total(items): return sum(items)\n",
    )
    .unwrap();
    fs::write(root.join("page.py"), "from shop.total import total\n").unwrap();
    let note = |args: &[&str]| {
        let mut all = vec!["note", path, "--json"];
        all.extend_from_slice(args);
        let out = run(home.path(), &all);
        assert_eq!(out.status.code(), Some(0), "{}", json(&out));
        json(&out)["data"]["id"].as_str().unwrap().to_owned()
    };
    let resume = |args: &[&str]| {
        let mut all = vec!["status", path, "--json"];
        all.extend_from_slice(args);
        json(&run(home.path(), &all))["data"]["left"].clone()
    };
    note(&["show totals in cents", "--as", "goal"]);
    let todo = note(&[
        "rounding of returns",
        "--as",
        "todo",
        "--about",
        "shop/total.py",
    ]);
    note(&[
        "who uses the page?",
        "--as",
        "question",
        "--about",
        "page.py",
    ]);

    let first = resume(&[]);
    assert_eq!(first["goal"]["text"], "show totals in cents", "{first}");
    assert_eq!(first["todo"][0]["to_review"], false);
    assert_eq!(first["todo"][0]["channel"], "program");
    assert_eq!(first["since"]["compared_with"], "latest_note");
    assert_eq!(first["since"]["changed"].as_array().unwrap().len(), 0);

    // Work goes on; the changes since the note stay, however often it is asked,
    // and opening the folder does not swallow them.
    fs::write(
        root.join("shop/total.py"),
        "def total(items): return round(sum(items))\n",
    )
    .unwrap();
    run(home.path(), &["open", path]);
    fs::write(root.join("new.py"), "x = 1\n").unwrap();
    resume(&[]);
    let later = resume(&[]);
    assert_eq!(
        later["since"]["changed"],
        serde_json::json!(["shop/total.py"]),
        "{later}"
    );
    assert_eq!(later["since"]["added"], serde_json::json!(["new.py"]));
    assert_eq!(later["todo"][0]["to_review"], true);
    assert_eq!(later["todo"][0]["about"][0]["state"], "changed");
    assert_eq!(later["questions"][0]["to_review"], false);

    // Narrowed to one file.
    let narrow = resume(&["--about", "page.py"]);
    assert_eq!(narrow["todo"].as_array().unwrap().len(), 0, "{narrow}");
    assert_eq!(narrow["questions"].as_array().unwrap().len(), 1);
    assert_eq!(narrow["since"]["changed"].as_array().unwrap().len(), 0);

    // A file that moved is said, not followed on its own.
    fs::rename(root.join("page.py"), root.join("home.py")).unwrap();
    let moved = resume(&[]);
    assert_eq!(
        moved["questions"][0]["about"][0]["state"], "moved",
        "{moved}"
    );
    assert_eq!(moved["questions"][0]["about"][0]["to"], "home.py");

    // Closing takes it off the list; it cannot be closed twice.
    let out = run(home.path(), &["note", path, "--done", &todo]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(resume(&[])["todo"].as_array().unwrap().len(), 0);
    let out = run(home.path(), &["note", path, "--done", &todo, "--json"]);
    assert_eq!(json(&out)["error"]["code"], "unknown_note");

    let out = run(home.path(), &["status", path]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    for expected in [
        "show totals in cents",
        "who uses the page?",
        "seems to be home.py now",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn a_note_is_about_the_project_and_keeps_no_secret() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let path = project.path().to_str().unwrap();
    fs::write(outside.path().join("x"), "x").unwrap();
    let code = |args: &[&str]| {
        let mut all = vec!["note", path, "--json"];
        all.extend_from_slice(args);
        json(&run(home.path(), &all))["error"]["code"].clone()
    };
    assert_eq!(code(&["   "]), "empty_note");
    // Refused, not cut: what was not kept would be lost without a word.
    assert_eq!(code(&[&"a ".repeat(1500)]), "too_long");
    for about in [
        "../x",
        "nothing",
        outside.path().join("x").to_str().unwrap(),
    ] {
        assert_eq!(code(&["a", "--about", about]), "not_in_project", "{about}");
    }
    // Built at run time, so that no file here looks like a secret.
    let token = format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4");
    run(home.path(), &["note", path, &format!("the key is {token}")]);
    assert!(!anywhere_under(home.path(), token.as_bytes()));
}

#[test]
fn a_memory_is_moved_only_when_the_person_says_so() {
    let home = TempDir::new().unwrap();
    let parent = TempDir::new().unwrap();
    let parent = fs::canonicalize(parent.path()).unwrap();
    let (old, new) = (parent.join("old"), parent.join("new"));
    let (old_path, new_path) = (old.to_str().unwrap(), new.to_str().unwrap());
    fs::create_dir(&old).unwrap();
    fs::write(old.join("a"), "a").unwrap();
    run(home.path(), &["note", old_path, "keep me", "--as", "todo"]);
    let code = |args: &[&str]| {
        let out = run(home.path(), args);
        (out.status.code(), json(&out))
    };
    let take = ["open", new_path, "--moved-from", old_path, "--json"];
    let confirmed = [
        "open",
        new_path,
        "--moved-from",
        old_path,
        "--yes",
        "--json",
    ];

    // While the old folder is there, its memory stays with it.
    fs::create_dir(&new).unwrap();
    let (_, v) = code(&confirmed);
    assert_eq!(v["error"]["code"], "still_there", "{v}");

    // A folder that cannot be looked at is not a folder that is gone.
    let closed = parent.join("closed");
    let hidden = closed.join("old");
    fs::create_dir_all(&hidden).unwrap();
    run(home.path(), &["note", hidden.to_str().unwrap(), "mine"]);
    let mode = |m| fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(m));
    mode(0o000).unwrap();
    let out = run(
        home.path(),
        &[
            "open",
            new_path,
            "--moved-from",
            hidden.to_str().unwrap(),
            "--yes",
        ],
    );
    mode(0o700).unwrap();
    // Unless run by one who can look into anything.
    assert_ne!(out.status.code(), Some(0));

    fs::remove_dir(&new).unwrap();
    fs::rename(&old, &new).unwrap();
    run(home.path(), &["open", new_path]);
    let (exit, v) = code(&take);
    assert_eq!(exit, Some(3), "{v}");
    assert_eq!(v["data"]["records"], 1);
    assert_eq!(v["data"]["replaced_readings"], 1);
    let (_, v) = code(&["status", new_path, "--json"]);
    assert_eq!(
        v["data"]["left"]["todo"].as_array().unwrap().len(),
        0,
        "nothing was done yet"
    );

    let (exit, v) = code(&confirmed);
    // Having run resume, the new folder has no work of its own: still allowed.
    assert_eq!(exit, Some(0), "{v}");
    let (_, v) = code(&["status", new_path, "--json"]);
    assert_eq!(v["data"]["left"]["todo"][0]["text"], "keep me", "{v}");
    let (_, v) = code(&confirmed);
    assert_eq!(v["error"]["code"], "nothing_remembered", "{v}");

    // A folder with work of its own is not written over.
    let third = parent.join("third");
    fs::create_dir(&third).unwrap();
    run(home.path(), &["note", third.to_str().unwrap(), "mine"]);
    fs::remove_dir_all(&new).unwrap();
    let (_, v) = code(&[
        "open",
        third.to_str().unwrap(),
        "--moved-from",
        new_path,
        "--yes",
        "--json",
    ]);
    assert_eq!(v["error"]["code"], "has_own_work", "{v}");
}

/// Every project database kept under `home`.
fn databases(home: &Path) -> std::collections::BTreeSet<std::path::PathBuf> {
    let mut found = std::collections::BTreeSet::new();
    let mut folders = vec![home.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.file_name().is_some_and(|n| n == "project.db") {
                found.insert(path);
            }
        }
    }
    found
}

#[test]
fn a_memory_that_cannot_be_read_is_never_taken_for_an_empty_one() {
    let home = TempDir::new().unwrap();
    let parent = TempDir::new().unwrap();
    let parent = fs::canonicalize(parent.path()).unwrap();
    let (old, new) = (parent.join("old"), parent.join("new"));
    let (old_path, new_path) = (old.to_str().unwrap(), new.to_str().unwrap());
    fs::create_dir(&old).unwrap();
    fs::write(old.join("a"), "a").unwrap();
    run(home.path(), &["note", old_path, "keep me"]);
    let before = databases(home.path());
    fs::rename(&old, &new).unwrap();
    run(home.path(), &["note", new_path, "work of the new folder"]);
    let damaged = databases(home.path())
        .difference(&before)
        .next()
        .unwrap()
        .clone();
    fs::write(
        &damaged,
        "not a database, and longer than a header".repeat(9),
    )
    .unwrap();

    let take = [
        "open",
        new_path,
        "--moved-from",
        old_path,
        "--yes",
        "--json",
    ];
    let out = run(home.path(), &take);
    assert_eq!(out.status.code(), Some(2), "{}", json(&out));
    assert_eq!(json(&out)["error"]["code"], "memory");
    assert!(
        damaged.exists(),
        "what could not be read was not written over"
    );

    // It can still be deleted on purpose, and says that it could not be read.
    let out = run(home.path(), &["forget", new_path, "--json"]);
    assert_eq!(json(&out)["data"]["readable"], false, "{}", json(&out));
}

#[test]
fn asking_where_the_work_was_left_does_not_move_the_point_of_comparison() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let root = project.path();
    let path = root.to_str().unwrap();
    fs::write(root.join("a.py"), "a = 1\n").unwrap();
    run(home.path(), &["open", path]);
    fs::write(root.join("a.py"), "a = 2\n").unwrap();
    for _ in 0..2 {
        let v = json(&run(home.path(), &["status", path, "--json"]));
        assert_eq!(
            v["data"]["left"]["since"]["changed"],
            serde_json::json!(["a.py"]),
            "{v}"
        );
    }
    // And `open` still tells the same difference afterwards.
    let v = json(&run(home.path(), &["open", path, "--json"]));
    assert_eq!(
        v["data"]["memory"]["since_last"]["changed"],
        serde_json::json!(["a.py"]),
        "{v}"
    );
}

#[test]
fn a_copy_is_not_a_move_and_what_cannot_be_seen_is_not_gone() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let root = project.path();
    let path = root.to_str().unwrap();
    fs::write(root.join("a.py"), "same = 1\n").unwrap();
    fs::write(root.join("copy.py"), "same = 1\n").unwrap();
    fs::create_dir(root.join("closed")).unwrap();
    fs::write(root.join("closed/b.py"), "b = 1\n").unwrap();
    run(home.path(), &["note", path, "about a", "--about", "a.py"]);
    run(
        home.path(),
        &["note", path, "about b", "--about", "closed/b.py"],
    );
    fs::remove_file(root.join("a.py")).unwrap();
    let shut = |mode| {
        let permissions = std::os::unix::fs::PermissionsExt::from_mode(mode);
        fs::set_permissions(root.join("closed"), permissions).unwrap();
    };
    shut(0o000);
    let v = json(&run(home.path(), &["status", path, "--json"]));
    shut(0o700);
    let states: std::collections::BTreeMap<&str, &str> = v["data"]["left"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["text"].as_str().unwrap(),
                n["about"][0]["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(states["about a"], "gone", "{v}");
    assert_eq!(states["about b"], "unknown", "{v}");
    assert_eq!(
        v["data"]["left"]["since"]["removed"],
        serde_json::json!(["a.py"]),
        "{v}"
    );
}

#[test]
fn what_settings_files_declare_is_shown_without_running_anything() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let root = project.path();
    let write = |name: &str, content: &str| {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    };
    write(
        "web/package.json",
        r#"{"main":"server.js","scripts":{"start":"node server.js","test":"x"},
            "dependencies":{"express":"4.17.1"},"devDependencies":{"jest":"29"}}"#,
    );
    write(
        "compose.yaml",
        "services:\n  web:\n    build: web\n    environment:\n      - A=1\n  db:\n    image: postgres\nvolumes:\n  data:\n",
    );
    write(
        "tool/go.mod",
        "module x\n\nrequire (\n\texample.com/a v1.0.0\n)\nrequire example.com/b v2\n",
    );
    write("api/requirements.txt", "# pinned\nflask==3.0\n");
    write("api/Dockerfile", "FROM x\nCMD [\"run\"]\n");
    write(
        "core/Cargo.toml",
        "[[bin]]\nname = \"c\"\npath = \"src/c.rs\"\n[dependencies]\nserde = \"1\"\n",
    );
    write("bad/package.json", "{ not json");
    // Credentials in a command are not shown. Built at run time.
    let token = format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4");
    write(
        "key/package.json",
        &format!(r#"{{"scripts":{{"start":"run --token {token}"}}}}"#),
    );
    write(
        "node_modules/dep/package.json",
        r#"{"dependencies":{"not-ours":"1"}}"#,
    );

    let out = run(home.path(), &["map", root.to_str().unwrap(), "--json"]);
    let data = json(&out)["data"].clone();
    let told: std::collections::BTreeSet<String> = data["declared"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let of = |key: &str| d[key].as_str().unwrap_or_default().to_owned();
            format!("{} {} {}", of("kind"), of("name"), of("path"))
        })
        .collect();
    for expected in [
        "service web compose.yaml",
        "service db compose.yaml",
        "entry main web/package.json",
        "entry scripts.start web/package.json",
        "entry CMD api/Dockerfile",
        "entry bin.path core/Cargo.toml",
        "dependency express web/package.json",
        "dependency jest web/package.json",
        "dependency serde core/Cargo.toml",
        "dependency example.com/a v1.0.0 tool/go.mod",
        "dependency example.com/b v2 tool/go.mod",
        "dependency flask==3.0 api/requirements.txt",
    ] {
        assert!(told.contains(expected), "{expected}: {told:#?}");
    }
    assert!(
        !told
            .iter()
            .any(|t| t.contains("not-ours") || t.contains("data")),
        "{told:#?}"
    );
    assert!(!data.to_string().contains(&token), "{data}");
    assert_eq!(data["undeclared"], serde_json::json!(["bad/package.json"]));

    let out = run(home.path(), &["map", root.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    for expected in [
        "Services declared:",
        "Where it starts:",
        "Uses from outside:",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn a_decision_is_proposed_approved_and_replaced_without_losing_the_old_one() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    fs::write(project.path().join("totals.x"), "cents\n").unwrap();
    let folder = project.path().to_str().unwrap().to_owned();
    let decision = |rest: &[&str]| {
        let mut args = vec!["--json", "decision", folder.as_str()];
        args.extend(rest);
        let out = run(home.path(), &args);
        (out.status.code(), json(&out))
    };
    let resume = || json(&run(home.path(), &["--json", "status", &folder]))["data"]["left"].clone();
    let id_of = |answer: &serde_json::Value| answer["data"]["id"].as_str().unwrap().to_owned();

    // A credential in a reason is not kept. Built at run time.
    let token = format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4");
    let why = format!("the bank asks for it {token}");
    let (code, first) = decision(&[
        "show cents",
        "--why",
        &why,
        "--instead-of",
        "show euros",
        "--so",
        "rounding happens once",
        "--by",
        "the team",
        "--about",
        "totals.x",
    ]);
    assert_eq!(code, Some(0), "{first}");
    assert_eq!(first["data"]["state"], "proposed");
    assert_eq!(first["data"]["alternatives"][0], "show euros");
    assert!(!first.to_string().contains(&token), "{first}");
    let first_id = id_of(&first);

    let (code, approved) = decision(&["--approve", &first_id]);
    assert_eq!(code, Some(0), "{approved}");
    assert_eq!(approved["data"]["state"], "approved");
    // Run from a test, so not from a terminal: it is said, not hidden.
    assert_eq!(approved["data"]["history"][1]["channel"], "program");

    // The file it is about changes: still in force, to be looked at again.
    fs::write(project.path().join("totals.x"), "euros\n").unwrap();
    let kept = resume();
    assert_eq!(kept["decisions"][0]["state"], "approved");
    assert_eq!(kept["decisions"][0]["to_review"], true);
    let (_, again) = decision(&["--approve", &first_id]);
    assert_eq!(again["data"]["to_review"], false, "{again}");

    // Writing a decision down does not hide what changed since the last note.
    let out = run(home.path(), &["note", &folder, "where we are"]);
    assert_eq!(out.status.code(), Some(0));
    fs::write(project.path().join("totals.x"), "euros, two places\n").unwrap();
    decision(&["--approve", &first_id]);
    let kept = resume();
    assert_eq!(kept["since"]["changed"], serde_json::json!(["totals.x"]));

    // A proposed replacement does not displace what is in force.
    let (_, second) = decision(&["show euros with two places", "--replaces", &first_id]);
    let second_id = id_of(&second);
    let kept = resume();
    let states: Vec<_> = kept["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["state"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(states, ["approved", "proposed"]);
    decision(&["--approve", &second_id]);
    let kept = resume();
    assert_eq!(kept["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(kept["decisions"][0]["id"], second_id.as_str());

    // The old one is kept, says what replaced it and does not change any more.
    let (_, old) = decision(&["--id", &first_id]);
    assert_eq!(old["data"]["decisions"][0]["state"], "superseded");
    assert_eq!(
        old["data"]["decisions"][0]["replaced_by"],
        second_id.as_str()
    );
    for rest in [
        &["--approve", first_id.as_str()][..],
        &["--reject", first_id.as_str()],
        &["show francs", "--replaces", first_id.as_str()],
    ] {
        let (code, refused) = decision(rest);
        assert_eq!(code, Some(2), "{refused}");
        assert_eq!(refused["error"]["code"], "decision_over");
    }
    let (code, unknown) = decision(&["--approve", "absent"]);
    assert_eq!(
        (code, &unknown["error"]["code"]),
        (Some(2), &"unknown_decision".into())
    );
    // A decision is not closed like something to do.
    let out = run(home.path(), &["note", &folder, "--done", &second_id]);
    assert_eq!(out.status.code(), Some(2));

    let (_, listed) = decision(&[]);
    assert_eq!(listed["data"]["decisions"].as_array().unwrap().len(), 1);
    let (_, all) = decision(&["--all"]);
    // The refused replacement left nothing behind.
    assert_eq!(all["data"]["decisions"].as_array().unwrap().len(), 2);
    let out = run(home.path(), &["status", &folder]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.contains("Decisions in force:"), "{text}");
    assert!(text.contains("show euros with two places"), "{text}");
}

#[test]
fn a_rejected_decision_keeps_why_and_is_not_brought_up() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let folder = project.path().to_str().unwrap().to_owned();
    let out = run(
        home.path(),
        &[
            "--json",
            "decision",
            &folder,
            "rewrite it all",
            "--approved",
        ],
    );
    let id = json(&out)["data"]["id"].as_str().unwrap().to_owned();
    assert_eq!(json(&out)["data"]["state"], "approved");

    let out = run(
        home.path(),
        &[
            "--json",
            "decision",
            &folder,
            "--reject",
            &id,
            "--why",
            "too costly",
        ],
    );
    let answer = json(&out);
    assert_eq!(answer["data"]["state"], "rejected", "{answer}");
    assert_eq!(answer["data"]["history"][1]["reason"], "too costly");
    let kept = json(&run(home.path(), &["--json", "status", &folder]));
    assert_eq!(kept["data"]["left"]["decisions"], serde_json::json!([]));
}

#[test]
fn a_module_is_approved_only_by_a_person_at_a_terminal() {
    let home = TempDir::new().unwrap();
    fs::create_dir_all(home.path().join("modules/mine")).unwrap();
    fs::write(
        home.path().join("modules/mine/module.toml"),
        format!(
            "name = \"mine\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n[tool]\n\
             image = \"example.com/none@sha256:{}\"\nargs = []\n[limits]\nmemory_mib = 64\ntimeout_seconds = 20\n",
            "0".repeat(64)
        ),
    )
    .unwrap();
    // Run by a program, with nothing typed at a terminal.
    for args in [
        ["modules", "trust", "mine"].as_slice(),
        &["modules", "trust", "mine", "--json"],
    ] {
        let out = run(home.path(), args);
        assert_eq!(out.status.code(), Some(2), "{}", everything_printed(&out));
        assert!(!home.path().join("approved-modules").exists());
    }
}

#[test]
fn the_report_is_written_outside_the_project_and_says_what_was_not_seen() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let elsewhere = TempDir::new().unwrap();
    fs::write(project.path().join("app.js"), "let a = 1;\n").unwrap();
    let folder = project.path().to_str().unwrap();
    let said = run(
        home.path(),
        &[
            "note",
            folder,
            "A shop [click](https://example.com/x) <img src=x>",
            "--as",
            "profile",
        ],
    );
    assert_eq!(said.status.code(), Some(0), "{}", everything_printed(&said));

    let out = run(home.path(), &["report", folder]);
    assert_eq!(out.status.code(), Some(0), "{}", everything_printed(&out));
    let report = String::from_utf8(out.stdout).unwrap();
    for part in [
        "# Security report",
        "A shop",
        "NOT done",
        "does not mean there is nothing",
        "gitleaks",
    ] {
        assert!(report.contains(part), "{part}: {report}");
    }
    // What was written becomes neither a link nor markup.
    assert!(!report.contains("https://"), "{report}");
    assert!(!report.contains("[click]"), "{report}");
    assert!(!report.contains(" <img"), "{report}");
    assert!(!report.contains(folder), "{report}");

    let inside = project.path().join("report.md");
    let out = run(
        home.path(),
        &["report", folder, "--output", inside.to_str().unwrap()],
    );
    assert_eq!(out.status.code(), Some(2), "{}", everything_printed(&out));
    assert!(!inside.exists());

    let target = elsewhere.path().join("report.md");
    let arguments = ["report", folder, "--output", target.to_str().unwrap()];
    let out = run(home.path(), &arguments);
    assert_eq!(out.status.code(), Some(0), "{}", everything_printed(&out));
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&target).unwrap().permissions());
    assert_eq!(mode & 0o077, 0);
    // Nothing that is there is written over.
    let out = run(home.path(), &arguments);
    assert_eq!(out.status.code(), Some(2), "{}", everything_printed(&out));
}

#[test]
fn status_says_where_the_work_stands_and_what_is_next() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    std::fs::write(project.path().join("app.js"), "let a = 1;\n").unwrap();
    let path = project.path().to_str().unwrap();

    let out = run(home.path(), &["status", path]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("Tools: not run yet"), "{text}");
    assert!(text.contains("Next: `rustcry audit`"), "{text}");

    let answer = json(&run(home.path(), &["status", path, "--json"]));
    assert_eq!(answer["data"]["next"], "check", "{answer}");
}

#[test]
fn an_unknown_focus_of_an_investigation_is_refused_before_anything_leaves() {
    let home = TempDir::new().unwrap();
    let out = run(home.path(), &["audit", ".", "--focus", "nothing"]);
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(
        said.contains("access, data, secrets, exposed or again"),
        "{said}"
    );
}

#[test]
#[cfg(target_arch = "x86_64")]
fn status_structure_coverage_distinguishes_installing_from_running() {
    use std::os::unix::fs::PermissionsExt;

    let (home, project, bin) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    fs::write(project.path().join("app.py"), "def sample(): pass\n").unwrap();
    let podman = bin.path().join("podman");
    let image_status = bin.path().join("image-status");
    fs::write(
        &podman,
        format!(
            "#!/bin/sh\ncase \"$1\" in\nimage) read code < '{}'; exit \"$code\";;\ninfo) echo true;;\nesac\n",
            image_status.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&podman, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_rustcry"))
            .args(args)
            .env("RUSTCRY_HOME", home.path())
            .env("PATH", bin.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", everything_printed(&out));
        json(&out)
    };
    let coverage = || {
        run(&["map", project.path().to_str().unwrap(), "--json"])["data"]["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["capability"] == "structure")
            .unwrap()
            .clone()
    };

    fs::write(&image_status, "1\n").unwrap();
    let missing = coverage();
    assert_eq!(missing["state"], "unavailable", "{missing}");
    assert!(
        missing["reason"]
            .as_str()
            .unwrap()
            .contains("rustcry modules install structure"),
        "{missing}"
    );
    fs::write(&image_status, "0\n").unwrap();
    assert_eq!(coverage()["state"], "unavailable");
    run(&["modules", "install", "structure", "--json"]);
    let ready = coverage();
    assert_eq!(ready["state"], "not_run", "{ready}");
    assert!(ready["reason"].as_str().unwrap().contains("rustcry check"));
    fs::write(&image_status, "125\n").unwrap();
    let unknown = coverage();
    assert_ne!(unknown["state"], "not_run", "{unknown}");
    assert!(
        !unknown["reason"]
            .as_str()
            .unwrap()
            .contains("modules install"),
        "{unknown}"
    );
}
