//! `rustcry ask` against a made-up `app-server`, a shell script. No account, no
//! network, no real program and no container.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    process::{Command, Output},
};
use tempfile::TempDir;

/// Answers a question by asking for one tool and then saying it is done.
const SERVER: &str = r#"#!/bin/sh
say() { printf '%s\n' "$1"; }
while IFS= read -r line; do
  id=${line#'{"id":'}
  id=${id%%,*}
  case "$line" in
    *'"method":"initialize"'*) say "{\"id\":$id,\"result\":{}}" ;;
    *'"method":"thread/start"'*)
      say "{\"id\":$id,\"result\":{\"thread\":{\"id\":\"t1\"},\"model\":\"made-up-1\",\"isolatedDynamicTools\":true,\"instructionSources\":[],\"approvalPolicy\":\"never\",\"sandbox\":{\"type\":\"readOnly\"}}}" ;;
    *'"method":"turn/start"'*)
      say "{\"id\":$id,\"result\":{\"turn\":{\"id\":\"u1\"}}}"
      say '{"id":100,"method":"item/tool/call","params":{"threadId":"t1","turnId":"u1","callId":"c1","tool":"request_check","namespace":null,"arguments":{"why":"to read the files"}}}' ;;
    *'"success":'*)
      say '{"method":"item/completed","params":{"threadId":"t1","turnId":"u1","item":{"type":"agentMessage","id":"i3","phase":"final_answer","text":"First line.\u001b[2J\nSecond line."}}}'
      say '{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"u1","items":[],"status":"completed"}}}' ;;
  esac
done
"#;

struct Setup {
    home: TempDir,
    project: TempDir,
    /// Holds the made-up program, and is all the `PATH` there is: no tool of
    /// this computer can be reached.
    programs: TempDir,
}

impl Setup {
    fn new() -> Self {
        let setup = Self {
            home: TempDir::new().unwrap(),
            project: TempDir::new().unwrap(),
            programs: TempDir::new().unwrap(),
        };
        let program = setup.programs.path().join("codex");
        fs::write(&program, SERVER).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(setup.project.path().join("app.js"), "let a = 1;\n").unwrap();
        setup
    }

    fn ask(&self, more: &[&str]) -> Output {
        let mut arguments = vec!["ask", "--allow-send"];
        arguments.extend(more);
        self.command(&arguments).output().unwrap()
    }

    /// `rustcry`, with the project after the name of the command.
    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rustcry"));
        command
            .args(arguments.first())
            .arg(self.project.path())
            .args(arguments.iter().skip(1))
            .env("RUSTCRY_HOME", self.home.path())
            .env("XDG_CONFIG_HOME", self.home.path())
            .env("RUSTCRY_CODEX", self.programs.path().join("codex"))
            .env("PATH", self.programs.path());
        command
    }
}

/// A module of the person's, approved.
fn own_module(data: &std::path::Path) {
    let folder = data.join("modules/mine");
    fs::create_dir_all(&folder).unwrap();
    let text = format!(
        "name = \"mine\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n\
         [tool]\nimage = \"example.com/none@sha256:{}\"\nargs = []\n\
         [limits]\nmemory_mib = 64\ntimeout_seconds = 20\n",
        "0".repeat(64)
    );
    fs::write(folder.join("module.toml"), text).unwrap();
    let engine = rustcry_engine::Engine::new(data.to_path_buf(), Vec::new());
    let digest = engine.module_request("mine").unwrap().digest;
    engine
        .approve_module("mine", &digest, rustcry_engine::Channel::Terminal)
        .unwrap();
}

#[test]
fn ask_shows_the_steps_and_the_answer_and_runs_no_check_unless_allowed() {
    let setup = Setup::new();

    // With a module of the person's, a check waits for a yes.
    own_module(setup.home.path());
    let out = setup.ask(&["is there a flaw?"]);

    let (said, steps) = (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    );
    assert_eq!(out.status.code(), Some(0), "{steps}");
    assert!(
        said.starts_with("AI (codex, made-up-1) answered:\n\n  First line.\\u{1b}[2J\n  Second"),
        "{said:?}"
    );
    for part in [
        "to Codex (OpenAI)",
        "to read the files",
        "not allowed: give --allow-check",
        "no check was run",
    ] {
        assert!(steps.contains(part), "{part}: {steps}");
    }

    let out = setup.ask(&["is there a flaw?", "--allow-check", "--json"]);

    assert_eq!(out.status.code(), Some(0));
    let data = &serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"];
    assert_eq!(data["provider"], "codex");
    assert_eq!(data["answer"], "First line.\\u{1b}[2J\nSecond line.");
    let steps = data["steps"].to_string();
    assert!(steps.contains("allowed by --allow-check"), "{steps}");
    // Allowed and not run: the person is told why, not only the AI.
    assert!(
        steps.contains("the check could not run: Podman was not found"),
        "{steps}"
    );
    assert!(!data["conversation"].as_str().unwrap().is_empty());
}

#[test]
fn an_ai_that_is_not_there_is_an_error_and_nothing_is_sent() {
    let setup = Setup::new();
    fs::remove_file(setup.programs.path().join("codex")).unwrap();

    let out = setup.ask(&["is there a flaw?", "--json"]);

    assert_eq!(out.status.code(), Some(2));
    let error = &serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"];
    assert_eq!(error["code"], "ai");
    assert!(error["message"].as_str().unwrap().contains("not found"));
}

#[test]
fn a_conversation_is_gone_on_with_listed_and_deleted_from_the_command_line() {
    let setup = Setup::new();
    let run = |arguments: &[&str]| {
        let out = setup.command(arguments).output().unwrap();
        let data = serde_json::from_slice::<Value>(&out.stdout).unwrap();
        (out.status.code(), data)
    };

    // With nothing kept there is nothing to go on with, and no AI is asked.
    let (code, said) = run(&["ask", "and then?", "--continue", "--allow-send", "--json"]);
    assert_eq!(code, Some(2));
    assert_eq!(said["error"]["code"], "unknown_conversation");

    let (_, first) = run(&["ask", "is there a flaw?", "--allow-send", "--json"]);
    let out = setup.ask(&["and now?", "--continue", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let second = serde_json::from_slice::<Value>(&out.stdout).unwrap();
    assert_eq!(
        second["data"]["conversation"],
        first["data"]["conversation"]
    );
    let steps = String::from_utf8(out.stderr).unwrap();
    assert!(steps.contains("are sent again"), "{steps}");
    assert!(
        steps.contains("Going on with conversation 1: is there a flaw?"),
        "{steps}"
    );
    assert!(
        steps.contains("sent to the AI again, filtered (2)"),
        "{steps}"
    );
    // The room the program worked in is in the data of the engine, and stays.
    let room = setup.home.path().join("ai-room");
    assert!(fs::read_dir(&room).unwrap().next().is_none());

    let (_, listed) = run(&["talks", "--json"]);
    let talks = listed["data"]["conversations"].as_array().unwrap();
    assert_eq!(talks.len(), 1);
    assert_eq!(talks[0]["number"], 1);
    assert_eq!(talks[0]["first_question"], "is there a flaw?");

    let (code, said) = run(&["talks", "--delete", "9", "--json"]);
    assert_eq!(code, Some(2));
    assert_eq!(said["error"]["code"], "unknown_conversation");
    let (code, _) = run(&["talks", "--delete", "1", "--json"]);
    assert_eq!(code, Some(0));
    let (_, listed) = run(&["talks", "--json"]);
    assert_eq!(listed["data"]["conversations"].as_array().unwrap().len(), 0);
}

#[test]
fn nothing_is_sent_without_a_yes() {
    let setup = Setup::new();
    let out = setup
        .command(&["ask", "is there a flaw?"])
        .output()
        .unwrap();
    // The exit code of what needs a yes, and no answer of the AI.
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());
    let out = setup.command(&["audit"]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    let program = setup.programs.path().join("codex");
    fs::write(&program, "#!/bin/sh\ntouch \"$0.ran\"\n").unwrap();
    setup.command(&["ask", "?"]).output().unwrap();
    assert!(!program.with_extension("ran").exists());
}

#[test]
fn a_yes_for_one_program_is_not_a_yes_for_the_one_the_environment_names() {
    let setup = Setup::new();
    let config = setup.home.path().join("rustcry");
    fs::create_dir_all(&config).unwrap();
    let project = setup.project.path().canonicalize().unwrap();
    let kept = format!(
        "ai_program = \"codex2\"\n[sending]\n\"{}\" = [\"codex2\"]\n",
        project.display()
    );
    fs::write(config.join("config.toml"), kept).unwrap();
    // The variable names another program than the one that was agreed to.
    let out = setup.command(&["ask", "?"]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    let out = setup
        .command(&["ask", "?", "--account", "codex2", "--allow-send"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn forgetting_a_project_takes_back_the_yes() {
    let setup = Setup::new();
    let config = setup.home.path().join("rustcry");
    fs::create_dir_all(&config).unwrap();
    let project = setup.project.path().canonicalize().unwrap();
    let kept = format!("[sending]\n\"{}\" = [\"codex\"]\n", project.display());
    fs::write(config.join("config.toml"), kept).unwrap();
    setup.ask(&["is there a flaw?"]);
    let out = setup.command(&["forget", "--yes"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let left = fs::read_to_string(config.join("config.toml")).unwrap();
    assert!(!left.contains(project.to_str().unwrap()), "{left}");
}
