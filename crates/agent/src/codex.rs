//! Codex, through `codex app-server`: one line of JSON for each message, on the
//! input and output of the program.
//!
//! The program is another AI agent that could run commands and change files. It
//! is started in an empty folder of the data of the engine, with a clean
//! environment, and asked to have no tools but ours. It is stopped when it does not confirm that, when
//! it asks for anything else or when it does anything else.

use crate::{
    Cancel, Model, Piece, Provider, ProviderError, Question, ToolResult, Tools, Usage,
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
    io::BufReader,
    path::{Path, PathBuf},
    process::Child,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

/// Names the program to run, instead of `codex`.
const PROGRAM_VARIABLE: &str = "RUSTCRY_CODEX";
/// What the program is told of the environment, besides `PATH`.
const PASSED_ON: [&str; 4] = ["HOME", "LANG", "LC_ALL", "CODEX_HOME"];
/// Longest silence while the conversation is being set up.
const SETUP_SILENCE: Duration = Duration::from_secs(60);
/// The only things the AI may be seen doing.
const ALLOWED_ITEMS: [&str; 6] = [
    "userMessage",
    "agentMessage",
    "reasoning",
    "dynamicToolCall",
    "plan",
    "contextCompaction",
];

/// The language the AI is asked to answer in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    /// English.
    #[default]
    English,
    /// European Portuguese.
    Portuguese,
}

impl Language {
    pub(crate) fn instructions(self) -> &'static str {
        match self {
            Self::English => {
                "Answer in the language of the question; when in doubt, in plain English."
            }
            Self::Portuguese => {
                "Answer in the language of the question; when in doubt, or for any Portuguese, \
                 in plain European Portuguese (as written in Portugal)."
            }
        }
    }
}

/// Codex as the AI of one conversation. The program is started at the first
/// question, kept for the next ones and killed when this value is dropped.
///
/// After a cancel or a failure that stops the program, the next question starts
/// a new one, which remembers nothing of what was said before.
#[derive(Debug)]
pub struct Codex {
    program: PathBuf,
    /// The `PATH` the program is given: nothing of the project.
    path: OsString,
    project: PathBuf,
    /// The data folder of the engine.
    data: PathBuf,
    language: Language,
    silence: Duration,
    model: Option<String>,
    /// What the person chose.
    wanted: (Option<String>, Option<String>),
    used: Option<Usage>,
    link: Option<Link>,
    /// Set when the program tried something it may not: no more is asked.
    ended: Option<ProviderError>,
}

impl Codex {
    /// Looks for the program named by `RUSTCRY_CODEX`, or else by `chosen`,
    /// to talk about the folder at `project`. It works in an empty folder in
    /// `data`, the data folder of the engine. Nothing is run or created yet.
    pub fn new(
        project: &Path,
        data: &Path,
        language: Language,
        chosen: &str,
    ) -> Result<Self, ProviderError> {
        let named = env::var_os(PROGRAM_VARIABLE)
            .filter(|named| !named.is_empty())
            .unwrap_or_else(|| chosen.into());
        Self::with_program(&named, project, data, language)
    }

    /// The same with the program given: a name looked for in `PATH`, or an
    /// absolute path. A program inside the project is never run.
    pub fn with_program(
        named: impl AsRef<OsStr>,
        project: &Path,
        data: &Path,
        language: Language,
    ) -> Result<Self, ProviderError> {
        let (data, project) = process::folders(data, project)?;
        let path = env::var_os("PATH").unwrap_or_default();
        let program = find(named.as_ref(), &path, &project, "codex", PROGRAM_VARIABLE)?;
        let path = outside_of(&path, &project);
        Ok(Self {
            program,
            path,
            project,
            data,
            language,
            silence: SILENCE,
            model: None,
            wanted: (None, None),
            used: None,
            link: None,
            ended: None,
        })
    }

    /// The models the account can use. No question is put to any of them.
    pub(crate) fn models(&self) -> Result<Vec<Model>, ProviderError> {
        let (cancel, limit) = (Cancel::default(), Duration::from_secs(15));
        let mut link = self.start()?;
        link.begin(&cancel, limit)?;
        let listed = link.call("model/list", json!({}), &cancel, limit)?;
        let name = |value: &Value, key| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(|text| sanitize_short(text, 80))
        };
        let models = listed.get("data").and_then(Value::as_array);
        Ok(models
            .into_iter()
            .flatten()
            .filter(|model| model.get("hidden") != Some(&Value::Bool(true)))
            .filter_map(|model| {
                let efforts = model.get("supportedReasoningEfforts");
                Some(Model {
                    id: name(model, "model")?,
                    efforts: efforts
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|effort| name(effort, "reasoningEffort"))
                        .collect(),
                })
            })
            .collect())
    }

    /// Gives up after this long without a word from the program.
    #[must_use]
    pub fn silence(mut self, limit: Duration) -> Self {
        self.silence = limit;
        self
    }

    /// Starts the program and a thread of it that has only our tools.
    fn open(&self, question: &Question<'_>, cancel: &Cancel) -> Result<Opened, ProviderError> {
        let mut link = self.start()?;
        let limit = self.silence.min(SETUP_SILENCE);
        link.begin(cancel, limit)?;
        let tools: Vec<Value> = question
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": tool.arguments,
                })
            })
            .collect();
        let room = link.room.to_str().ok_or_else(|| {
            ProviderError::Unavailable("the data folder of RustCry has no usable name".into())
        })?;
        let mut asked = json!({
                "cwd": room,
                "approvalPolicy": "never",
                "sandbox": "read-only",
                "ephemeral": true,
                "isolatedDynamicTools": true,
                "dynamicTools": tools,
                "environments": [],
                "baseInstructions": question.instructions,
                "developerInstructions": self.language.instructions(),
                "allowProviderModelFallback": false,
        });
        if let Some(model) = &self.wanted.0 {
            asked
                .as_object_mut()
                .map(|a| a.insert("model".into(), json!(model)));
        }
        let started = link.call("thread/start", asked, cancel, limit)?;
        link.thread = isolated(&started)?.to_owned();
        let model = started.get("model").and_then(Value::as_str);
        Ok(Opened {
            model: model.map(|model| sanitize_short(model, 100)),
            link,
        })
    }

    fn start(&self) -> Result<Link, ProviderError> {
        // Looked at before each start: it is where the program works.
        let room = room(&self.data)?;
        let mut command = process::command(&self.program, &self.path, &room);
        command
            .arg("app-server")
            .envs(passed_on(&self.project, |name| env::var_os(name))?);
        let mut child = process::spawn(&mut command, "codex")?;
        let (outgoing, queued) = mpsc::channel::<String>();
        let (received, incoming) = mpsc::sync_channel(8);
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let link = Link {
            child,
            outgoing: Some(outgoing),
            incoming,
            room,
            thread: String::new(),
            turn: None,
            effort: None,
            used: None,
            before: (0, 0),
            requests: 0,
        };
        let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
            return Err(ProviderError::Unavailable(
                "the codex program has no input or output".to_owned(),
            ));
        };
        process::start_writer(stdin, queued);
        thread::spawn(move || {
            read_lines(&mut BufReader::new(stdout), |line| {
                received.send(line).is_ok()
            });
        });
        Ok(link)
    }

    /// Stops the program, asking it first to stop what it is doing.
    fn close(&mut self) {
        if let Some(mut link) = self.link.take()
            && let Some(turn) = link.turn.take()
        {
            let thread = link.thread.clone();
            link.request(
                "turn/interrupt",
                json!({"threadId": thread, "turnId": turn}),
            );
        }
    }

    fn failed(&mut self, error: ProviderError) -> ProviderError {
        self.close();
        if matches!(error, ProviderError::Unsafe(_)) {
            self.ended = Some(error.clone());
        }
        error
    }
}

struct Opened {
    model: Option<String>,
    link: Link,
}

impl Provider for Codex {
    fn name(&self) -> String {
        "codex".to_owned()
    }

    fn model(&self) -> String {
        self.model.clone().unwrap_or_else(|| "default".to_owned())
    }

    fn prefer(&mut self, model: Option<String>, effort: Option<String>) {
        self.wanted = (model, effort);
    }

    fn usage(&self) -> Option<Usage> {
        self.used
    }

    fn remembers(&self) -> bool {
        self.link.is_some()
    }

    fn connect(&mut self, question: &Question<'_>, cancel: &Cancel) -> Result<(), ProviderError> {
        if let Some(error) = &self.ended {
            return Err(error.clone());
        }
        if self.link.is_none() {
            let opened = self.open(question, cancel).map_err(|e| self.failed(e))?;
            self.model = opened.model;
            self.link = Some(opened.link);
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
        self.used = None;
        let Some(link) = &mut self.link else {
            return Err(ProviderError::Unavailable("it is not running".to_owned()));
        };
        link.effort.clone_from(&self.wanted.1);
        link.used = None;
        match link.turn(question, tools, cancel, silence) {
            Ok(ended) => {
                let before = link.before;
                if let Some(used) = link.used {
                    link.before = (used.input, used.output);
                }
                self.used = link.used.map(|used| Usage {
                    input: used.input.saturating_sub(before.0),
                    output: used.output.saturating_sub(before.1),
                    ..used
                });
                link.turn = None;
                // Nothing more can be asked of this one.
                if matches!(
                    ended,
                    Err(ProviderError::NotLoggedIn | ProviderError::ContextFull)
                ) {
                    self.close();
                }
                ended
            }
            Err(error) => Err(self.failed(error)),
        }
    }
}

impl Link {
    /// The first words of the protocol.
    fn begin(&mut self, cancel: &Cancel, limit: Duration) -> Result<(), ProviderError> {
        self.call(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "rustcry",
                    "title": "RustCry",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "capabilities": {"experimentalApi": true},
            }),
            cancel,
            limit,
        )?;
        self.send(&json!({"method": "initialized"}));
        Ok(())
    }
}

/// The program, while it runs. Dropping it ends it.
#[derive(Debug)]
struct Link {
    child: Child,
    outgoing: Option<Sender<String>>,
    incoming: Receiver<Received>,
    /// The empty folder it works in.
    room: PathBuf,
    thread: String,
    /// The question being answered.
    turn: Option<String>,
    /// The effort the person chose, and what the last answer used.
    effort: Option<String>,
    used: Option<Usage>,
    /// What the conversation had read and written before this answer.
    before: (u64, u64),
    requests: u64,
}

impl Drop for Link {
    fn drop(&mut self) {
        process::end(&mut self.child, &mut self.outgoing);
    }
}

/// What the program is told of the environment, besides `PATH`. Its settings
/// can make it run programs, so it is not started when the folder it would read
/// them from could be one of the project.
fn passed_on(
    project: &Path,
    var: impl Fn(&str) -> Option<OsString>,
) -> Result<Vec<(&'static str, OsString)>, ProviderError> {
    let outside = |folder: &Path| folder.is_absolute() && !inside(folder, project);
    let own = var("CODEX_HOME").is_some_and(|folder| outside(Path::new(&folder)));
    if !own && var("HOME").is_some_and(|home| !outside(&Path::new(&home).join(".codex"))) {
        return Err(ProviderError::Unavailable(
            "codex would read its settings from the analysed project, or from a folder that is \
             not absolute; set CODEX_HOME to a folder outside the project"
                .to_owned(),
        ));
    }
    Ok(PASSED_ON
        .into_iter()
        .filter_map(|name| Some((name, var(name)?)))
        .filter(|(name, value)| !name.ends_with("HOME") || outside(Path::new(value)))
        .collect())
}

impl Link {
    fn send(&mut self, message: &Value) {
        process::send(&self.outgoing, message);
    }

    /// Sends a request and gives back its number.
    fn request(&mut self, method: &str, params: Value) -> u64 {
        self.requests += 1;
        let id = self.requests;
        self.send(&json!({"id": id, "method": method, "params": params}));
        id
    }

    /// The next message of the program.
    fn next(&mut self, cancel: &Cancel, silence: Duration) -> Result<Value, ProviderError> {
        let failed = |words: &str| Err(ProviderError::Failed(words.to_owned()));
        let since = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            match self.incoming.recv_timeout(TICK) {
                Ok(Received::Message(message)) => return Ok(message),
                Ok(Received::TooLong) => return failed("it sent a message that is too large"),
                Ok(Received::NotJson) => return failed("it did not speak the expected protocol"),
                Err(RecvTimeoutError::Disconnected) => return failed("its program ended"),
                Err(RecvTimeoutError::Timeout) if since.elapsed() >= silence => {
                    return Err(ProviderError::Silent);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// A request made before the conversation, and its result.
    fn call(
        &mut self,
        method: &str,
        params: Value,
        cancel: &Cancel,
        silence: Duration,
    ) -> Result<Value, ProviderError> {
        let id = self.request(method, params);
        loop {
            let message = self.next(cancel, silence)?;
            let about = message.get("params").unwrap_or(&Value::Null);
            match (
                message.get("method").and_then(Value::as_str),
                message.get("id"),
            ) {
                (Some(asked), Some(_)) => return Err(not_ours(asked)),
                (Some(told), None) => watched(told, about)?,
                (None, Some(answered)) if answered.as_u64() == Some(id) => {
                    if let Some(error) = message.get("error") {
                        return Err(match turn_error(Some(error)) {
                            ProviderError::Failed(said) => ProviderError::Unavailable(said),
                            other => other,
                        });
                    }
                    return Ok(message.get("result").cloned().unwrap_or_default());
                }
                _ => {}
            }
        }
    }

    /// Puts one question and serves the tools until the program says it is
    /// done. The outer error means that the program cannot be used any more.
    fn turn(
        &mut self,
        question: &Question<'_>,
        tools: &mut dyn Tools,
        cancel: &Cancel,
        silence: Duration,
    ) -> Result<Result<String, ProviderError>, ProviderError> {
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let mut asked = json!({
            "threadId": self.thread,
            "input": [{"type": "text", "text": question.text}],
        });
        if let Some(effort) = &self.effort {
            asked
                .as_object_mut()
                .map(|a| a.insert("effort".into(), json!(effort)));
        }
        let started = self.request("turn/start", asked);
        let mut answer = Vec::new();
        let mut last = None;
        let mut failure = None;
        let mut retries = 0;
        let mut calls = 0;
        let mut writing_item = None;
        loop {
            let message = self.next(cancel, silence)?;
            let about = message.get("params").unwrap_or(&Value::Null);
            let ours = about.get("threadId").and_then(Value::as_str) == Some(&self.thread);
            match (
                message.get("method").and_then(Value::as_str),
                message.get("id"),
            ) {
                (Some(asked), Some(id)) => {
                    let tool = about.get("tool").and_then(Value::as_str);
                    let ours = ours
                        && asked == "item/tool/call"
                        && about.get("namespace").is_none_or(Value::is_null)
                        && question.tools.iter().any(|t| Some(t.name) == tool);
                    let Some(tool) = tool.filter(|_| ours) else {
                        return Err(not_ours(asked));
                    };
                    calls += 1;
                    if calls > MOST_TOOL_CALLS {
                        return Err(ProviderError::Failed(
                            "it did not stop asking for tools".to_owned(),
                        ));
                    }
                    let arguments = about.get("arguments").unwrap_or(&Value::Null);
                    let ToolResult { text, ok } = tools.call(tool, arguments);
                    if cancel.is_cancelled() {
                        return Err(ProviderError::Cancelled);
                    }
                    self.send(&json!({
                        "id": id,
                        "result": {
                            "success": ok,
                            "contentItems": [{"type": "inputText", "text": text}],
                        },
                    }));
                }
                (Some(told), None) => {
                    watched(told, about)?;
                    match told {
                        "turn/started" if ours && self.turn.is_none() => {
                            self.turn = turn_id(about);
                        }
                        "item/agentMessage/delta"
                            if ours
                                && let Some(turn) = self.turn.as_deref()
                                && about.get("turnId").and_then(Value::as_str) == Some(turn)
                                && let Some(item) = about.get("itemId").and_then(Value::as_str)
                                && let Some(delta) = about.get("delta").and_then(Value::as_str) =>
                        {
                            if writing_item.as_deref() != Some(item) {
                                tools.writing(Piece::Start);
                                writing_item = Some(item.to_owned());
                            }
                            tools.writing(Piece::Text(delta));
                        }
                        "item/completed" if ours => {
                            let said = |key| {
                                about
                                    .get("item")
                                    .and_then(|item| item.get(key))
                                    .and_then(Value::as_str)
                            };
                            if said("type") == Some("agentMessage")
                                && let Some(text) = said("text")
                            {
                                match said("phase") {
                                    // A long answer can come in parts.
                                    Some("partial_answer" | "final_answer") => {
                                        answer.push(text.to_owned());
                                    }
                                    Some("commentary") => {}
                                    _ => last = Some(text.to_owned()),
                                }
                            }
                        }
                        "error"
                            if ours
                                && about.get("willRetry").and_then(Value::as_bool)
                                    == Some(true) =>
                        {
                            // A key that is not taken will not be taken the
                            // next time either.
                            let error = about.get("error").map(Value::to_string);
                            if error.is_some_and(|e| {
                                e.contains("401 Unauthorized")
                                    || e.contains("\"httpStatusCode\":401")
                            }) {
                                return Err(ProviderError::NotLoggedIn);
                            }
                            retries += 1;
                            tools.retrying(retries);
                        }
                        "error"
                            if ours
                                && about.get("willRetry").and_then(Value::as_bool)
                                    != Some(true) =>
                        {
                            failure = about.get("error").cloned();
                        }
                        "thread/tokenUsage/updated" if ours => {
                            self.used = about.get("tokenUsage").map(usage);
                        }
                        "turn/completed" if ours => {
                            let turn = about.get("turn").unwrap_or(&Value::Null);
                            for item in turn
                                .get("items")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                            {
                                allowed(item)?;
                            }
                            let status = turn.get("status").and_then(Value::as_str);
                            return Ok(match status {
                                Some("completed") => {
                                    let answer = if answer.is_empty() {
                                        last.unwrap_or_default()
                                    } else {
                                        answer.join("\n\n")
                                    };
                                    if answer.trim().is_empty() {
                                        Err(ProviderError::Failed("it answered nothing".into()))
                                    } else {
                                        Ok(answer)
                                    }
                                }
                                Some("failed") => Err(turn_error(
                                    turn.get("error")
                                        .filter(|e| !e.is_null())
                                        .or(failure.as_ref()),
                                )),
                                _ => Err(ProviderError::Failed(
                                    "it stopped before answering".to_owned(),
                                )),
                            });
                        }
                        _ => {}
                    }
                }
                (None, Some(id)) if id.as_u64() == Some(started) => {
                    if let Some(error) = message.get("error") {
                        return Err(turn_error(Some(error)));
                    }
                    if let Some(turn) = message.get("result").and_then(turn_id) {
                        self.turn = Some(turn);
                    }
                }
                _ => {}
            }
        }
    }
}

fn usage(told: &Value) -> Usage {
    let count = |at: &str| told.pointer(at).and_then(Value::as_u64);
    Usage {
        input: count("/total/inputTokens").unwrap_or(0),
        output: count("/total/outputTokens").unwrap_or(0),
        context: count("/last/totalTokens").zip(count("/modelContextWindow")),
    }
}

fn turn_id(holder: &Value) -> Option<String> {
    let id = holder.get("turn")?.get("id")?.as_str()?;
    Some(id.to_owned())
}

/// Stops at what a notification says the AI did or what was done to it.
fn watched(method: &str, about: &Value) -> Result<(), ProviderError> {
    match method {
        // A hook runs a command of the person's settings, outside the tools.
        _ if method.starts_with("hook/") => Err(ProviderError::Unsafe(
            "codex ran a hook of its own settings".to_owned(),
        )),
        "item/started" | "item/completed" => allowed(about.get("item").unwrap_or(&Value::Null)),
        "model/rerouted" => {
            let model = |key| {
                let name = about.get(key).and_then(Value::as_str);
                sanitize_short(name.unwrap_or("another model"), 100)
            };
            Err(ProviderError::Rerouted {
                from: model("fromModel"),
                to: model("toModel"),
            })
        }
        _ => Ok(()),
    }
}

fn allowed(item: &Value) -> Result<(), ProviderError> {
    let kind = item
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if ALLOWED_ITEMS.contains(&kind) {
        return Ok(());
    }
    Err(ProviderError::Unsafe(format!(
        "the AI did something outside its tools ({})",
        sanitize_short(kind, 60)
    )))
}

fn not_ours(method: &str) -> ProviderError {
    ProviderError::Unsafe(format!(
        "the AI asked for something that is not one of its tools ({})",
        sanitize_short(method, 60)
    ))
}

/// The thread that was started, only when it is as closed as was asked.
fn isolated(started: &Value) -> Result<&str, ProviderError> {
    let refuse = |what: &str| {
        Err(ProviderError::Unsafe(format!(
            "{what}, so nothing was sent to it"
        )))
    };
    if started.get("isolatedDynamicTools") != Some(&Value::Bool(true)) {
        return refuse("this codex does not confirm that the AI has only the tools of RustCry");
    }
    match started.get("instructionSources").and_then(Value::as_array) {
        Some(sources) if sources.is_empty() => {}
        Some(_) => return refuse("codex loaded instructions of its own from files"),
        // Saying nothing is not saying that there were none.
        None => {
            return refuse("this codex does not confirm that it loaded no instructions of its own");
        }
    }
    let sandbox = started.get("sandbox").and_then(|s| s.get("type"));
    if started.get("approvalPolicy").and_then(Value::as_str) != Some("never")
        || sandbox.and_then(Value::as_str) != Some("readOnly")
    {
        return refuse("codex did not keep the read-only rules it was given");
    }
    match started
        .get("thread")
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str)
    {
        Some(id) => Ok(id),
        None => Err(ProviderError::Failed("it started no conversation".into())),
    }
}

fn turn_error(error: Option<&Value>) -> ProviderError {
    let error = error.unwrap_or(&Value::Null);
    // An error of a request carries the details one level down.
    let error = error
        .get("data")
        .filter(|data| data.get("codexErrorInfo").is_some())
        .unwrap_or(error);
    let said = error.get("message").and_then(Value::as_str);
    let said = sanitize_short(said.unwrap_or("no reason was given"), SAID_CHARS);
    match error.get("codexErrorInfo").and_then(Value::as_str) {
        Some(
            "usageLimitExceeded"
            | "sessionBudgetExceeded"
            | "apiKeySpendLimitExceeded"
            | "projectSpendLimitExceeded"
            | "organizationSpendLimitExceeded"
            | "gatewaySpendLimitExceeded"
            | "rateLimitExceeded",
        ) => ProviderError::UsageLimit(said),
        Some("unauthorized") => ProviderError::NotLoggedIn,
        Some("contextWindowExceeded") => ProviderError::ContextFull,
        Some(
            "cyberPolicy"
            | "bioPolicy"
            | "misalignmentPolicyViolation"
            | "tooManyDenials"
            | "inferenceHookDenied",
        ) => ProviderError::Refused(said),
        _ => failure(said),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    use tempfile::TempDir;

    #[test]
    fn failures_any_ai_may_give_are_said_in_our_words() {
        let told = |said: &str| failure(said.to_owned()).to_string();
        assert_eq!(
            failure("unexpected status 401 Unauthorized: no".to_owned()),
            ProviderError::NotLoggedIn
        );
        assert!(told("unexpected status 503 Service Unavailable").contains("overloaded"));
        assert!(told("stream disconnected before completion").contains("connection"));
        assert!(told("something else").ends_with("something else"));
    }

    #[test]
    fn a_program_of_the_project_is_never_run() {
        let project = TempDir::new().unwrap();
        let root = project.path().canonicalize().unwrap();
        let program = root.join("codex");
        fs::write(&program, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let elsewhere = TempDir::new().unwrap();
        let link = elsewhere.path().join("codex");
        std::os::unix::fs::symlink(&program, &link).unwrap();
        for (named, path) in [
            (program.as_os_str(), OsStr::new("")),
            (OsStr::new("codex"), root.as_os_str()),
            (OsStr::new("codex"), elsewhere.path().as_os_str()),
        ] {
            let refused = find(named, path, &root, "codex", PROGRAM_VARIABLE)
                .unwrap_err()
                .to_string();
            assert!(refused.contains("inside the analysed project"), "{refused}");
        }
        for named in ["./codex", "not-there"] {
            let refused = find(
                OsStr::new(named),
                OsStr::new("."),
                &root,
                "codex",
                PROGRAM_VARIABLE,
            )
            .unwrap_err();
            assert!(refused.to_string().contains("was not found"), "{refused}");
        }
    }

    #[test]
    fn settings_of_codex_never_come_from_the_project() {
        let project = TempDir::new().unwrap();
        let root = project.path().canonicalize().unwrap();
        let outside = TempDir::new().unwrap();
        let within = |home: Option<&Path>, codex_home: Option<&Path>| {
            passed_on(&root, |name| match name {
                "HOME" => home.map(|p| p.as_os_str().to_owned()),
                "CODEX_HOME" => codex_home.map(|p| p.as_os_str().to_owned()),
                "LANG" => Some("C".into()),
                _ => None,
            })
            .map(|passed| passed.into_iter().map(|(name, _)| name).collect::<Vec<_>>())
        };
        let (away, here) = (outside.path(), root.as_path());
        let relative = Path::new("settings");
        assert_eq!(within(Some(away), None).unwrap(), ["HOME", "LANG"]);
        assert_eq!(
            within(Some(here), Some(away)).unwrap(),
            ["LANG", "CODEX_HOME"]
        );
        assert_eq!(within(Some(away), Some(here)).unwrap(), ["HOME", "LANG"]);
        for (home, codex_home) in [
            (here, None),
            (relative, None),
            (here, Some(here)),
            (here, Some(relative)),
        ] {
            let refused = within(Some(home), codex_home).unwrap_err().to_string();
            assert!(refused.contains("set CODEX_HOME"), "{refused}");
        }
        // A link to the project is the project.
        std::os::unix::fs::symlink(&root, away.join(".codex")).unwrap();
        assert!(within(Some(away), None).is_err());
    }

    #[test]
    fn errors_are_told_apart_and_a_refusal_stays_one() {
        let told = |info: &str| turn_error(Some(&json!({"message": "m", "codexErrorInfo": info})));
        assert_eq!(
            told("usageLimitExceeded"),
            ProviderError::UsageLimit("m".into())
        );
        assert_eq!(told("unauthorized"), ProviderError::NotLoggedIn);
        assert_eq!(told("contextWindowExceeded"), ProviderError::ContextFull);
        assert_eq!(told("cyberPolicy"), ProviderError::Refused("m".into()));
        assert_eq!(
            told("internalServerError"),
            ProviderError::Failed("m".into())
        );
    }
}
