//! The door between the engine and an AI.
//!
//! The AI only analyses. It is given a closed list of tools that read, keep a
//! note and ask the person for a check; none runs a command, changes a file of
//! the project, approves or rejects anything. The engine does all the work, and
//! all that goes to the AI passes through one filter first.
//!
//! Everything here is synchronous: a client runs a question on a thread of its
//! own and answers [`Person`] through channels.

mod audit;
mod claude;
mod codex;
mod earlier;
pub mod fake;
mod filter;
mod mcp;
mod port;
mod process;
mod talk;

pub use audit::{FOCUSES, Focus};
pub use claude::Claude;
pub use codex::{Codex, Language};
pub use port::{ToolSpec, tools};
pub use talk::{Conversation, INSTRUCTIONS};

use rustcry_engine::{EngineError, Progress};
use serde_json::Value;
use std::{
    ffi::OsString,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// An AI that RustCry can talk to. Another one is added here, with a module
/// that implements [`Provider`]; the tools, the memory and the screen are the
/// same for all of them.
#[derive(Debug)]
pub struct Adapter {
    /// The name of its program, which other accounts follow with a number.
    pub program: &'static str,
    /// How the person is told of it.
    pub name: &'static str,
    /// Who receives what is sent.
    pub company: &'static str,
    /// Names another program to run.
    pub variable: &'static str,
    /// Whether the terms of the company may not allow a subscription to be used
    /// from another program.
    pub subscription_unclear: bool,
    /// Asks the program whether it is logged in: it ends well when it is.
    status: &'static [&'static str],
    make: Make,
}

type Make =
    fn(&Path, &Path, Language, &str, Vec<OsString>) -> Result<Box<dyn Provider>, ProviderError>;

/// Every AI there is, the one used when the program is not known first.
pub const ADAPTERS: [Adapter; 2] = [
    Adapter {
        program: "codex",
        name: "Codex",
        company: "OpenAI",
        variable: "RUSTCRY_CODEX",
        subscription_unclear: false,
        status: &["login", "status"],
        make: |project, data, language, chosen, _| {
            Ok(Box::new(Codex::new(project, data, language, chosen)?))
        },
    },
    Adapter {
        program: "claude",
        name: "Claude",
        company: "Anthropic",
        variable: "RUSTCRY_CLAUDE",
        subscription_unclear: true,
        status: &["auth", "status"],
        make: |project, data, language, chosen, bridge| {
            Ok(Box::new(Claude::new(
                project, data, language, chosen, bridge,
            )?))
        },
    },
];

/// A model the person can choose, and the efforts it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    /// The name it is asked for by.
    pub id: String,
    /// The efforts it takes, the lightest first.
    pub efforts: Vec<String>,
}

/// Whether `program` says it is logged in; `None` when it cannot be asked.
/// Nothing of the project is given to it.
pub fn logged_in(program: &str, project: &Path, data: &Path) -> Option<bool> {
    let (data, project) = process::folders(data, project).ok()?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = process::find(
        program.as_ref(),
        &path,
        &project,
        adapter(program).program,
        adapter(program).variable,
    )
    .ok()?;
    let room = process::room(&data).ok()?;
    let path = process::outside_of(&path, &project);
    let mut command = process::command(&found, &path, &room);
    // Only what the question itself would be given, and no folder of settings
    // inside the project.
    for name in [
        "HOME",
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "ANTHROPIC_API_KEY",
        "LANG",
    ] {
        let outside = |value: &OsString| {
            !(name.ends_with("HOME") || name.ends_with("DIR"))
                || (Path::new(value).is_absolute() && !process::inside(Path::new(value), &project))
        };
        if let Some(value) = std::env::var_os(name).filter(outside) {
            command.env(name, value);
        }
    }
    let mut child = command
        .args(adapter(program).status)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + Duration::from_secs(8);
    while Instant::now() < until {
        if let Some(status) = child.try_wait().ok()? {
            return Some(status.success());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Already gone is as good as stopped.
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// The models `program` offers. Codex is asked; Claude Code has no list, so
/// these are the names it documents.
pub fn models(program: &str, project: &Path, data: &Path) -> Vec<Model> {
    if adapter(program).program == "claude" {
        let efforts = ["low", "medium", "high", "xhigh", "max"].map(str::to_owned);
        return ["opus", "sonnet", "haiku", "fable"]
            .into_iter()
            .map(|id| Model {
                id: id.to_owned(),
                efforts: efforts.to_vec(),
            })
            .collect();
    }
    Codex::with_program(program, project, data, Language::English)
        .and_then(|codex| codex.models())
        .unwrap_or_default()
}

/// The AI whose program is `program`.
pub fn adapter(program: &str) -> &'static Adapter {
    let file = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let [fallback, others @ ..] = &ADAPTERS;
    others
        .iter()
        .find(|adapter| file.starts_with(adapter.program))
        .unwrap_or(fallback)
}

/// The AI whose program is `chosen`, for the folder at `project`. `bridge` is
/// the command of RustCry that carries the tools to a program that takes them
/// as an MCP server.
pub fn provider(
    project: &Path,
    data: &Path,
    language: Language,
    chosen: &str,
    bridge: Vec<OsString>,
) -> Result<Box<dyn Provider>, ProviderError> {
    (adapter(chosen).make)(project, data, language, chosen, bridge)
}

/// The person the AI works for, as the client reaches them.
pub trait Person {
    /// Asks whether the AI may have what it asked for. Only a clear yes counts.
    fn approve(&mut self, request: &CheckRequest) -> bool;
    /// Says what the AI did.
    fn saw(&mut self, step: &Step);
}

/// The AI asks for the tools to be run over the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckRequest {
    /// Why, in the words of the AI: not verified, and safe to print on one
    /// line.
    pub why: String,
    /// Some of what would run is a module the person added.
    pub own: bool,
}

/// Something the AI did, to show the person. Every text is safe to print on one
/// line; the client words it in the language of the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Append a filtered line of live text and clear the current draft.
    AnswerLine {
        /// The complete line, without its newline.
        text: String,
    },
    /// Replace the current unfinished line of live text.
    AnswerDraft {
        /// The filtered preview. An empty string clears the draft.
        text: String,
    },
    /// The question left with something replaced in it.
    Rewritten {
        /// The question as it was sent.
        text: String,
    },
    /// Earlier questions and answers left again with this question.
    SentAgain {
        /// How many of them.
        messages: usize,
    },
    /// It read the summary of the project.
    Brief,
    /// It looked for this.
    Searched {
        /// What it looked for.
        term: String,
    },
    /// It read a file.
    Read {
        /// The file.
        file: String,
        /// The line it asked for.
        line: Option<u32>,
    },
    /// It read one finding.
    ReadFinding {
        /// The finding.
        id: String,
    },
    /// It kept a note, marked as written by the AI.
    Noted {
        /// What it says.
        text: String,
    },
    /// A check the person allowed is running.
    Checking(Progress),
    /// A check the person allowed could not run.
    CheckFailed {
        /// Why, in the words of the engine.
        why: String,
    },
    /// The tools run at its request, without asking: they only read.
    Running {
        /// Why, in the words of the AI.
        why: String,
    },
    /// The service of the AI did not answer and is being tried again.
    Retrying {
        /// Which try this is.
        attempt: u64,
    },
    /// It said what it makes of a finding of a tool.
    Assessed {
        /// The finding.
        id: String,
        /// What it concluded.
        reading: rustcry_engine::Reading,
    },
    /// It looked at which tools there are.
    Modules,
    /// It kept something it suspects.
    Suspected {
        /// The file.
        file: String,
        /// The line.
        line: u32,
        /// Its name.
        title: String,
        /// How grave it would be.
        severity: rustcry_engine::Severity,
    },
    /// It wrote a description of the project, to be confirmed.
    Drafted {
        /// What it says.
        text: String,
    },
    /// It asked for something the engine refused.
    Refused {
        /// The tool, when it is one of the list.
        tool: Option<&'static str>,
    },
    /// A tool call was refused or failed, with the reason sent to the AI.
    ToolFailed {
        /// The tool, when it is one of the list.
        tool: Option<&'static str>,
        /// Fixed words that do not repeat paths or data from a request.
        why: &'static str,
    },
}

/// A provider's live message as it is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    /// A new message begins. Drop the unfinished line of the previous one.
    Start,
    /// Text appended to the current message.
    Text(&'a str),
}

/// Asks the engine for tools and reports progress.
pub trait Tools {
    /// Runs the tool `name` with `arguments`. A name that is not of the list is
    /// refused.
    fn call(&mut self, name: &str, arguments: &Value) -> ToolResult;

    /// Reports live text. The provider returns the authoritative answer separately.
    fn writing(&mut self, _piece: Piece<'_>) {}

    /// The service of the AI did not answer and its program is trying again,
    /// for the `attempt`th time. The person is told, so that a wait is not
    /// taken for work.
    fn retrying(&mut self, attempt: u64) {
        let _ = attempt;
    }
}

/// What a tool gave back, to be sent to the AI as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolResult {
    /// The text, already filtered.
    pub text: String,
    /// False when the request was refused or could not be served.
    pub ok: bool,
}

/// What is put to an AI.
#[derive(Debug)]
pub struct Question<'a> {
    /// The rules of RustCry for the AI.
    pub instructions: &'a str,
    /// The only tools it has.
    pub tools: &'a [ToolSpec],
    /// What the person asked, already filtered.
    pub text: &'a str,
}

/// An AI. One value holds one conversation: it remembers what was said before.
pub trait Provider: Send {
    /// Who it is, such as `codex`.
    fn name(&self) -> String;
    /// The model it answers with.
    fn model(&self) -> String;
    /// The model and the effort the person chose, for what is asked from now
    /// on. `None` leaves what the account uses.
    fn prefer(&mut self, _model: Option<String>, _effort: Option<String>) {}
    /// What the last answer used, when the program says.
    fn usage(&self) -> Option<Usage> {
        None
    }
    /// Whether it still holds what was said before. When it does not, the
    /// person is to be told before the next question.
    fn remembers(&self) -> bool {
        true
    }
    /// Gets ready for a question, sending nothing of it or of the project, so
    /// that [`Provider::model`] is known and a failure comes before anything is
    /// kept.
    fn connect(&mut self, question: &Question<'_>, cancel: &Cancel) -> Result<(), ProviderError> {
        let _ = (question, cancel);
        Ok(())
    }
    /// Answers one question, using `tools` as often as it needs, and stops soon
    /// after `cancel` is set.
    fn ask(
        &mut self,
        question: &Question<'_>,
        tools: &mut dyn Tools,
        cancel: &Cancel,
    ) -> Result<String, ProviderError>;
}

/// Tokens of the last answer, as the program of the AI counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Sent, including what the company had kept from before.
    pub input: u64,
    /// What it wrote.
    pub output: u64,
    /// How much of the window of the conversation is taken, and its size.
    pub context: Option<(u64, u64)>,
}

/// Why there is no answer from the AI.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    /// It is not installed, not logged in or cannot be reached.
    #[error("the AI is not available: {0}")]
    Unavailable(String),
    /// Its program has no login that works.
    #[error("the AI is not logged in: log in with its own program and try again")]
    NotLoggedIn,
    /// The account cannot be used any more for now.
    #[error("the usage limit of the AI account was reached: {0}")]
    UsageLimit(String),
    /// What was said no longer fits.
    #[error("the conversation no longer fits in the AI: the next question starts a new one")]
    ContextFull,
    /// It would not answer. The request is never reworded to get past this.
    #[error("the AI refused: {0}")]
    Refused(String),
    /// It stopped with an error.
    #[error("the AI failed: {0}")]
    Failed(String),
    /// It was stopped because it could have done more than use its tools. The
    /// conversation is over.
    #[error("the AI was stopped for safety: {0}")]
    Unsafe(String),
    /// The service would have answered with another model, so it was stopped.
    #[error("the AI service moved the question from {from} to {to}, so it was stopped")]
    Rerouted {
        /// The model the conversation began with.
        from: String,
        /// The one it was moved to.
        to: String,
    },
    /// It said nothing for too long.
    #[error("the AI said nothing for too long, so it was stopped")]
    Silent,
    /// The person stopped it.
    #[error("cancelled")]
    Cancelled,
}

/// Set by the person to stop a question, and seen by the AI and by the engine.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Asks the question to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether it was asked to stop.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0)
    }
}

/// A cancel that is set through a flag the client already holds.
impl From<Arc<AtomicBool>> for Cancel {
    fn from(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }
}

/// What the AI answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The text, with nothing that could move a terminal. Lines are kept.
    pub text: String,
}

/// Why a question could not be served.
#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// There is nothing to ask.
    #[error("write what you want to ask")]
    EmptyQuestion,
    /// Cutting it would change what was asked.
    #[error("the question is too long: at most 4000 characters")]
    TooLong,
    /// The engine could not serve it, or could not keep the conversation.
    #[error(transparent)]
    Engine(#[from] EngineError),
    /// The AI gave no answer.
    #[error(transparent)]
    Provider(#[from] ProviderError),
}
