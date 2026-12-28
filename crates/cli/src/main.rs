//! Command line of the RustCry engine.

mod ask;
mod bridge;
mod check;
mod console;
mod decision;
mod doctor;
mod forget;
mod index;
mod map;
mod modules;
mod notes;
mod open;
mod report;
mod status;
mod talks;

use clap::{CommandFactory, Parser, Subcommand};
use rustcry_core::{
    envelope::{Envelope, ExitCode},
    text::sanitize,
};
use rustcry_engine::{Channel, Engine, EngineError};
use serde::Serialize;
use std::{io::Write as _, path::PathBuf};

#[derive(Parser)]
#[command(
    name = "rustcry",
    version,
    about = "Understand and check a project without running it"
)]
struct Cli {
    /// Print one JSON document instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// Folder with extra rule packs.
    #[arg(long, global = true, value_name = "DIR")]
    packs: Vec<PathBuf>,
    /// Without one, the console opens.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Started by the program of the AI to reach the RustCry that is open.
    #[command(hide = true)]
    Bridge,
    /// Work on a folder in the console. `rustcry` alone does the same.
    Console {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Ask the AI about the security of a project. It only analyses; what it
    /// reads is filtered and goes to the provider of the AI chosen in the
    /// settings, Codex or Claude, with your account.
    Ask {
        /// The project folder.
        path: PathBuf,
        /// What you want to know.
        question: String,
        /// Let modules of your own run if the AI asks. Those that come with
        /// RustCry run without this: they only read, in closed rooms.
        #[arg(long)]
        allow_check: bool,
        /// Go on with the last conversation about the folder: its questions
        /// and answers are sent to the AI again.
        #[arg(long = "continue")]
        go_on: bool,
    },
    /// List the conversations with the AI about a project, or delete one.
    Talks {
        /// The project folder.
        path: PathBuf,
        /// Delete the conversation with this number or name.
        #[arg(long, value_name = "ID")]
        delete: Option<String>,
    },
    /// Read a folder without running anything in it.
    Open {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Do not remember this reading.
        #[arg(long)]
        no_memory: bool,
        /// Take over the memory of the folder that was at this path, which is
        /// gone. Without --yes, only say what would happen.
        #[arg(long, value_name = "OLD", conflicts_with = "no_memory")]
        moved_from: Option<PathBuf>,
        /// Confirm --moved-from.
        #[arg(long, requires = "moved_from")]
        yes: bool,
    },
    /// Show what is in a folder and what has not been looked at.
    Map {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Run the installed tools on a copy of the project, in closed rooms.
    Check {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Run only this module.
        #[arg(long)]
        module: Option<String>,
    },
    /// Have the AI investigate the project with a focus. The same as `ask`
    /// with a question made for it.
    Audit {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// all, access, data, secrets, exposed or again.
        #[arg(long, default_value = "all")]
        focus: String,
    },
    /// Where the work on a project stands and what would come next.
    Status {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Only what concerns this file or folder.
        #[arg(long, value_name = "PATH")]
        about: Option<PathBuf>,
    },
    /// Write one document with what was found, how sure it is and what was
    /// not looked at. It needs no AI.
    Report {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Write it to this new file, outside the project, instead of
        /// printing it.
        #[arg(long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// List what the tools reported the last time they ran.
    Findings {
        /// The project folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Show one result in full.
        #[arg(long)]
        id: Option<String>,
        /// Reject that finding, saying why. It is kept and no longer counts,
        /// until the code it is about changes.
        #[arg(long, value_name = "WHY", requires = "id", conflicts_with = "reopen")]
        reject: Option<String>,
        /// Take a rejection back.
        #[arg(long, requires = "id")]
        reopen: bool,
    },
    /// Delete what is remembered of a project. The folder is not touched.
    Forget {
        /// The project folder. It may be gone already.
        path: PathBuf,
        /// Delete it. Without this, only say what would be deleted.
        #[arg(long)]
        yes: bool,
    },
    /// Keep what was decided about a project, and why; approve, reject or replace it.
    Decision(decision::Args),
    /// Keep a goal, a note or something to do about a project.
    Note {
        /// The project folder.
        path: PathBuf,
        /// What to keep.
        #[arg(required_unless_present = "done")]
        text: Option<String>,
        /// What it is.
        #[arg(long = "as", value_name = "KIND", default_value = "note")]
        kind: notes::KindArg,
        /// A file or folder of the project it is about. May be repeated.
        #[arg(long, value_name = "PATH")]
        about: Vec<PathBuf>,
        /// Close the record with this id, instead of writing one.
        #[arg(long, value_name = "ID", conflicts_with_all = ["text", "about", "kind"])]
        done: Option<String>,
    },
    /// List the tool modules, or download one.
    Modules {
        #[command(subcommand)]
        action: Option<ModulesAction>,
    },
    /// Show which tools are available on this machine.
    Doctor,
}

#[derive(Subcommand)]
enum ModulesAction {
    /// Download the image of a module. This uses the network.
    Install {
        /// Module name.
        #[arg(required_unless_present = "all")]
        name: Option<String>,
        /// Every module that is not installed yet.
        #[arg(long, conflicts_with = "name")]
        all: bool,
    },
    /// Look at a module of yours and approve it, so that it is used.
    Trust {
        /// Module name.
        name: String,
    },
}

/// A failure with a stable code.
pub struct Failure {
    code: &'static str,
    error: anyhow::Error,
}

impl Failure {
    fn new(code: &'static str, error: impl Into<anyhow::Error>) -> Self {
        Self {
            code,
            error: error.into(),
        }
    }
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        Self {
            code: error.code(),
            error: error.into(),
        }
    }
}

/// The console needs a person at a terminal; anything else is told so.
fn console(engine: &Engine, path: &std::path::Path, json: bool) -> Result<ExitCode, Failure> {
    use std::io::IsTerminal as _;
    if json || !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(Failure::new(
            "usage",
            anyhow::anyhow!(
                "the console needs a terminal; a script gives a command: rustcry --help"
            ),
        ));
    }
    console::run(engine, path)
}

fn dispatch(cli: &Cli, command: &Command) -> Result<ExitCode, Failure> {
    let engine = Engine::from_environment(cli.packs.clone())?;
    let (engine, json) = (&engine, cli.json);
    match command {
        Command::Console { path } => console(engine, path, json),
        Command::Ask {
            path,
            question,
            allow_check,
            go_on,
        } => ask::run(engine, path, question, *allow_check, *go_on, json),
        Command::Talks { path, delete: None } => talks::list(engine, path, json),
        Command::Talks {
            path,
            delete: Some(which),
        } => talks::delete(engine, path, which, json),
        Command::Open {
            path,
            no_memory,
            moved_from: None,
            ..
        } => open::run(engine, path, !no_memory, json),
        Command::Open {
            path,
            moved_from: Some(old),
            yes,
            ..
        } => open::moved(engine, path, old, *yes, json),
        Command::Note {
            path,
            text,
            kind,
            about,
            done,
        } => match (done, text) {
            (Some(id), _) => notes::close(engine, path, id, json),
            (None, text) => notes::write(
                engine,
                path,
                text.as_deref().unwrap_or_default(),
                *kind,
                about,
                json,
            ),
        },
        Command::Decision(args) => decision::run(engine, args, json),
        Command::Map { path } => map::run(engine, path, json),
        Command::Check { path, module } => check::run(engine, path, module.as_deref(), json),
        Command::Audit { path, focus } => {
            let focus = rustcry_agent::Focus::from_name(focus).ok_or_else(|| {
                Failure::new(
                    "usage",
                    anyhow::anyhow!("the focus is all, access, data, secrets, exposed or again"),
                )
            })?;
            ask::run(engine, path, &focus.question(true), false, false, json)
        }
        Command::Status { path, about } => status::run(engine, path, about.as_deref(), json),
        Command::Report { path, output } => report::run(engine, path, output.as_deref(), json),
        Command::Findings { path, id: None, .. } => check::findings(engine, path, json),
        Command::Findings {
            path,
            id: Some(id),
            reject,
            reopen,
        } => match (reject, reopen) {
            (None, false) => check::finding(engine, path, id, json),
            _ => check::decide(engine, path, id, reject.as_deref(), json),
        },
        Command::Forget { path, yes } => forget::run(engine, path, *yes, json),
        Command::Modules { action: None } => modules::list(engine, json),
        Command::Modules {
            action: Some(ModulesAction::Install { name, .. }),
        } => modules::install(engine, name.as_deref(), json),
        Command::Modules {
            action: Some(ModulesAction::Trust { name }),
        } => modules::trust(engine, name, channel(), json),
        Command::Doctor => doctor::run(engine, json),
        // Answered before any engine was made.
        Command::Bridge => Ok(ExitCode::Ok),
    }
}

/// Prints either the JSON envelope or the text for people.
pub fn emit<T: Serialize>(
    json: bool,
    command: &str,
    data: T,
    text: impl FnOnce(&T) -> String,
) -> Result<(), Failure> {
    let out = if json {
        serde_json::to_string_pretty(&Envelope::success(command, data))
            .map(rustcry_core::text::json_safe)
            .map_err(|e| Failure::new("output", e))?
            + "\n"
    } else {
        text(&data)
    };
    print(&out)
}

/// Writes to standard output. A closed pipe is not an error.
fn print(out: &str) -> Result<(), Failure> {
    match std::io::stdout().write_all(out.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(Failure::new("output", e)),
        _ => Ok(()),
    }
}

/// Arguments that could not be understood. Help and version are not mistakes.
/// A script that asked for JSON gets it here too.
fn usage(error: &clap::Error) -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .take_while(|a| a != "--")
        .collect();
    if !error.use_stderr() || !args.iter().any(|a| a == "--json") {
        error.exit();
    }
    let commands = Cli::command();
    let name = args
        .iter()
        .find_map(|a| commands.find_subcommand(a))
        .map_or("rustcry", clap::Command::get_name);
    let message = error.to_string().trim().to_owned();
    let envelope: Envelope<()> = Envelope::failure(name, "usage", message);
    if let Ok(out) = serde_json::to_string_pretty(&envelope).map(rustcry_core::text::json_safe) {
        let _ = print(&format!("{out}\n"));
    }
    std::process::ExitCode::from(ExitCode::Error as u8)
}

/// How what is being written reaches the engine. A program can pretend to be a
/// terminal, so this is never taken as proof of a person.
fn channel() -> Channel {
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        Channel::Terminal
    } else {
        Channel::Program
    }
}

fn main() -> std::process::ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return usage(&error),
    };
    // Nothing after `rustcry` is the console on the current folder.
    let console = Command::Console { path: ".".into() };
    let command = cli.command.as_ref().unwrap_or(&console);
    // It only carries lines: no engine, and nothing of its own on the output.
    if matches!(command, Command::Bridge) {
        return bridge::run();
    }
    let name = match command {
        Command::Console { .. } => "console",
        Command::Ask { .. } => "ask",
        Command::Talks { .. } => "talks",
        Command::Open { .. } => "open",
        Command::Map { .. } => "map",
        Command::Check { .. } => "check",
        Command::Findings { .. } => "findings",
        Command::Report { .. } => "report",
        Command::Audit { .. } => "ask",
        Command::Status { .. } => "status",
        Command::Forget { .. } => "forget",
        Command::Note { .. } => "note",
        Command::Decision(_) => "decision",
        Command::Modules { .. } => "modules",
        Command::Doctor => "doctor",
        Command::Bridge => "bridge",
    };
    let result = dispatch(&cli, command);
    let code = match result {
        Ok(code) => code,
        Err(failure) => {
            // The engine's messages already say what caused them. Walking the
            // chain would repeat it, and could reach text the engine did not write.
            let message = failure.error.to_string();
            if cli.json {
                let envelope: Envelope<()> = Envelope::failure(name, failure.code, message);
                if let Ok(out) =
                    serde_json::to_string_pretty(&envelope).map(rustcry_core::text::json_safe)
                {
                    // Nothing left to do if the error itself cannot be written.
                    let _ = print(&format!("{out}\n"));
                }
            } else {
                eprintln!("error: {}", sanitize(&message));
            }
            if failure.code == "needs_authorisation" {
                ExitCode::NeedsAuthorization
            } else {
                ExitCode::Error
            }
        }
    };
    std::process::ExitCode::from(code as u8)
}
