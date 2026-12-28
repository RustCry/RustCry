//! The tools of RustCry as an MCP server, for any AI program that takes one:
//! nothing here belongs to one of them.
//!
//! The program starts the bridge, a command of RustCry that only carries lines
//! to and from a socket of this process. So the tools are served here, where
//! the engine, the filter and the person are. An adapter writes the settings of
//! its program from [`Channel::server`], and hands the lines that arrive to
//! [`protocol`] and, once its program was seen to be closed in, to [`call`].

use crate::{
    ProviderError, Question, ToolResult, Tools,
    process::{Received, TICK, inside, read_lines},
};
use rustcry_core::text::hex;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, DirBuilder, File},
    io::{BufRead, BufReader, ErrorKind, Read},
    os::unix::{
        fs::DirBuilderExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// The name of our server.
pub(crate) const SERVER: &str = "rustcry";
/// How long the bridge has to show its key.
const KEY_WAIT: Duration = Duration::from_secs(2);

/// How a program is to start our server.
pub(crate) struct Server {
    pub program: String,
    pub arguments: Vec<String>,
    /// Holds the key: the file it is written to is for this user alone.
    pub environment: BTreeMap<&'static str, String>,
}

/// The socket of one conversation and its key.
pub(crate) struct Channel {
    listener: UnixListener,
    key: String,
    socket: PathBuf,
    folder: Folder,
}

/// What arrives from the bridge.
pub(crate) enum Heard {
    /// It showed the key; answers to it are written here.
    Joined(UnixStream),
    /// A line of it.
    Line(Received),
}

impl Channel {
    /// Makes the folder, the socket and the key.
    pub(crate) fn open(project: &Path) -> std::io::Result<Self> {
        let folder = Folder::new(project)?;
        let key = random()?;
        let socket = folder.0.join("s");
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            key,
            socket,
            folder,
        })
    }

    /// Where an adapter puts the settings of its program.
    pub(crate) fn folder(&self) -> &Path {
        &self.folder.0
    }

    /// How the program is to start the bridge, the command `bridge`.
    pub(crate) fn server(&self, bridge: &[OsString]) -> std::io::Result<Server> {
        let text = |value: &std::ffi::OsStr| {
            value
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| std::io::Error::from(ErrorKind::InvalidFilename))
        };
        let mut words = bridge.iter().map(|word| text(word));
        let program = words
            .next()
            .ok_or_else(|| std::io::Error::from(ErrorKind::NotFound))??;
        Ok(Server {
            program,
            arguments: words.collect::<std::io::Result<Vec<_>>>()?,
            environment: BTreeMap::from([
                ("RUSTCRY_BRIDGE_SOCKET", text(self.socket.as_os_str())?),
                ("RUSTCRY_BRIDGE_KEY", self.key.clone()),
            ]),
        })
    }

    /// Waits for the bridge on a thread of its own, until `stop`. Gives back
    /// the folder, to be kept while the program runs.
    pub(crate) fn listen(
        self,
        stop: Arc<AtomicBool>,
        give: impl Fn(Heard) -> bool + Send + 'static,
    ) -> Folder {
        let Self {
            listener,
            key,
            folder,
            ..
        } = self;
        thread::spawn(move || accept(&listener, &key, &stop, give));
        folder
    }
}

/// A folder of one conversation alone, for the socket and the settings of the
/// bridge. It is removed with the conversation.
#[derive(Debug)]
pub(crate) struct Folder(PathBuf);

impl Folder {
    fn new(project: &Path) -> std::io::Result<Self> {
        // The runtime folder is short and private; a socket has a short name.
        let base = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute() && !inside(folder, project))
            .unwrap_or_else(env::temp_dir);
        let folder = base.join(format!("rustcry-{}", &random()?[..16]));
        DirBuilder::new().mode(0o700).create(&folder)?;
        Ok(Self(folder))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // What could not be removed holds a key of a socket that is closed.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn random() -> std::io::Result<String> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(hex(&bytes))
}

/// Waits for the bridge, takes the first that shows the key and passes its
/// lines on.
fn accept(listener: &UnixListener, key: &str, stop: &AtomicBool, give: impl Fn(Heard) -> bool) {
    while !stop.load(Ordering::SeqCst) {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(TICK);
                continue;
            }
            Err(_) => return,
        };
        let Some((mut input, answers)) = shown(stream, key) else {
            continue;
        };
        if give(Heard::Joined(answers)) {
            read_lines(&mut input, |line| give(Heard::Line(line)));
        }
        return;
    }
}

/// The two ways of a connection that began with the key.
fn shown(stream: UnixStream, key: &str) -> Option<(BufReader<UnixStream>, UnixStream)> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(KEY_WAIT)).ok()?;
    let answers = stream.try_clone().ok()?;
    let mut input = BufReader::new(stream);
    let mut line = String::new();
    input.by_ref().take(256).read_line(&mut line).ok()?;
    if line.trim_end() != key {
        return None;
    }
    input.get_ref().set_read_timeout(None).ok()?;
    Some((input, answers))
}

/// The answer to a message of MCP that is not a call of a tool, when it asks
/// for one.
pub(crate) fn protocol(asked: &Value, question: &Question<'_>) -> Option<Value> {
    // A notification has no number and asks for nothing.
    let id = asked.get("id")?;
    let answer = match asked.get("method").and_then(Value::as_str) {
        Some("initialize") => {
            let version = asked
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18");
            json!({"result": {
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
            }})
        }
        Some("tools/list") => {
            let tools: Vec<Value> = question
                .tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": tool.arguments,
                    })
                })
                .collect();
            json!({"result": {"tools": tools}})
        }
        Some("ping") => json!({"result": {}}),
        _ => json!({"error": {"code": -32601, "message": "There is no such method."}}),
    };
    let mut answer = answer;
    if let Some(answer) = answer.as_object_mut() {
        answer.insert("jsonrpc".to_owned(), json!("2.0"));
        answer.insert("id".to_owned(), id.clone());
    }
    Some(answer)
}

/// Serves a call of a tool.
pub(crate) fn call(
    asked: &Value,
    question: &Question<'_>,
    tools: &mut dyn Tools,
) -> Result<Value, ProviderError> {
    let params = asked.get("params").unwrap_or(&Value::Null);
    let tool = params.get("name").and_then(Value::as_str);
    let Some(tool) = tool.filter(|name| question.tools.iter().any(|t| t.name == *name)) else {
        return Err(ProviderError::Unsafe(
            "the AI asked for something that is not one of its tools".to_owned(),
        ));
    };
    let arguments = params.get("arguments").unwrap_or(&Value::Null);
    let ToolResult { text, ok } = tools.call(tool, arguments);
    Ok(json!({
        "jsonrpc": "2.0",
        "id": asked.get("id").cloned().unwrap_or_default(),
        "result": {
            "content": [{"type": "text", "text": text}],
            "isError": !ok,
        },
    }))
}
