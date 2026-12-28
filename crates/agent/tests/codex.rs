//! The Codex provider against a made-up `app-server`, a shell script that says
//! what each test needs. No account, no network and no real program.

#![allow(clippy::unwrap_used)] // test helpers

use rustcry_agent::{
    Cancel, CheckRequest, Codex, Conversation, INSTRUCTIONS, Language, Person, Provider,
    ProviderError, Question, Step, ToolResult, ToolSpec, Tools, tools,
};
use rustcry_engine::{Engine, Role};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const CLOSED: &str = r#"{"thread":{"id":"t1"},"model":"made-up-1","isolatedDynamicTools":true,"instructionSources":[],"approvalPolicy":"never","sandbox":{"type":"readOnly"}}"#;

/// What the fake says when a question reaches it: a call for `brief`.
const CALLS_BRIEF: &str = r#"
say '{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"u1","items":[],"status":"inProgress"}}}'
say '{"method":"item/started","params":{"threadId":"t1","turnId":"u1","item":{"type":"userMessage","id":"i1","content":[]}}}'
say '{"id":100,"method":"item/tool/call","params":{"threadId":"t1","turnId":"u1","callId":"c1","tool":"brief","namespace":null,"arguments":{}}}'
"#;

const ANSWERS: &str = r#"
say '{"method":"item/completed","params":{"threadId":"t1","turnId":"u1","item":{"type":"agentMessage","id":"i2","phase":"commentary","text":"Let me look."}}}'
say '{"method":"item/completed","params":{"threadId":"t1","turnId":"u1","item":{"type":"agentMessage","id":"i3","phase":"final_answer","text":"Vi o ficheiro app.js:1."}}}'
say '{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"u1","items":[],"status":"completed"}}}'
"#;

struct Fake {
    dir: TempDir,
    project: TempDir,
    /// The data folder of the engine.
    data: TempDir,
}

impl Fake {
    /// A program that answers `thread` to `thread/start`, runs `on_turn` at a
    /// question and `on_reply` when a tool is answered.
    fn new(thread: &str, on_turn: &str, on_reply: &str) -> Self {
        let fake = Self {
            dir: TempDir::new().unwrap(),
            project: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
        };
        let dir = fake.dir.path().display();
        let script = format!(
            r#"#!/bin/sh
dir='{dir}'
env > "$dir/env"
echo $$ > "$dir/pid"
ls -A > "$dir/listing"
pwd > "$dir/cwd"
say() {{ printf '%s\n' "$1"; }}
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/log"
  id=${{line#'{{"id":'}}
  id=${{id%%,*}}
  case "$line" in
    *'"method":"initialize"'*) say "{{\"id\":$id,\"result\":{{}}}}" ;;
    *'"method":"thread/start"'*) say "{{\"id\":$id,\"result\":$(cat "$dir/thread")}}" ;;
    *'"method":"turn/start"'*)
      say "{{\"id\":$id,\"result\":{{\"turn\":{{\"id\":\"u1\"}}}}}}"
      . "$dir/on_turn" ;;
    *'"success":'*) . "$dir/on_reply" ;;
  esac
done
"#
        );
        fs::write(fake.file("codex"), script).unwrap();
        fs::set_permissions(fake.file("codex"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(fake.file("thread"), thread).unwrap();
        fs::write(fake.file("on_turn"), on_turn).unwrap();
        fs::write(fake.file("on_reply"), on_reply).unwrap();
        fs::write(fake.project.path().join("app.js"), "let a = 1;\n").unwrap();
        fake
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn codex(&self) -> Codex {
        Codex::with_program(
            self.file("codex"),
            self.project.path(),
            self.data.path(),
            Language::Portuguese,
        )
        .unwrap()
    }

    /// Every message the program received.
    fn received(&self) -> Vec<Value> {
        fs::read_to_string(self.file("log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn methods(&self) -> Vec<String> {
        self.received()
            .iter()
            .map(|message| message["method"].as_str().unwrap_or("reply").to_owned())
            .collect()
    }

    /// Waits for the program to have received `method`.
    fn wait_for(&self, method: &str) {
        let since = Instant::now();
        while !self.methods().iter().any(|m| m == method) {
            assert!(since.elapsed() < Duration::from_secs(20), "no {method}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn running(&self) -> bool {
        let pid = fs::read_to_string(self.file("pid")).unwrap();
        Path::new("/proc").join(pid.trim()).exists()
    }
}

#[derive(Default)]
struct Used(Vec<String>);

impl Tools for Used {
    fn call(&mut self, name: &str, _: &Value) -> ToolResult {
        self.0.push(name.to_owned());
        ToolResult {
            text: "made-up result".to_owned(),
            ok: true,
        }
    }
}

struct Silent;

impl Person for Silent {
    fn approve(&mut self, _: &CheckRequest) -> bool {
        false
    }

    fn saw(&mut self, _: &Step) {}
}

fn ask(codex: &mut Codex, used: &mut Used, cancel: &Cancel) -> Result<String, ProviderError> {
    let specs: Vec<ToolSpec> = tools();
    let question = Question {
        instructions: INSTRUCTIONS,
        tools: &specs,
        text: "is there a flaw?",
    };
    codex.ask(&question, used, cancel)
}

#[test]
fn live_text_belongs_to_the_current_turn_but_completed_items_supply_the_answer() {
    struct Watching {
        steps: Vec<Step>,
        saw_draft: PathBuf,
    }

    impl Person for Watching {
        fn approve(&mut self, _: &CheckRequest) -> bool {
            false
        }

        fn saw(&mut self, step: &Step) {
            if matches!(step, Step::AnswerDraft { text } if text == "First") {
                fs::write(&self.saw_draft, "").unwrap();
            }
            self.steps.push(step.clone());
        }
    }

    let mut script = String::from(
        r#"say '{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"u2"}}}'
"#,
    );
    let first = "ghp_a1B";
    let second = "2c3D4e5F6g7H8i9J0k1L";
    let begins = format!("First {first}");
    let continues = format!("{second} message\nPending draft");
    for (thread, turn, item, delta) in [
        ("t2", "u1", "i3", "Other thread\n"),
        ("t1", "u2", "i3", "Other turn\n"),
        ("t1", "u1", "i2", &begins),
        ("t1", "u1", "i2", &continues),
        ("t1", "u1", "i3", "Next message\n"),
    ] {
        let notification = json!({
            "method": "item/agentMessage/delta",
            "params": {"threadId": thread, "turnId": turn, "itemId": item, "delta": delta}
        });
        script.push_str(&format!("say '{notification}'\n"));
        if delta == begins {
            script.push_str(
                r#"left=200
while [ ! -e "$dir/saw-draft" ] && [ "$left" -gt 0 ]; do
  sleep 0.02
  left=$((left - 1))
done
[ -e "$dir/saw-draft" ] || exit 1
"#,
            );
        }
    }
    script.push_str(ANSWERS);
    let fake = Fake::new(CLOSED, &script, "");
    let engine = Engine::new(fake.data.path().to_path_buf(), Vec::new());
    let mut conversation = Conversation::new(engine, fake.project.path()).unwrap();
    let mut person = Watching {
        steps: Vec::new(),
        saw_draft: fake.file("saw-draft"),
    };
    let answer = conversation
        .ask(
            "Is there a flaw?",
            &mut fake.codex(),
            &mut person,
            &Cancel::default(),
        )
        .unwrap();
    assert_eq!(answer.text, "Vi o ficheiro app.js:1.");
    assert!(
        matches!(
            person.steps.as_slice(),
            [
                Step::AnswerDraft { text: first },
                Step::AnswerLine { text: line },
                Step::AnswerDraft { text: pending },
                Step::AnswerDraft { text: cleared },
                Step::AnswerLine { text: next }
            ] if first == "First" && line.starts_with("First") && line.ends_with("message")
                && !line.contains("ghp_") && !line.contains(second) && pending == "Pending"
                && cleared.is_empty() && next == "Next message"
        ),
        "{:?}",
        person.steps
    );
}

#[test]
fn a_question_goes_through_one_tool_to_an_answer_and_the_next_keeps_the_thread() {
    let fake = Fake::new(CLOSED, CALLS_BRIEF, ANSWERS);
    let data = TempDir::new().unwrap();
    let engine = Engine::new(data.path().to_path_buf(), Vec::new());
    let mut conversation = Conversation::new(engine, fake.project.path()).unwrap();
    let mut codex = fake.codex();

    for question in ["há alguma falha?", "e mais?"] {
        let answer = conversation
            .ask(question, &mut codex, &mut Silent, &Cancel::default())
            .unwrap();
        assert_eq!(answer.text, "Vi o ficheiro app.js:1.");
    }
    assert!(fake.running() && codex.remembers());

    assert_eq!(
        fake.methods(),
        [
            "initialize",
            "initialized",
            "thread/start",
            "turn/start",
            "reply",
            "turn/start",
            "reply"
        ]
    );
    let received = fake.received();
    assert_eq!(
        received[0]["params"]["capabilities"]["experimentalApi"],
        true
    );
    let thread = &received[2]["params"];
    for (key, value) in [
        ("approvalPolicy", json!("never")),
        ("sandbox", json!("read-only")),
        ("ephemeral", json!(true)),
        ("isolatedDynamicTools", json!(true)),
        ("environments", json!([])),
        ("allowProviderModelFallback", json!(false)),
        ("baseInstructions", json!(INSTRUCTIONS)),
    ] {
        assert_eq!(thread[key], value, "{key}");
    }
    assert!(
        thread["developerInstructions"]
            .as_str()
            .unwrap()
            .contains("European Portuguese")
    );
    let offered: Vec<&str> = thread["dynamicTools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        offered,
        [
            "brief",
            "search",
            "read",
            "note",
            "request_check",
            "modules",
            "suspect",
            "assess",
            "profile"
        ]
    );
    assert_eq!(
        received[3]["params"]["input"],
        json!([{"type": "text", "text": "há alguma falha?"}])
    );
    let reply = &received[4];
    assert_eq!(reply["id"], 100);
    assert_eq!(reply["result"]["success"], true);
    let given = reply["result"]["contentItems"][0]["text"].as_str().unwrap();
    assert!(
        given.starts_with("<project-data tool=\"brief\">"),
        "{given}"
    );

    // It worked in an empty folder of its own, not in the project.
    let folder = fs::read_to_string(fake.file("cwd")).unwrap();
    assert_eq!(thread["cwd"].as_str().unwrap(), folder.trim());
    assert_eq!(fs::read_to_string(fake.file("listing")).unwrap(), "");
    assert!(!Path::new(folder.trim()).starts_with(fake.project.path()));
    // And was told nothing else of the environment.
    for line in fs::read_to_string(fake.file("env")).unwrap().lines() {
        let name = line.split('=').next().unwrap();
        assert!(
            [
                "HOME",
                "PATH",
                "LANG",
                "LC_ALL",
                "CODEX_HOME",
                "PWD",
                "SHLVL",
                "OLDPWD",
                "_"
            ]
            .contains(&name),
            "{name}"
        );
    }

    let id = conversation.id().unwrap().to_owned();
    let kept = Engine::new(data.path().to_path_buf(), Vec::new())
        .conversation(fake.project.path(), &id)
        .unwrap();
    assert!(kept.iter().all(|m| m.model == "made-up-1"));
    assert!(kept.iter().all(|m| m.provider == "codex"));
    assert_eq!(kept.iter().filter(|m| m.role == Role::Answer).count(), 2);

    drop(codex);
    assert!(!fake.running());
    // The same private folder stays, in the data of the engine, still empty.
    let room = fake.data.path().canonicalize().unwrap().join("ai-room");
    assert_eq!(Path::new(folder.trim()), room);
    let kept = fs::metadata(&room).unwrap();
    assert_eq!(kept.permissions().mode() & 0o777, 0o700);
    assert!(fs::read_dir(&room).unwrap().next().is_none());
}

/// Leaves something where the program is to work.
type Spoil<'a> = &'a dyn Fn(&Path);

#[test]
fn a_folder_to_work_in_that_is_not_empty_or_is_a_link_is_refused() {
    let elsewhere = TempDir::new().unwrap();
    let cases: [(&str, Spoil<'_>); 3] = [
        ("has files in it", &|room| {
            fs::create_dir(room).unwrap();
            fs::write(room.join(".hidden"), "").unwrap();
        }),
        ("is a link or not a folder", &|room| {
            std::os::unix::fs::symlink(elsewhere.path(), room).unwrap();
        }),
        ("is a link or not a folder", &|room| {
            fs::write(room, "").unwrap();
        }),
    ];
    for (why, spoil) in cases {
        let fake = Fake::new(CLOSED, CALLS_BRIEF, ANSWERS);
        spoil(&fake.data.path().join("ai-room"));
        let refused = ask(&mut fake.codex(), &mut Used::default(), &Cancel::default())
            .unwrap_err()
            .to_string();
        assert!(refused.contains(why), "{refused}");
        // It says where the folder is.
        assert!(refused.ends_with("/ai-room)"), "{refused}");
        // The program was never started.
        assert!(!fake.file("pid").exists(), "{why}");
    }

    // Looked at again before each start, and made private when it is not.
    let fake = Fake::new(CLOSED, "exit 0", "");
    let room = fake.data.path().join("ai-room");
    fs::create_dir(&room).unwrap();
    fs::set_permissions(&room, fs::Permissions::from_mode(0o755)).unwrap();
    let mut codex = fake.codex();
    let _ = ask(&mut codex, &mut Used::default(), &Cancel::default());
    let mode = fs::metadata(&room).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    fs::write(room.join("left"), "").unwrap();
    let refused = ask(&mut codex, &mut Used::default(), &Cancel::default()).unwrap_err();
    assert!(refused.to_string().contains("has files in it"), "{refused}");
}

#[test]
fn an_answer_that_comes_in_parts_is_kept_whole() {
    let parts = r#"
say '{"method":"item/completed","params":{"threadId":"t1","turnId":"u1","item":{"type":"agentMessage","id":"i2","phase":"partial_answer","text":"First flaw."}}}'
say '{"method":"item/completed","params":{"threadId":"t1","turnId":"u1","item":{"type":"agentMessage","id":"i3","phase":"final_answer","text":"Second flaw."}}}'
say '{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"u1","items":[],"status":"completed"}}}'
"#;
    let fake = Fake::new(CLOSED, parts, "");
    let answer = ask(&mut fake.codex(), &mut Used::default(), &Cancel::default()).unwrap();
    assert_eq!(answer, "First flaw.\n\nSecond flaw.");
}

#[test]
fn what_the_program_started_ends_with_it() {
    // It reads nothing, so closing the input does not end it.
    let leaves = r#"
sleep 300 </dev/null >/dev/null 2>&1 &
echo $! > "$dir/left"
say '{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"u1","items":[{"type":"agentMessage","id":"i","text":"x"}],"status":"completed"}}}'
"#;
    let fake = Fake::new(CLOSED, leaves, "");
    let mut codex = fake.codex();
    // The answer is beside the point: the item has no event of its own.
    let _ = ask(&mut codex, &mut Used::default(), &Cancel::default());
    let left = fs::read_to_string(fake.file("left")).unwrap();
    let stat = Path::new("/proc").join(left.trim()).join("stat");
    let runs = || fs::read_to_string(&stat).is_ok_and(|line| !line.contains(") Z "));
    drop(codex);
    let since = Instant::now();
    while runs() {
        assert!(since.elapsed() < Duration::from_secs(20), "left running");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn nothing_is_sent_to_a_program_that_does_not_confirm_it_is_closed() {
    for (thread, why) in [
        (
            CLOSED.replace(
                "\"isolatedDynamicTools\":true",
                "\"isolatedDynamicTools\":false",
            ),
            "only the tools of RustCry",
        ),
        (
            CLOSED.replace("\"isolatedDynamicTools\":true,", ""),
            "only the tools of RustCry",
        ),
        (
            CLOSED.replace(
                "\"instructionSources\":[]",
                "\"instructionSources\":[\"/x/AGENTS.md\"]",
            ),
            "instructions of its own",
        ),
        (
            CLOSED.replace("\"instructionSources\":[],", ""),
            "loaded no instructions",
        ),
        (
            CLOSED.replace("\"instructionSources\":[]", "\"instructionSources\":null"),
            "loaded no instructions",
        ),
        (
            CLOSED.replace("readOnly", "dangerFullAccess"),
            "read-only rules",
        ),
    ] {
        let fake = Fake::new(&thread, CALLS_BRIEF, ANSWERS);
        let data = TempDir::new().unwrap();
        let engine = Engine::new(data.path().to_path_buf(), Vec::new());
        let mut conversation = Conversation::new(engine, fake.project.path()).unwrap();
        let mut codex = fake.codex();
        for _ in 0..2 {
            let refused = conversation
                .ask(
                    "a secret question",
                    &mut codex,
                    &mut Silent,
                    &Cancel::default(),
                )
                .unwrap_err()
                .to_string();
            assert!(refused.contains(why), "{refused}");
            assert!(refused.contains("nothing was sent"), "{refused}");
        }
        // Started once, told nothing of the question, and gone.
        assert_eq!(
            fake.methods(),
            ["initialize", "initialized", "thread/start"]
        );
        assert!(
            !fs::read_to_string(fake.file("log"))
                .unwrap()
                .contains("secret question")
        );
        assert!(!fake.running());
        assert_eq!(conversation.id(), None);
    }
}

#[test]
fn anything_but_our_tools_ends_the_conversation() {
    let call = |method: &str, params: &str| {
        format!(r#"say '{{"id":7,"method":"{method}","params":{params}}}'"#)
    };
    let item = |kind: &str| {
        format!(
            r#"say '{{"method":"item/started","params":{{"threadId":"t1","turnId":"u1","item":{{"type":"{kind}","id":"i"}}}}}}'"#
        )
    };
    for on_turn in [
        call(
            "item/commandExecution/requestApproval",
            r#"{"threadId":"t1","command":"id"}"#,
        ),
        call("applyPatchApproval", "{}"),
        call(
            "item/tool/call",
            r#"{"threadId":"t1","turnId":"u1","callId":"c","tool":"run_command","arguments":{}}"#,
        ),
        call(
            "item/tool/call",
            r#"{"threadId":"t1","turnId":"u1","callId":"c","tool":"read","namespace":"other","arguments":{}}"#,
        ),
        r#"say '{"method":"hook/started","params":{"threadId":"t1"}}'"#.to_owned(),
        item("commandExecution"),
        item("fileChange"),
        item("mcpToolCall"),
        item("webSearch"),
        item("somethingNew"),
    ] {
        let fake = Fake::new(CLOSED, &on_turn, "");
        let mut codex = fake.codex();
        let mut used = Used::default();
        let stopped = ask(&mut codex, &mut used, &Cancel::default()).unwrap_err();
        assert!(
            matches!(stopped, ProviderError::Unsafe(_)),
            "{on_turn}: {stopped}"
        );
        assert_eq!(used.0, Vec::<String>::new(), "{on_turn}");
        assert!(!fake.running(), "{on_turn}");
        // Never answered, and nothing else is asked of it.
        assert!(!fake.methods().contains(&"reply".to_owned()), "{on_turn}");
        assert_eq!(
            ask(&mut codex, &mut used, &Cancel::default()).unwrap_err(),
            stopped
        );
        let asked = fake.methods();
        assert_eq!(asked.iter().filter(|m| *m == "turn/start").count(), 1);
    }
}

#[test]
fn a_limit_is_said_plainly_and_a_refusal_is_not_asked_again() {
    let failed = |info: &str| {
        format!(
            r#"
say '{{"method":"error","params":{{"threadId":"t1","turnId":"u1","willRetry":false,"error":{{"message":"made-up reason","codexErrorInfo":"{info}"}}}}}}'
say '{{"method":"turn/completed","params":{{"threadId":"t1","turn":{{"id":"u1","items":[],"status":"failed"}}}}}}'
"#
        )
    };
    for (info, expected) in [
        (
            "usageLimitExceeded",
            ProviderError::UsageLimit("made-up reason".to_owned()),
        ),
        (
            "cyberPolicy",
            ProviderError::Refused("made-up reason".to_owned()),
        ),
    ] {
        let fake = Fake::new(CLOSED, &failed(info), "");
        let mut codex = fake.codex();
        let error = ask(&mut codex, &mut Used::default(), &Cancel::default()).unwrap_err();
        assert_eq!(error, expected);
        // Sent once; the thread is still there for another question.
        let asked = fake.methods();
        assert_eq!(asked.iter().filter(|m| *m == "turn/start").count(), 1);
        assert!(fake.running());
    }
}

#[test]
fn another_model_a_dead_program_and_a_silent_one_are_errors() {
    let rerouted = r#"say '{"method":"model/rerouted","params":{"threadId":"t1","turnId":"u1","fromModel":"made-up-1","toModel":"made-up-0","reason":"highRiskCyberActivity"}}'"#;
    for (on_turn, expected) in [
        (
            rerouted,
            ProviderError::Rerouted {
                from: "made-up-1".to_owned(),
                to: "made-up-0".to_owned(),
            },
        ),
        (
            "exit 0",
            ProviderError::Failed("its program ended".to_owned()),
        ),
        (
            "say 'not json'",
            ProviderError::Failed("it did not speak the expected protocol".to_owned()),
        ),
        (":", ProviderError::Silent),
    ] {
        let fake = Fake::new(CLOSED, on_turn, "");
        let mut codex = fake.codex().silence(Duration::from_secs(2));
        let error = ask(&mut codex, &mut Used::default(), &Cancel::default()).unwrap_err();
        assert_eq!(error, expected, "{on_turn}");
        assert!(!fake.running(), "{on_turn}");
    }
}

/// Stops the question while it is being served.
struct Cancels<'a>(&'a Cancel);

impl Tools for Cancels<'_> {
    fn call(&mut self, _: &str, _: &Value) -> ToolResult {
        self.0.cancel();
        ToolResult {
            text: "made-up result".to_owned(),
            ok: true,
        }
    }
}

#[test]
fn a_cancel_interrupts_the_question_and_kills_the_program() {
    let fake = Fake::new(CLOSED, CALLS_BRIEF, ANSWERS);
    let mut codex = fake.codex();
    let cancel = Cancel::default();
    let specs = tools();
    let question = Question {
        instructions: INSTRUCTIONS,
        tools: &specs,
        text: "is there a flaw?",
    };
    let error = codex
        .ask(&question, &mut Cancels(&cancel), &cancel)
        .unwrap_err();
    assert_eq!(error, ProviderError::Cancelled);
    // The tool was never answered.
    assert_eq!(fake.methods().last().unwrap(), "turn/interrupt");
    assert_eq!(fake.received().last().unwrap()["params"]["turnId"], "u1");
    assert!(!fake.running());
}

#[test]
fn a_cancel_is_seen_while_the_program_says_nothing() {
    let fake = Fake::new(CLOSED, ":", "");
    let mut codex = fake.codex();
    let cancel = Cancel::default();
    let error = thread::scope(|scope| {
        scope.spawn(|| {
            fake.wait_for("turn/start");
            cancel.cancel();
        });
        ask(&mut codex, &mut Used::default(), &cancel).unwrap_err()
    });
    assert_eq!(error, ProviderError::Cancelled);
    assert!(!fake.running());
}

#[test]
fn a_program_that_is_not_there_is_said_so() {
    let project = TempDir::new().unwrap();
    let data = TempDir::new().unwrap();
    let error = Codex::with_program(
        "/not/there/codex",
        project.path(),
        data.path(),
        Language::English,
    )
    .unwrap_err();
    assert!(matches!(error, ProviderError::Unavailable(_)), "{error}");
}

#[test]
fn the_chosen_model_and_effort_are_asked_for_and_what_was_used_is_kept() {
    let used = r#"
say '{"method":"thread/tokenUsage/updated","params":{"threadId":"t1","turnId":"u1","tokenUsage":{"modelContextWindow":200000,"last":{"totalTokens":50000},"total":{"inputTokens":40000,"outputTokens":900}}}}'
"#;
    let fake = Fake::new(CLOSED, CALLS_BRIEF, &format!("{used}{ANSWERS}"));
    let mut codex = fake.codex();
    codex.prefer(Some("made-up-1".into()), Some("high".into()));
    ask(&mut codex, &mut Used::default(), &Cancel::default()).unwrap();

    let received = fake.received();
    let params = |method: &str| &received.iter().find(|m| m["method"] == method).unwrap()["params"];
    assert_eq!(params("thread/start")["model"], "made-up-1");
    assert_eq!(params("turn/start")["effort"], "high");
    let usage = codex.usage().unwrap();
    assert_eq!((usage.input, usage.output), (40_000, 900));
    assert_eq!(usage.context, Some((50_000, 200_000)));
}
