//! Starting, talking to and ending the programs that answer questions.

use crate::ProviderError;
use rustcry_core::text::sanitize;
use rustix::process::{Pid, Signal, geteuid, kill_process};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs::{self, DirBuilder},
    io::{BufRead, ErrorKind, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

/// The folder the program works in, inside the data of the engine. It is kept
/// empty and never deleted, so that stopping RustCry half way leaves nothing.
const ROOM: &str = "ai-room";

/// Longest line read from the program.
const LINE_LIMIT: u64 = 8 << 20;
/// Longest silence while waiting for an answer.
pub(crate) const SILENCE: Duration = Duration::from_secs(5 * 60);
/// How often a cancel is looked for.
pub(crate) const TICK: Duration = Duration::from_millis(50);
/// How long the program has to end by itself before it is killed.
const GRACE: Duration = Duration::from_millis(500);
/// Most tool calls of one question. The tools refuse well before this.
pub(crate) const MOST_TOOL_CALLS: usize = 200;
/// Longest words of the program repeated to the person.
pub(crate) const SAID_CHARS: usize = 300;

/// The program starts in its own folder and is given only the environment we set.
pub(crate) fn command(program: &Path, path: &OsStr, room: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("PATH", path)
        .current_dir(room)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // It can hold paths and addresses of this computer.
        .stderr(Stdio::null());
    command
}

pub(crate) fn spawn(command: &mut Command, what: &str) -> Result<Child, ProviderError> {
    let mut tries = 0;
    loop {
        match command.spawn() {
            Ok(child) => return Ok(child),
            // A program that was just written can still be held open.
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                thread::sleep(TICK);
            }
            Err(e) => {
                return Err(ProviderError::Unavailable(format!(
                    "the {what} program could not be started: {}",
                    e.kind()
                )));
            }
        }
    }
}

/// The names of the data and project folders, as used to start the program.
pub(crate) fn folders(data: &Path, project: &Path) -> Result<(PathBuf, PathBuf), ProviderError> {
    let data = std::path::absolute(data).map_err(|_| {
        ProviderError::Unavailable("the data folder of RustCry has no usable name".to_owned())
    })?;
    let project = project.canonicalize().map_err(|_| {
        ProviderError::Unavailable("the folder of the project cannot be opened".to_owned())
    })?;
    Ok((data, project))
}

/// Ends a program and everything it started: close its input first, and kill
/// what is still there a little later.
pub(crate) fn end(child: &mut Child, outgoing: &mut Option<Sender<String>>) {
    // Looked for before anything ends: what a program leaves behind is no
    // longer known as its own.
    let started = descendants(child.id());
    // Closing its input asks it to end, also when `child` is only a script
    // that started the real program.
    *outgoing = None;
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

/// What was read from the program.
#[derive(Debug)]
pub(crate) enum Received {
    Message(Value),
    TooLong,
    NotJson,
}

/// Writes on a thread of its own, so that a program that does not read never
/// keeps a cancel from being seen.
pub(crate) fn start_writer(mut output: ChildStdin, queued: Receiver<String>) {
    thread::spawn(move || {
        for line in queued {
            if output.write_all(line.as_bytes()).is_err() || output.flush().is_err() {
                break;
            }
        }
    });
}

/// Queues a message for the program.
pub(crate) fn send(outgoing: &Option<Sender<String>>, message: &Value) {
    if let Some(outgoing) = outgoing {
        // A program that is gone is noticed when reading.
        let _ = outgoing.send(format!("{message}\n"));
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
