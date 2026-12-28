//! Claude Code, through `claude -p`: one line of JSON for each message, on the
//! input and output of the program.
//!
//! Claude Code is an agent that could run commands and change files. It is
//! started in an empty folder, with a clean environment, told to have no tools
//! of its own and to read no settings. The tools of RustCry reach it as the MCP
//! server of [`crate::mcp`]; only what is particular to this program is here.
//!
//! Claude Code says what it loaded only after the question reached it. So no
//! tool is served, and nothing of the project is given, before that list was
//! looked at; the program is stopped when it holds anything that is not ours,
//! and when it does anything else.

use crate::{
    Cancel, Language, Piece, Provider, ProviderError, Question, Tools, Usage,
    mcp::{self, Channel, SERVER},
    process::{
        self, MOST_TOOL_CALLS, Received, SAID_CHARS, SILENCE, TICK, failure, find, inside,
        outside_of, read_lines, room,
    },
};
use rustcry_core::text::sanitize_short;
use serde_json::{Value, json};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::OpenOptions,
    io::{BufReader, Write},
    net::Shutdown,
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::Child,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

/// Names the program to run, instead of `claude`.
const PROGRAM_VARIABLE: &str = "RUSTCRY_CLAUDE";
/// Names the model to ask for.
const MODEL_VARIABLE: &str = "RUSTCRY_CLAUDE_MODEL";
/// What the program is told of the environment, besides `PATH`.
const PASSED_ON: [&str; 5] = [
    "HOME",
    "LANG",
    "LC_ALL",
    "CLAUDE_CONFIG_DIR",
    "ANTHROPIC_API_KEY",
];
/// What it is told besides: no memory or instructions of the person, no server
/// of their account, our tools listed from the start, and a tool that waits for
/// the person is not given up on.
const TOLD: [(&str, &str); 8] = [
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
    ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_AUTOUPDATER", "1"),
    ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
    ("ENABLE_TOOL_SEARCH", "false"),
    ("CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT", "0"),
    // Few enough that a service that is down is said in seconds, not minutes.
    ("CLAUDE_CODE_MAX_RETRIES", "4"),
];
/// A tool of the program that only ends the conversation, and that it keeps
/// while there are tools of a server.
const HARMLESS: &str = "EndConversation";
/// Turns off the extensions that come inside the program: they are there even
/// with an empty configuration, and one of them reads instruction files of the
/// folder. One that a later version adds is not on this list, and then nothing
/// is sent on: the person is told its name.
const SETTINGS: &str = r#"{"enabledPlugins":{
    "cc-plugin-agents-md@builtin":false,"cc-plugin-flag@builtin":false,
    "cc-plugin-flag-gate@builtin":false,"cc-plugin-plugin-authoring@builtin":false,
    "cc-plugin-privacy@builtin":false,"cc-plugin-verbs@builtin":false}}"#;

/// Claude Code as the AI of one conversation. The program is started at the
/// first question, kept for the next ones and killed when this value is
/// dropped.
#[derive(Debug)]
pub struct Claude {
    program: PathBuf,
    /// The `PATH` the program is given: nothing of the project.
    path: OsString,
    project: PathBuf,
    /// The data folder of the engine.
    data: PathBuf,
    language: Language,
    /// The command that carries the tools: a program and its arguments.
    bridge: Vec<OsString>,
    silence: Duration,
    asked: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    used: Option<Usage>,
    link: Option<Link>,
    /// Set when the program tried something it may not: no more is asked.
    ended: Option<ProviderError>,
}

impl Claude {
    /// Looks for the program named by `RUSTCRY_CLAUDE`, or else by `chosen`,
    /// to talk about the folder at `project`. It works in an empty folder in
    /// `data`, the data folder of the engine. Nothing is run or created yet.
    pub fn new(
        project: &Path,
        data: &Path,
        language: Language,
        chosen: &str,
        bridge: Vec<OsString>,
    ) -> Result<Self, ProviderError> {
        let set = |name| env::var_os(name).filter(|value| !value.is_empty());
        let named = set(PROGRAM_VARIABLE).unwrap_or_else(|| chosen.into());
        let mut claude = Self::with_program(&named, project, data, language, bridge)?;
        claude.asked = set(MODEL_VARIABLE).and_then(|model| model.into_string().ok());
        Ok(claude)
    }

    /// The same with the program given: a name looked for in `PATH`, or an
    /// absolute path. A program inside the project is never run.
    pub fn with_program(
        named: impl AsRef<OsStr>,
        project: &Path,
        data: &Path,
        language: Language,
        bridge: Vec<OsString>,
    ) -> Result<Self, ProviderError> {
        let (data, project) = process::folders(data, project)?;
        let path = env::var_os("PATH").unwrap_or_default();
        let program = find(named.as_ref(), &path, &project, "claude", PROGRAM_VARIABLE)?;
        let path = outside_of(&path, &project);
        Ok(Self {
            program,
            path,
            project,
            data,
            language,
            bridge,
            silence: SILENCE,
            asked: None,
            model: None,
            effort: None,
            used: None,
            link: None,
            ended: None,
        })
    }

    /// Gives up after this long without a word from the program.
    #[must_use]
    pub fn silence(mut self, limit: Duration) -> Self {
        self.silence = limit;
        self
    }

    /// What the program is told of the environment, besides `PATH`. Its
    /// settings can make it run programs, so it is not started when the folder
    /// it would read them from could be one of the project.
    fn passed_on(&self) -> Result<Vec<(&'static str, OsString)>, ProviderError> {
        let outside = |folder: &Path| folder.is_absolute() && !inside(folder, &self.project);
        let own = env::var_os("CLAUDE_CONFIG_DIR");
        let settings = own
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".claude")));
        if settings.is_some_and(|folder| !outside(&folder)) {
            return Err(ProviderError::Unavailable(
                "claude would read its settings from the analysed project, or from a folder that \
                 is not absolute; set CLAUDE_CONFIG_DIR to a folder outside the project"
                    .to_owned(),
            ));
        }
        Ok(PASSED_ON
            .into_iter()
            .filter_map(|name| Some((name, env::var_os(name)?)))
            .filter(|(name, value)| *name != "HOME" || outside(Path::new(value)))
            .collect())
    }

    fn start(&self, question: &Question<'_>) -> Result<Link, ProviderError> {
        let channel = |error: std::io::Error| {
            ProviderError::Unavailable(format!(
                "the channel for the tools of the AI cannot be made: {}",
                error.kind()
            ))
        };
        let environment = self.passed_on()?;
        let room = room(&self.data)?;
        let tools_channel = Channel::open(&self.project).map_err(channel)?;
        let config = tools_channel.folder().join("mcp.json");
        self.write_config(&config, &tools_channel)
            .map_err(channel)?;
        let names: Vec<String> = question.tools.iter().map(|t| ours(t.name)).collect();

        let mut command = process::command(&self.program, &self.path, &room);
        command
            .args(["-p", "--verbose"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            .arg("--include-partial-messages")
            .args(["--tools", ""])
            .arg("--restricted")
            .args(["--setting-sources", ""])
            .args(["--settings", SETTINGS])
            .arg("--strict-mcp-config")
            .arg("--mcp-config")
            .arg(&config)
            .args(["--allowedTools", &names.join(",")])
            .args(["--permission-prompts", "none"])
            .arg("--disable-slash-commands")
            .arg("--no-session-persistence")
            .arg("--system-prompt")
            .arg(format!(
                "{}\n{}",
                question.instructions,
                self.language.instructions()
            ));
        if let Some(model) = &self.asked {
            command.args(["--model", model]);
        }
        if let Some(effort) = &self.effort {
            command.args(["--effort", effort]);
        }
        command.envs(TOLD).envs(environment);
        let mut child = process::spawn(&mut command, "claude")?;
        let (events, incoming) = mpsc::sync_channel(8);
        let (outgoing, queued) = mpsc::channel::<String>();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stop = Arc::new(AtomicBool::new(false));
        let (told, to_tools) = (events.clone(), Arc::clone(&stop));
        let folder = tools_channel.listen(to_tools, move |heard| {
            told.send(match heard {
                mcp::Heard::Joined(answers) => Event::Bridged(answers),
                mcp::Heard::Line(line) => Event::Bridge(line),
            })
            .is_ok()
        });
        let link = Link {
            child,
            outgoing: Some(outgoing),
            incoming,
            bridge: None,
            tools: names,
            stop: Arc::clone(&stop),
            _channel: folder,
        };
        let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
            return Err(ProviderError::Unavailable(
                "the claude program has no input or output".to_owned(),
            ));
        };
        process::start_writer(stdin, queued);
        let told = events.clone();
        thread::spawn(move || {
            read_lines(&mut BufReader::new(stdout), |line| {
                told.send(Event::Program(line)).is_ok()
            });
            // Nobody listens any more when the link is gone.
            let _ = told.send(Event::Ended);
        });
        Ok(link)
    }

    /// The file that tells the program how to start the bridge. It holds the
    /// key, so only this user reads it.
    fn write_config(&self, file: &Path, channel: &Channel) -> std::io::Result<()> {
        let server = channel.server(&self.bridge)?;
        let config = json!({"mcpServers": {SERVER: {
            "type": "stdio",
            "command": server.program,
            "args": server.arguments,
            "env": server.environment,
        }}});
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)?
            .write_all(config.to_string().as_bytes())
    }

    fn close(&mut self) {
        self.link = None;
    }
}

impl Provider for Claude {
    fn name(&self) -> String {
        "claude".to_owned()
    }

    fn model(&self) -> String {
        let asked = self.asked.as_ref();
        self.model
            .as_ref()
            .or(asked)
            .cloned()
            .unwrap_or_else(|| "default".to_owned())
    }

    fn prefer(&mut self, model: Option<String>, effort: Option<String>) {
        // The variable of the person who started the program comes first.
        self.asked = self.asked.take().or(model);
        self.effort = effort;
    }

    fn usage(&self) -> Option<Usage> {
        self.used
    }

    fn remembers(&self) -> bool {
        self.link.is_some()
    }

    fn connect(&mut self, question: &Question<'_>, _: &Cancel) -> Result<(), ProviderError> {
        if let Some(error) = &self.ended {
            return Err(error.clone());
        }
        if self.link.is_none() {
            self.link = Some(self.start(question)?);
        }
        Ok(())
    }

    fn ask(
        &mut self,
        question: &Question<'_>,
        tools: &mut dyn Tools,
        cancel: &Cancel,
    ) -> Result<String, ProviderError> {
        self.connect(question, cancel)?;
        let silence = self.silence;
        let Some(link) = &mut self.link else {
            return Err(ProviderError::Unavailable("it is not running".to_owned()));
        };
        self.used = None;
        let ended = link.turn(
            question,
            tools,
            cancel,
            silence,
            &mut self.model,
            &mut self.used,
        );
        if let Err(error) = &ended {
            // A refusal ends the answer, not the conversation.
            if !matches!(error, ProviderError::Refused(_)) {
                self.close();
            }
            if matches!(error, ProviderError::Unsafe(_)) {
                self.ended = Some(error.clone());
            }
        }
        ended
    }
}

/// What reaches the thread that asks.
enum Event {
    /// A line of the program.
    Program(Received),
    /// Its output closed.
    Ended,
    /// The bridge showed the key; answers to it are written here.
    Bridged(UnixStream),
    /// A line of the bridge.
    Bridge(Received),
}

/// The name the program knows one of our tools by.
fn ours(tool: &str) -> String {
    format!("mcp__{SERVER}__{tool}")
}

/// The program, while it runs. Dropping it ends it.
#[derive(Debug)]
struct Link {
    child: Child,
    outgoing: Option<Sender<String>>,
    incoming: Receiver<Event>,
    /// Where answers to the bridge are written.
    bridge: Option<UnixStream>,
    /// The names of our tools, as the program knows them.
    tools: Vec<String>,
    stop: Arc<AtomicBool>,
    _channel: mcp::Folder,
}

impl std::fmt::Debug for Event {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // What it carries can hold text of the project.
        formatter.write_str("Event")
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(bridge) = self.bridge.take() {
            // It may already be closed.
            let _ = bridge.shutdown(Shutdown::Both);
        }
        process::end(&mut self.child, &mut self.outgoing);
    }
}

impl Link {
    fn answer(&mut self, message: &Value) -> Result<(), ProviderError> {
        let Some(bridge) = &mut self.bridge else {
            return Ok(());
        };
        bridge
            .write_all(format!("{message}\n").as_bytes())
            .map_err(|_| ProviderError::Failed("the tools could not be sent to it".to_owned()))
    }

    /// Looks at what the program says it loaded.
    fn loaded(&self, init: &Value) -> Result<(), ProviderError> {
        let refuse = |what: String| Err(ProviderError::Unsafe(what));
        // Saying nothing is not saying that there was nothing.
        let (Some(tools), Some(servers)) = (
            init.get("tools").and_then(Value::as_array),
            init.get("mcp_servers").and_then(Value::as_array),
        ) else {
            return refuse("claude does not say which tools it has".to_owned());
        };
        for tool in tools {
            let name = tool.as_str().unwrap_or("unknown");
            if name != HARMLESS && !self.tools.iter().any(|t| t == name) {
                return refuse(format!(
                    "claude loaded a tool that is not of RustCry ({})",
                    sanitize_short(name, 60)
                ));
            }
        }
        for server in servers {
            let text = |key| server.get(key).and_then(Value::as_str);
            let name = text("name").unwrap_or("unknown");
            if name != SERVER {
                return refuse(format!(
                    "claude loaded a server that is not of RustCry ({})",
                    sanitize_short(name, 60)
                ));
            }
            if text("status") == Some("failed") {
                return Err(ProviderError::Unavailable(
                    "claude could not reach the tools of RustCry".to_owned(),
                ));
            }
        }
        match init
            .get("plugins")
            .and_then(Value::as_array)
            .and_then(|plugins| plugins.first())
        {
            Some(plugin) => {
                let name = plugin.get("name").and_then(Value::as_str);
                refuse(format!(
                    "claude loaded a plugin ({})",
                    sanitize_short(name.unwrap_or("unknown"), 60)
                ))
            }
            None => Ok(()),
        }
    }

    /// Puts one question and serves the tools until the program gives its
    /// result.
    fn turn(
        &mut self,
        question: &Question<'_>,
        tools: &mut dyn Tools,
        cancel: &Cancel,
        silence: Duration,
        model: &mut Option<String>,
        used: &mut Option<Usage>,
    ) -> Result<String, ProviderError> {
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let message = json!({"type": "user", "message": {
            "role": "user",
            "content": [{"type": "text", "text": question.text}],
        }});
        process::send(&self.outgoing, &message);
        let failed = |words: &str| Err(ProviderError::Failed(words.to_owned()));
        // Calls that arrived before the list of what was loaded.
        let mut waiting = Vec::new();
        let mut ready = false;
        let mut calls = 0;
        // What the window holds is what the last message was sent and wrote.
        let mut held = 0;
        let mut since = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            let event = match self.incoming.recv_timeout(TICK) {
                Ok(event) => event,
                Err(RecvTimeoutError::Disconnected) => return failed("its program ended"),
                Err(RecvTimeoutError::Timeout) if since.elapsed() >= silence => {
                    return Err(ProviderError::Silent);
                }
                Err(RecvTimeoutError::Timeout) => continue,
            };
            match event {
                Event::Ended => return failed("its program ended"),
                Event::Bridged(answers) => self.bridge = Some(answers),
                Event::Program(Received::TooLong) | Event::Bridge(Received::TooLong) => {
                    return failed("it sent a message that is too large");
                }
                Event::Program(Received::NotJson) | Event::Bridge(Received::NotJson) => {
                    return failed("it did not speak the expected protocol");
                }
                Event::Bridge(Received::Message(asked)) => {
                    if asked.get("method").and_then(Value::as_str) == Some("tools/call") {
                        waiting.push(asked);
                    } else {
                        if let Some(answer) = mcp::protocol(&asked, question) {
                            self.answer(&answer)?;
                        }
                    }
                }
                Event::Program(Received::Message(said)) => {
                    let text = |key| said.get(key).and_then(Value::as_str);
                    match text("type") {
                        Some("system") => match text("subtype") {
                            Some("init") => {
                                self.loaded(&said)?;
                                ready = true;
                                *model = text("model").map(|m| sanitize_short(m, 100));
                            }
                            // A key that is not taken will not be taken
                            // the next time either.
                            Some("api_retry")
                                if said.get("error_status").and_then(Value::as_u64)
                                    == Some(401) =>
                            {
                                return Err(ProviderError::NotLoggedIn);
                            }
                            Some("api_retry") => {
                                let attempt = said.get("attempt").and_then(Value::as_u64);
                                tools.retrying(attempt.unwrap_or(1));
                            }
                            // A hook runs a command outside the tools.
                            Some(kind) if kind.starts_with("hook") => {
                                return Err(ProviderError::Unsafe(
                                    "claude ran a hook of its own settings".to_owned(),
                                ));
                            }
                            _ => {}
                        },
                        Some(kind @ ("assistant" | "stream_event")) => {
                            if !ready {
                                return Err(ProviderError::Unsafe(
                                    "claude answered before saying which tools it has".to_owned(),
                                ));
                            }
                            if kind == "assistant" {
                                if let Some(usage) = said.pointer("/message/usage") {
                                    held = input(usage) + count(usage, "output_tokens");
                                }
                                self.watch(&said, model.as_deref())?;
                            } else {
                                self.stream(&said, model.as_deref(), tools)?;
                            }
                        }
                        Some("result") => {
                            *used = usage(&said, held);
                            return result(&said);
                        }
                        Some("control_request") => {
                            return Err(ProviderError::Unsafe(
                                "claude asked for something that is not one of its tools"
                                    .to_owned(),
                            ));
                        }
                        _ => {}
                    }
                }
            }
            if ready {
                for asked in std::mem::take(&mut waiting) {
                    calls += 1;
                    if calls > MOST_TOOL_CALLS {
                        return failed("it did not stop asking for tools");
                    }
                    let answer = mcp::call(&asked, question, tools)?;
                    self.answer(&answer)?;
                    if cancel.is_cancelled() {
                        return Err(ProviderError::Cancelled);
                    }
                }
            }
            since = Instant::now();
        }
    }

    /// Reports text from the main message and checks its model before showing it.
    fn stream(
        &self,
        said: &Value,
        model: Option<&str>,
        tools: &mut dyn Tools,
    ) -> Result<(), ProviderError> {
        if !said.get("parent_tool_use_id").is_some_and(Value::is_null) {
            return Ok(());
        }
        let Some(event) = said.get("event") else {
            return Ok(());
        };
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                self.watch(event, model)?;
                tools.writing(Piece::Start);
            }
            Some("content_block_delta") => {
                let delta = event.get("delta").unwrap_or(&Value::Null);
                if delta.get("type").and_then(Value::as_str) == Some("text_delta")
                    && let Some(text) = delta.get("text").and_then(Value::as_str)
                {
                    tools.writing(Piece::Text(text));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Stops at what a message says the AI did outside our tools.
    fn watch(&self, said: &Value, model: Option<&str>) -> Result<(), ProviderError> {
        let message = said.get("message").unwrap_or(&Value::Null);
        for part in message
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let kind = part
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let allowed = match kind {
                "text" | "thinking" | "redacted_thinking" => true,
                "tool_use" => {
                    let name = part.get("name").and_then(Value::as_str);
                    // A name under ours that is not on the list is a
                    // mistake of the model: it reaches nothing.
                    let ours = format!("mcp__{SERVER}__");
                    name.is_some_and(|n| {
                        n == HARMLESS || n.starts_with(&ours) || self.tools.iter().any(|t| t == n)
                    })
                }
                _ => false,
            };
            if !allowed {
                let what = part.get("name").and_then(Value::as_str).unwrap_or(kind);
                return Err(ProviderError::Unsafe(format!(
                    "the AI did something outside its tools ({})",
                    sanitize_short(what, 60)
                )));
            }
        }
        // A name can carry a mark between brackets, such as the size of the
        // context.
        let base = |name: &str| name.split('[').next().unwrap_or_default().to_owned();
        match (model, message.get("model").and_then(Value::as_str)) {
            (Some(from), Some(to)) if base(from) != base(to) && !to.starts_with('<') => {
                Err(ProviderError::Rerouted {
                    from: sanitize_short(from, 100),
                    to: sanitize_short(to, 100),
                })
            }
            _ => Ok(()),
        }
    }
}

fn count(usage: &Value, key: &str) -> u64 {
    usage.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// Everything sent: what the company had kept from before is counted apart.
fn input(usage: &Value) -> u64 {
    count(usage, "input_tokens")
        + count(usage, "cache_read_input_tokens")
        + count(usage, "cache_creation_input_tokens")
}

fn usage(result: &Value, held: u64) -> Option<Usage> {
    let all = result.get("usage")?;
    let window = result
        .get("modelUsage")
        .and_then(Value::as_object)
        .and_then(|models| {
            models
                .values()
                .filter_map(|model| model.get("contextWindow").and_then(Value::as_u64))
                .max()
        });
    Some(Usage {
        input: input(all),
        output: count(all, "output_tokens"),
        context: window.filter(|_| held > 0).map(|window| (held, window)),
    })
}

/// The answer, or why there is none.
fn result(said: &Value) -> Result<String, ProviderError> {
    let text = said
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let short = || {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        sanitize_short(&line, SAID_CHARS)
    };
    if said.get("stop_reason").and_then(Value::as_str) == Some("refusal") {
        return Err(ProviderError::Refused(short()));
    }
    let failed = said.get("is_error") == Some(&Value::Bool(true))
        || said.get("subtype").and_then(Value::as_str) != Some("success");
    if !failed {
        return if text.trim().is_empty() {
            Err(ProviderError::Failed("it answered nothing".to_owned()))
        } else {
            Ok(text.to_owned())
        };
    }
    let lower = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    Err(if has(&["/login", "authentication", "invalid api key"]) {
        ProviderError::NotLoggedIn
    } else if has(&[
        "usage limit",
        "rate limit",
        "hit your limit",
        "credit balance",
    ]) {
        ProviderError::UsageLimit(short())
    } else if has(&["prompt is too long"]) {
        ProviderError::ContextFull
    } else if has(&["usage policy"]) {
        ProviderError::Refused(short())
    } else if text.is_empty() {
        ProviderError::Failed("it stopped before answering".to_owned())
    } else {
        return Err(failure(short()));
    })
}
