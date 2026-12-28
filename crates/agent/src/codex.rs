//! Codex, through `codex app-server`: one line of JSON for each message, on the
//! input and output of the program.
//!
//! The program is another AI agent that could run commands and change files. It
//! is started in an empty folder of the data of the engine, with a clean
//! environment, and asked to have no tools but ours. It is stopped when it does not confirm that, when
//! it asks for anything else or when it does anything else.

use crate::{Cancel, Piece, Provider, ProviderError, Question, ToolResult, Tools};
use rustcry_core::text::{sanitize, sanitize_short};
use rustix::process::{Pid, Signal, geteuid, kill_process};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs::{self, DirBuilder},
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

/// The folder the program works in, inside the data of the engine. It is kept
/// empty and never deleted, so that stopping RustCry half way leaves nothing.
const ROOM: &str = "ai-room";

/// Names the program to run, instead of `codex`.
const PROGRAM_VARIABLE: &str = "RUSTCRY_CODEX";
/// What the program is told of the environment, besides `PATH`.
const PASSED_ON: [&str; 4] = ["HOME", "LANG", "LC_ALL", "CODEX_HOME"];
/// Longest line read from the program.
pub(crate) const LINE_LIMIT: u64 = 8 << 20;
/// Longest silence while the conversation is being set up, and afterwards.
const SETUP_SILENCE: Duration = Duration::from_secs(60);
pub(crate) const SILENCE: Duration = Duration::from_secs(5 * 60);
/// How often a cancel is looked for.
pub(crate) const TICK: Duration = Duration::from_millis(50);
/// How long the program has to end by itself before it is killed.
const GRACE: Duration = Duration::from_millis(500);
/// Most tool calls of one question. The tools refuse well before this.
pub(crate) const MOST_TOOL_CALLS: usize = 200;
/// Longest words of the program repeated to the person.
pub(crate) const SAID_CHARS: usize = 300;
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
        let data = std::path::absolute(data).map_err(|_| {
            ProviderError::Unavailable("the data folder of RustCry has no usable name".to_owned())
        })?;
        let project = project.canonicalize().map_err(|_| {
            ProviderError::Unavailable("the folder of the project cannot be opened".to_owned())
        })?;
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

    /// Starts the program and a thread of it that has only our tools.
    fn open(&self, question: &Question<'_>, cancel: &Cancel) -> Result<Opened, ProviderError> {
        let mut link = self.start()?;
        let limit = self.silence.min(SETUP_SILENCE);
        link.call(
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
        link.send(&json!({"method": "initialized"}));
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
        let started = link.call(
            "thread/start",
            json!({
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
            }),
            cancel,
            limit,
        )?;
        link.thread = isolated(&started)?.to_owned();
        let model = started.get("model").and_then(Value::as_str);
        Ok(Opened {
            model: model.map(|model| sanitize_short(model, 100)),
            link,
        })
    }

    fn start(&self) -> Result<Link, ProviderError> {
        let unavailable = |what: &str, error: &std::io::Error| {
            ProviderError::Unavailable(format!("{what}: {}", error.kind()))
        };
        // Looked at before each start: it is where the program works.
        let room = room(&self.data)?;
        let mut command = Command::new(&self.program);
        command
            .arg("app-server")
            .env_clear()
            .env("PATH", &self.path)
            .current_dir(&room)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // It can hold paths and addresses of this computer.
            .stderr(Stdio::null());
        command.envs(passed_on(&self.project, |name| env::var_os(name))?);
        let mut tries = 0;
        let mut child = loop {
            match command.spawn() {
                Ok(child) => break child,
                // A program that was just written can still be held open.
                Err(e) if e.kind() == ErrorKind::ExecutableFileBusy && tries < 20 => {
                    tries += 1;
                    thread::sleep(TICK);
                }
                Err(e) => return Err(unavailable("the codex program could not be started", &e)),
            }
        };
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
            requests: 0,
        };
        let (Some(mut stdin), Some(stdout)) = (stdin, stdout) else {
            return Err(ProviderError::Unavailable(
                "the codex program has no input or output".to_owned(),
            ));
        };
        // A thread of its own, so that a program that does not read never keeps
        // a cancel from being seen.
        thread::spawn(move || write_lines(&mut stdin, queued));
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
        let Some(link) = &mut self.link else {
            return Err(ProviderError::Unavailable("it is not running".to_owned()));
        };
        match link.turn(question, tools, cancel, silence) {
            Ok(ended) => {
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
    requests: u64,
}

impl Drop for Link {
    fn drop(&mut self) {
        let outgoing = &mut self.outgoing;
        // Closing its input asks it to end, also when `child` is only a script
        // that started the real program.
        end(&mut self.child, || *outgoing = None);
    }
}

/// Ends a program and everything it started: `ask` it first, and kill what is
/// still there a little later.
pub(crate) fn end(child: &mut Child, ask: impl FnOnce()) {
    // Looked for before anything ends: what a program leaves behind is no
    // longer known as its own.
    let started = descendants(child.id());
    ask();
    let until = Instant::now() + GRACE;
    while Instant::now() < until {
        if matches!(child.try_wait(), Ok(Some(_))) && !started.iter().any(|process| process.runs())
        {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    // It may already be gone.
    let _ = child.kill();
    let _ = child.wait();
    for process in started.iter().filter(|process| process.runs()) {
        if let Some(pid) = i32::try_from(process.id).ok().and_then(Pid::from_raw) {
            // It may have ended since.
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

/// A process, told apart from a later one with the same number by when it
/// started.
struct Process {
    id: u32,
    started: u64,
}

impl Process {
    fn runs(&self) -> bool {
        stat(self.id).is_some_and(|now| now.started == self.started && now.state != "Z")
    }
}

struct Stat {
    state: String,
    parent: u32,
    started: u64,
}

/// What Linux says of a process.
fn stat(id: u32) -> Option<Stat> {
    let line = fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
    // The name of the program, between brackets, can hold anything.
    let mut fields = line.rsplit_once(')')?.1.split_whitespace();
    let state = fields.next()?.to_owned();
    let parent = fields.next()?.parse().ok()?;
    let started = fields.nth(17)?.parse().ok()?;
    Some(Stat {
        state,
        parent,
        started,
    })
}

/// The processes that `root` started, and those that they started.
fn descendants(root: u32) -> Vec<Process> {
    let mut children: BTreeMap<u32, Vec<Process>> = BTreeMap::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        if let Some(stat) = stat(id) {
            let started = stat.started;
            children
                .entry(stat.parent)
                .or_default()
                .push(Process { id, started });
        }
    }
    let mut found: Vec<Process> = children.remove(&root).unwrap_or_default();
    let mut at = 0;
    while let Some(parent) = found.get(at).map(|process| process.id) {
        found.extend(children.remove(&parent).unwrap_or_default());
        at += 1;
    }
    found
}

/// The folder the program works in, made when it is not there. It is used only
/// when it is a folder of this user, not a link, with nothing in it: a program
/// that reads instructions or settings from where it is finds none.
pub(crate) fn room(data: &Path) -> Result<PathBuf, ProviderError> {
    let room = data.join(ROOM);
    // With where it is, for the person who is told to remove or empty it.
    let place = sanitize(&room.display().to_string());
    let refused = |words: &str| ProviderError::Unavailable(format!("{words} ({place})"));
    let failed = |error: std::io::Error| {
        ProviderError::Unavailable(format!(
            "the folder the AI works in (ai-room, in the data folder of RustCry) cannot be made \
             or read: {} ({place})",
            error.kind()
        ))
    };
    let private = |folder: &Path| DirBuilder::new().recursive(true).mode(0o700).create(folder);
    private(data).map_err(failed)?;
    match DirBuilder::new().mode(0o700).create(&room) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(failed(error)),
        _ => {}
    }
    // Not followed: a link would choose where the program works.
    let found = fs::symlink_metadata(&room).map_err(failed)?;
    if !found.is_dir() {
        return Err(refused(
            "the folder the AI works in (ai-room, in the data folder of RustCry) is a link or not \
             a folder; remove it and try again",
        ));
    }
    if found.uid() != geteuid().as_raw() {
        return Err(refused(
            "the folder the AI works in (ai-room, in the data folder of RustCry) belongs to \
             another user; remove it and try again",
        ));
    }
    if found.mode() & 0o777 != 0o700 {
        fs::set_permissions(&room, fs::Permissions::from_mode(0o700)).map_err(failed)?;
    }
    if fs::read_dir(&room).map_err(failed)?.next().is_some() {
        return Err(refused(
            "the folder the AI works in (ai-room, in the data folder of RustCry) has files in it; \
             empty it and try again",
        ));
    }
    Ok(room)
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
        if let Some(outgoing) = &self.outgoing {
            // A program that is gone is noticed when reading.
            let _ = outgoing.send(format!("{message}\n"));
        }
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
        let started = self.request(
            "turn/start",
            json!({
                "threadId": self.thread,
                "input": [{"type": "text", "text": question.text}],
            }),
        );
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

/// An error of the program as one of ours.
/// Failures that any AI may give, said in words of our own, or else what its
/// program said.
pub(crate) fn failure(said: String) -> ProviderError {
    let lower = said.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&["401 unauthorized"]) {
        ProviderError::NotLoggedIn
    } else if has(&["overloaded", "503 service unavailable"]) {
        ProviderError::Failed("its service is overloaded: try again in a moment".to_owned())
    } else if has(&[
        "empty or malformed response",
        "stream disconnected",
        "connection error",
        "connection refused",
        "econnrefused",
        "econnreset",
        "enotfound",
        "etimedout",
        "fetch failed",
        "error sending request",
    ]) {
        ProviderError::Failed("the connection to its service failed: try again".to_owned())
    } else {
        ProviderError::Failed(said)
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

/// What was read from the program.
#[derive(Debug)]
pub(crate) enum Received {
    Message(Value),
    TooLong,
    NotJson,
}

/// Writes what is queued, until there is no more or the program stops reading.
pub(crate) fn write_lines(output: &mut impl Write, queued: Receiver<String>) {
    for line in queued {
        if output.write_all(line.as_bytes()).is_err() || output.flush().is_err() {
            break;
        }
    }
}

/// Reads until the other end closes, sends something that cannot be used or
/// nobody listens: `give` then says so.
pub(crate) fn read_lines(input: &mut impl BufRead, give: impl Fn(Received) -> bool) {
    loop {
        let mut line = Vec::new();
        match input
            .by_ref()
            .take(LINE_LIMIT + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        let message = if line.len() as u64 > LINE_LIMIT {
            Received::TooLong
        } else {
            serde_json::from_slice(&line).map_or(Received::NotJson, Received::Message)
        };
        let usable = matches!(message, Received::Message(_));
        if !give(message) || !usable {
            return;
        }
    }
}

/// Whether `path` is in `project`, as written or where it leads.
pub(crate) fn inside(path: &Path, project: &Path) -> bool {
    let real = path.canonicalize().ok();
    let parent = path
        .parent()
        .and_then(|parent| parent.canonicalize().ok())
        .zip(path.file_name())
        .map(|(parent, name)| parent.join(name));
    [Some(path.to_owned()), real, parent]
        .into_iter()
        .flatten()
        .any(|path| path.starts_with(project))
}

/// The `PATH` a program is given: nothing of the project.
pub(crate) fn outside_of(path: &OsStr, project: &Path) -> OsString {
    let outside = env::split_paths(path).filter(|dir| dir.is_absolute() && !inside(dir, project));
    env::join_paths(outside).unwrap_or_default()
}

/// The absolute path of the program `named`, never one of the project.
/// `what` is the program looked for and `variable` the one that names it.
pub(crate) fn find(
    named: &OsStr,
    path: &OsStr,
    project: &Path,
    what: &str,
    variable: &str,
) -> Result<PathBuf, ProviderError> {
    let runs = |file: &Path| {
        fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let found = if named.as_bytes().contains(&b'/') {
        Some(PathBuf::from(named)).filter(|file| file.is_absolute() && runs(file))
    } else {
        env::split_paths(path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(named))
            .find(|file| runs(file))
    };
    let Some(found) = found else {
        return Err(ProviderError::Unavailable(format!(
            "the {what} program was not found; install it, or set {variable} to its absolute path"
        )));
    };
    if inside(&found, project) {
        return Err(ProviderError::Unavailable(format!(
            "the {what} program that was found is inside the analysed project, so it is not run"
        )));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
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
