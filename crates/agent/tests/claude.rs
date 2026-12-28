//! The Claude Code provider against a made-up program, a shell script that says
//! what each test needs; the test takes the part of the bridge. No account, no
//! network and no real program.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::type_complexity)] // test helpers

use rustcry_agent::{
    Cancel, CheckRequest, Claude, Conversation, INSTRUCTIONS, Language, Person, Provider,
    ProviderError, Question, Step, ToolResult, ToolSpec, Tools, tools,
};
use rustcry_engine::Engine;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(20);

/// What the program says it loaded when it has only what is ours.
fn closed() -> Value {
    let names: Vec<String> = tools()
        .iter()
        .map(|t| format!("mcp__rustcry__{}", t.name))
        .collect();
    json!({
        "type": "system", "subtype": "init", "model": "made-up-1",
        "tools": names, "mcp_servers": [{"name": "rustcry", "status": "connected"}],
        "plugins": [],
    })
}

fn done(text: &str) -> Value {
    json!({"type": "result", "subtype": "success", "is_error": false, "result": text})
}

fn says(content: Value) -> Value {
    json!({"type": "assistant", "message": {"model": "made-up-1", "content": [content]}})
}

fn stream(event: Value) -> Value {
    json!({"type": "stream_event", "event": event, "parent_tool_use_id": null})
}

fn starts(model: &str) -> Value {
    stream(json!({"type": "message_start", "message": {"model": model}}))
}

fn delta(kind: &str, text: &str) -> Value {
    stream(json!({"type": "content_block_delta", "delta": {"type": kind, "text": text}}))
}

struct Fake {
    dir: TempDir,
    project: TempDir,
    data: TempDir,
}

impl Fake {
    /// A program that, at a question, waits for the bridge to be done and then
    /// says `lines`.
    fn new(lines: &[Value]) -> Self {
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
pwd > "$dir/cwd"
printf '%s\n' "$@" > "$dir/args"
before=
for word; do
  [ "$before" = --mcp-config ] && cp "$word" "$dir/mcp.part" && mv "$dir/mcp.part" "$dir/mcp.json"
  before=$word
done
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/log"
  while [ ! -e "$dir/done" ]; do sleep 0.02; done
  cat "$dir/says"
done
"#
        );
        fs::write(fake.file("claude"), script).unwrap();
        fs::set_permissions(fake.file("claude"), fs::Permissions::from_mode(0o700)).unwrap();
        let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
        fs::write(fake.file("says"), lines).unwrap();
        fs::write(fake.project.path().join("app.js"), "let a = 1;\n").unwrap();
        fake
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn claude(&self) -> Claude {
        Claude::with_program(
            self.file("claude"),
            self.project.path(),
            self.data.path(),
            Language::Portuguese,
            vec!["/bin/rustcry".into(), "bridge".into()],
        )
        .unwrap()
    }

    /// Plays the bridge: shows the key, sends `asked` and gives back the
    /// answers, then lets the program speak.
    fn bridge(&self, asked: Vec<Value>) -> thread::JoinHandle<Vec<Value>> {
        let (config, done) = (self.file("mcp.json"), self.file("done"));
        thread::spawn(move || {
            let since = Instant::now();
            while !config.exists() {
                assert!(since.elapsed() < WAIT, "no settings of the bridge");
                thread::sleep(Duration::from_millis(10));
            }
            let (socket, key) = settings(&config);
            let mut stream = UnixStream::connect(socket).unwrap();
            stream.set_read_timeout(Some(WAIT)).unwrap();
            writeln!(stream, "{key}").unwrap();
            let mut input = BufReader::new(stream.try_clone().unwrap());
            let mut answers = Vec::new();
            for message in asked {
                writeln!(stream, "{message}").unwrap();
                // A call of a tool waits for the list of what was loaded, so
                // its answer comes after the program speaks.
                if message["method"] == "tools/call" {
                    fs::write(&done, "").unwrap();
                }
                if message.get("id").is_some() {
                    let mut line = String::new();
                    if input.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    answers.push(serde_json::from_str(&line).unwrap());
                }
            }
            fs::write(&done, "").unwrap();
            answers
        })
    }

    fn running(&self) -> bool {
        let pid = fs::read_to_string(self.file("pid")).unwrap();
        Path::new("/proc").join(pid.trim()).exists()
    }
}

fn settings(config: &Path) -> (String, String) {
    let config: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
    let env = &config["mcpServers"]["rustcry"]["env"];
    let of = |name: &str| env[name].as_str().unwrap().to_owned();
    (of("RUSTCRY_BRIDGE_SOCKET"), of("RUSTCRY_BRIDGE_KEY"))
}

fn call(id: u32, tool: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
           "params": {"name": tool, "arguments": {}}})
}

#[derive(Default)]
struct Used(Vec<String>);

impl Tools for Used {
    fn retrying(&mut self, attempt: u64) {
        self.0.push(format!("retrying {attempt}"));
    }

    fn call(&mut self, name: &str, _: &Value) -> ToolResult {
        self.0.push(name.to_owned());
        ToolResult {
            text: "made-up result".to_owned(),
            ok: true,
        }
    }
}

fn ask(claude: &mut Claude, used: &mut Used, cancel: &Cancel) -> Result<String, ProviderError> {
    let specs: Vec<ToolSpec> = tools();
    let question = Question {
        instructions: INSTRUCTIONS,
        tools: &specs,
        text: "is there a flaw?",
    };
    claude.ask(&question, used, cancel)
}

#[test]
fn a_question_goes_through_one_tool_to_an_answer_and_the_program_is_closed_in() {
    let fake = Fake::new(&[closed(), done("Vi o ficheiro app.js:1.")]);
    let bridge = fake.bridge(vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        call(3, "brief"),
    ]);
    let (mut claude, mut used) = (fake.claude(), Used::default());

    let answer = ask(&mut claude, &mut used, &Cancel::default()).unwrap();
    assert_eq!(answer, "Vi o ficheiro app.js:1.");
    assert_eq!(used.0, ["brief"]);
    assert_eq!(claude.model(), "made-up-1");
    assert!(claude.remembers() && fake.running());

    let answers = bridge.join().unwrap();
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    let offered: Vec<&str> = answers[1]["result"]["tools"]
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
    assert_eq!(answers[2]["result"]["isError"], false);
    assert_eq!(answers[2]["result"]["content"][0]["text"], "made-up result");

    let args = fs::read_to_string(fake.file("args")).unwrap();
    for flag in [
        "--tools\n\n",
        "--restricted\n",
        "--settings\n",
        "\"cc-plugin-agents-md@builtin\":false",
        "--strict-mcp-config\n",
        "--setting-sources\n\n",
        "--no-session-persistence\n",
        "--disable-slash-commands\n",
        "--permission-prompts\nnone\n",
        "--include-partial-messages\n",
    ] {
        assert!(args.contains(flag), "{flag:?} not in {args}");
    }
    assert!(!args.contains("--bare"));
    // It works in an empty folder of its own, not in the project.
    let folder = fs::read_to_string(fake.file("cwd")).unwrap();
    assert!(!Path::new(folder.trim()).starts_with(fake.project.path()));
    let environment = fs::read_to_string(fake.file("env")).unwrap();
    assert!(!environment.contains("CARGO"), "{environment}");

    // The folder with the key goes with the conversation.
    let (socket, key) = settings(&fake.file("mcp.json"));
    assert!(!args.contains(&key));
    let session = Path::new(&socket).parent().unwrap().to_owned();
    let mode = fs::metadata(&session).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    drop(claude);
    assert!(!session.exists() && !fake.running());
}

#[derive(Default)]
struct Watching(Vec<Step>);

impl Person for Watching {
    fn approve(&mut self, _: &CheckRequest) -> bool {
        false
    }

    fn saw(&mut self, step: &Step) {
        self.0.push(step.clone());
    }
}

#[test]
fn live_text_hides_a_split_secret_and_replaces_the_draft() {
    // The first fragment is too short for the credential filter on its own.
    let first = "ghp_a1B";
    let second = "2c3D4e5F6g7H8i9J0k1L";
    let mut child = delta("text_delta", "child text\n");
    child["parent_tool_use_id"] = json!("tool-1");
    let fake = Fake::new(&[
        closed(),
        starts("made-up-1[context]"),
        delta("text_delta", &format!("Found {first}")),
        delta(
            "text_delta",
            &format!("{second} here\nTemporary draft@example.com text"),
        ),
        child,
        delta("thinking_delta", "thinking text\n"),
        delta("input_json_delta", "tool input\n"),
        starts("made-up-1"),
        delta("text_delta", "New message\nContact final@example.com\n"),
        says(json!({"type": "text", "text": "assembled event"})),
        done("Final answer"),
    ]);
    let bridge = fake.bridge(Vec::new());
    let engine = Engine::new(fake.data.path().to_path_buf(), Vec::new());
    let mut conversation = Conversation::new(engine, fake.project.path()).unwrap();
    let mut person = Watching::default();
    let answer = conversation
        .ask(
            "Is there a flaw?",
            &mut fake.claude(),
            &mut person,
            &Cancel::default(),
        )
        .unwrap();
    bridge.join().unwrap();

    assert_eq!(answer.text, "Final answer");
    let shown: Vec<_> = person
        .0
        .iter()
        .filter_map(|step| match step {
            Step::AnswerLine { text } => Some((true, text.as_str())),
            Step::AnswerDraft { text } => Some((false, text.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        shown
            .iter()
            .all(|(_, text)| !text.contains(first) && !text.contains(second))
    );
    assert!(
        matches!(
            shown.as_slice(),
            [(false, first_draft), (true, filtered_line), (false, draft), (false, ""), (true, "New message"), (true, contact)]
                if first_draft.contains("Found")
                    && filtered_line.contains("Found")
                    && filtered_line.contains("here")
                    && draft.contains("Temporary")
                    && !draft.contains("draft@example.com")
                    && contact.contains("[email_1]")
        ),
        "{shown:?}"
    );
}

#[test]
fn streaming_requires_init_and_checks_the_model() {
    for (lines, expected) in [
        (vec![starts("made-up-1"), closed(), done("never")], None),
        (
            vec![closed(), starts("made-up-2"), done("never")],
            Some("made-up-2"),
        ),
    ] {
        let fake = Fake::new(&lines);
        let bridge = fake.bridge(Vec::new());
        let error = ask(&mut fake.claude(), &mut Used::default(), &Cancel::default()).unwrap_err();
        match expected {
            None => assert!(matches!(error, ProviderError::Unsafe(_))),
            Some(model) => assert!(matches!(
                error,
                ProviderError::Rerouted { from, to } if from == "made-up-1" && to == model
            )),
        }
        bridge.join().unwrap();
    }
}

#[test]
fn anything_that_is_not_ours_stops_the_program_before_a_tool_is_served() {
    let with = |key: &str, more: Value| {
        let mut init = closed();
        init[key].as_array_mut().unwrap().push(more);
        init
    };
    let mut silent = closed();
    silent.as_object_mut().unwrap().remove("tools");
    let cases = [
        with("tools", json!("Bash")),
        with(
            "mcp_servers",
            json!({"name": "other", "status": "connected"}),
        ),
        with("plugins", json!({"name": "other"})),
        silent,
    ];
    for init in cases {
        let fake = Fake::new(&[init, done("never")]);
        let bridge = fake.bridge(vec![call(1, "brief")]);
        let (mut claude, mut used) = (fake.claude(), Used::default());
        let refused = ask(&mut claude, &mut used, &Cancel::default()).unwrap_err();
        assert!(matches!(refused, ProviderError::Unsafe(_)), "{refused}");
        assert!(used.0.is_empty());
        assert!(!fake.running());
        bridge.join().unwrap();
        // And nothing more is asked of it.
        let again = ask(&mut claude, &mut used, &Cancel::default()).unwrap_err();
        assert_eq!(again, refused);
    }

    // What it does afterwards is watched as well.
    let bash = says(json!({"type": "tool_use", "name": "Bash", "input": {}}));
    let fake = Fake::new(&[closed(), bash, done("never")]);
    let bridge = fake.bridge(Vec::new());
    let refused = ask(&mut fake.claude(), &mut Used::default(), &Cancel::default()).unwrap_err();
    assert!(
        refused.to_string().contains("outside its tools (Bash)"),
        "{refused}"
    );
    bridge.join().unwrap();
}

#[test]
fn a_name_of_ours_that_does_not_exist_does_not_stop_the_program() {
    let wrong = says(json!({"type": "tool_use", "name": "mcp__rustcry__approve", "input": {}}));
    let fake = Fake::new(&[closed(), wrong, done("fine")]);
    let bridge = fake.bridge(Vec::new());
    let answer = ask(&mut fake.claude(), &mut Used::default(), &Cancel::default()).unwrap();
    assert_eq!(answer, "fine");
    bridge.join().unwrap();
}

fn retry(status: u64) -> Value {
    json!({"type": "system", "subtype": "api_retry", "attempt": 1, "error_status": status})
}

#[test]
fn a_key_that_is_not_taken_stops_at_the_first_try() {
    let fake = Fake::new(&[closed(), retry(401), done("never")]);
    let bridge = fake.bridge(Vec::new());
    let failed = ask(&mut fake.claude(), &mut Used::default(), &Cancel::default()).unwrap_err();
    assert_eq!(failed, ProviderError::NotLoggedIn);
    bridge.join().unwrap();
}

#[test]
fn a_service_that_is_tried_again_is_told_and_may_still_answer() {
    let fake = Fake::new(&[closed(), retry(529), done("fine")]);
    let bridge = fake.bridge(Vec::new());
    let mut used = Used::default();
    let answer = ask(&mut fake.claude(), &mut used, &Cancel::default()).unwrap();
    assert_eq!(answer, "fine");
    assert_eq!(used.0, ["retrying 1"]);
    bridge.join().unwrap();
}

#[test]
fn who_does_not_show_the_key_is_not_heard() {
    let fake = Fake::new(&[closed(), done("fine")]);
    let (config, ready) = (fake.file("mcp.json"), fake.file("done"));
    let intruder = thread::spawn(move || {
        while !config.exists() {
            thread::sleep(Duration::from_millis(10));
        }
        let (socket, _) = settings(&config);
        let mut stream = UnixStream::connect(socket).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        writeln!(stream, "guess").unwrap();
        // The connection is closed, perhaps before this is written.
        let _ = writeln!(stream, "{}", call(1, "brief"));
        let mut line = String::new();
        let heard = BufReader::new(stream).read_line(&mut line).unwrap_or(0);
        fs::write(ready, "").unwrap();
        heard
    });
    let mut used = Used::default();
    let answer = ask(&mut fake.claude(), &mut used, &Cancel::default()).unwrap();
    assert_eq!(answer, "fine");
    assert_eq!(intruder.join().unwrap(), 0);
    assert!(used.0.is_empty());
}

#[test]
fn what_went_wrong_is_told_apart() {
    let failed = |text: &str| json!({"type": "result", "subtype": "success", "is_error": true, "result": text});
    let cases: [(Value, fn(&ProviderError) -> bool); 4] = [
        (failed("Invalid API key - Please run /login"), |e| {
            *e == ProviderError::NotLoggedIn
        }),
        (failed("You've hit your limit"), |e| {
            matches!(e, ProviderError::UsageLimit(_))
        }),
        (
            json!({"type": "result", "subtype": "success", "stop_reason": "refusal",
                   "result": "I will not."}),
            |e| matches!(e, ProviderError::Refused(_)),
        ),
        (failed("something else"), |e| {
            matches!(e, ProviderError::Failed(_))
        }),
    ];
    for (said, expected) in cases {
        let fake = Fake::new(&[closed(), said]);
        let bridge = fake.bridge(Vec::new());
        let error = ask(&mut fake.claude(), &mut Used::default(), &Cancel::default()).unwrap_err();
        assert!(expected(&error), "{error}");
        bridge.join().unwrap();
    }
}

#[test]
fn a_cancel_ends_the_program() {
    // It never answers: the file it waits for is not written.
    let fake = Fake::new(&[]);
    let cancel = Cancel::default();
    let (stop, log) = (cancel.clone(), fake.file("log"));
    let stopper = thread::spawn(move || {
        let since = Instant::now();
        while !log.exists() && since.elapsed() < WAIT {
            thread::sleep(Duration::from_millis(10));
        }
        stop.cancel();
    });
    let error = ask(&mut fake.claude(), &mut Used::default(), &cancel).unwrap_err();
    assert_eq!(error, ProviderError::Cancelled);
    assert!(!fake.running());
    stopper.join().unwrap();
}

#[test]
fn the_chosen_model_and_effort_are_asked_for_and_what_was_used_is_kept() {
    let answer = json!({"type": "assistant", "message": {"model": "made-up-1",
        "content": [{"type": "text", "text": "Vi."}],
        "usage": {"input_tokens": 100, "cache_read_input_tokens": 900, "output_tokens": 20}}});
    let end = json!({"type": "result", "subtype": "success", "is_error": false, "result": "Vi.",
        "usage": {"input_tokens": 200, "cache_read_input_tokens": 1800, "output_tokens": 40},
        "modelUsage": {"made-up-1": {"contextWindow": 200_000}}});
    let fake = Fake::new(&[closed(), answer, end]);
    let mut claude = fake.claude();
    claude.prefer(Some("made-up-1".into()), Some("high".into()));
    let bridge = fake.bridge(Vec::new());
    let specs = tools();
    let question = Question {
        instructions: INSTRUCTIONS,
        tools: &specs,
        text: "?",
    };
    claude
        .ask(&question, &mut Used::default(), &Cancel::default())
        .unwrap();
    bridge.join().unwrap();

    let args = fs::read_to_string(fake.file("args")).unwrap();
    assert!(args.contains("--model\nmade-up-1\n"), "{args}");
    assert!(args.contains("--effort\nhigh\n"), "{args}");
    let usage = claude.usage().unwrap();
    assert_eq!((usage.input, usage.output), (2000, 40));
    assert_eq!(usage.context, Some((1020, 200_000)));
}
