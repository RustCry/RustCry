//! `rustcry` with nothing after it: the console in the terminal.

mod app;
mod art;
mod chat;
#[cfg(test)]
mod chat_tests;
mod command;
mod draw;
mod editor;
mod keys;
mod listing;
#[cfg(test)]
mod page_tests;
mod pages;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;
mod words;
mod worker;

pub(crate) use settings::Lang;

/// What the person chose, as the commands outside the console read it.
pub(crate) fn chosen() -> Settings {
    Settings::load(settings_file().as_deref()).0
}

/// The yes to send a folder to an AI goes with its memory.
pub(crate) fn forget_sending(folder: &Path) -> std::io::Result<()> {
    let Some(file) = settings_file() else {
        return Ok(());
    };
    let (mut chosen, problem) = Settings::load(Some(&file));
    if problem.is_none() && chosen.forget_sending(folder) {
        chosen.save(&file)?;
    }
    Ok(())
}

/// The command that carries the tools to Claude Code: this program.
pub(crate) fn bridge_command() -> Vec<std::ffi::OsString> {
    // Without it the AI says it cannot be used; Codex does not need it.
    std::env::current_exe()
        .map(|program| vec![program.into_os_string(), "bridge".into()])
        .unwrap_or_default()
}

/// The AI that `program` is, and who it sends to.
pub(crate) fn who(program: &str) -> (&'static str, &'static str) {
    let adapter = rustcry_agent::adapter(program);
    (adapter.name, adapter.company)
}

pub(crate) fn answer_language() -> rustcry_agent::Language {
    let (chosen, _) = Settings::load(settings_file().as_deref());
    chat::language(chosen.language)
}

/// What the AI did, in the words of the command line. Nothing for the steps of
/// a check.
pub(crate) fn step_in_english(step: &rustcry_agent::Step) -> Option<String> {
    chat::step(step, settings::Lang::En, &|_| 0)
}

fn settings_file() -> Option<PathBuf> {
    settings::place(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

use crate::Failure;
use app::{Action, App};
use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{
            self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste,
            EnableMouseCapture, Event, KeyEventKind, MouseEventKind,
        },
        execute,
    },
};
use rustcry_core::envelope::ExitCode;
use rustcry_engine::Engine;
pub(crate) use settings::Settings;
use std::{
    io, panic,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// How often the screen is drawn when nothing is typed.
const TICK: Duration = Duration::from_millis(100);
/// While something is being drawn across the screen.
const FRAME: Duration = Duration::from_millis(30);

pub fn run(engine: &Engine, path: &Path) -> Result<ExitCode, Failure> {
    let folder = path
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .ok_or_else(|| {
            Failure::new(
                "not_a_directory",
                anyhow::anyhow!("not a folder: {}", path.display()),
            )
        })?;
    let file = settings_file();
    // A file that cannot be used is said on the screen, not a reason to stop.
    let (chosen, problem) = Settings::load(file.as_deref());
    let first = !chosen.setup_done;
    let mut app = App::new(folder, chosen, file);
    // Nothing is read, run or sent before these screens are gone through.
    if first {
        app.set_up(true, pages::setup::Step::Language);
    }
    if let Some(problem) = problem {
        app.spare_settings = true;
        let kept = "It is kept beside it as config.toml.old if you change a setting.";
        app.session
            .say(session::Tone::Error, &format!("{problem} {kept}"));
    }
    let failed = |e: io::Error| Failure::new("terminal", e);
    let mut terminal = ratatui::try_init().map_err(failed)?;
    restore_on_panic();
    // Bracketed paste keeps pasted line breaks from arriving as Enter.
    let outcome = execute!(io::stdout(), EnableBracketedPaste)
        .and_then(|()| screen(&mut terminal, engine, app));
    give_back();
    ratatui::try_restore().map_err(failed)?;
    outcome.map_err(failed)?;
    Ok(ExitCode::Ok)
}

/// Undoes what the console asked of the terminal.
fn give_back() {
    let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
}

/// A fault in the console puts the terminal back. A fault in the work thread is
/// reported on the screen, which has to stay as it is.
fn restore_on_panic() {
    let restore = panic::take_hook();
    let console = thread::current().id();
    panic::set_hook(Box::new(move |info| {
        if thread::current().id() == console {
            give_back();
            restore(info);
        }
    }));
}

fn screen(terminal: &mut DefaultTerminal, engine: &Engine, mut app: App) -> io::Result<()> {
    let (send, receive) = mpsc::channel();
    let ai = chat::installed(engine.data_dir().to_path_buf());
    let mut talks = chat::Talks::new(engine.clone(), send, ai);
    let outcome = turns(terminal, &mut app, &mut talks, &receive);
    // A question still open is not a yes, and the thread that waits for the
    // answer has to hear so before it can end.
    app.ask = None;
    talks.close();
    outcome
}

fn turns(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    talks: &mut chat::Talks,
    receive: &mpsc::Receiver<worker::Message>,
) -> io::Result<()> {
    let colours = art::Colours::from_environment();
    // The mouse is captured so that the wheel scrolls instead of arriving as
    // arrows. It follows the setting, which can change while running.
    let mut captured = false;
    app.opened = Some(Instant::now());
    loop {
        if captured != app.settings.mouse {
            captured = app.settings.mouse;
            if captured {
                execute!(io::stdout(), EnableMouseCapture)?;
            } else {
                execute!(io::stdout(), DisableMouseCapture)?;
            }
        }
        while let Ok(message) = receive.try_recv() {
            app.receive(message);
        }
        if app.leaving() && app.busy.is_none() && !app.pending() {
            return Ok(());
        }
        // What the page in front is missing is read without being asked.
        if let Action::Start(job, stop) = app.next() {
            talks.start(app, job, stop);
        }
        // A conversation the console ended takes the program of the AI along.
        talks.follow(app.conversation);
        terminal.draw(|frame| view::draw(frame, app, colours))?;
        let wait = if app.reveal().is_some() { FRAME } else { TICK };
        if !event::poll(wait)? {
            continue;
        }
        // All that is waiting is taken before drawing again, so that a turn of
        // the wheel or a long key press does not lag behind.
        loop {
            let action = match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => app.key(key),
                Event::Paste(text) => {
                    app.paste(&text);
                    Action::Nothing
                }
                Event::Mouse(mouse) => {
                    match mouse.kind {
                        MouseEventKind::ScrollUp => app.wheel(true),
                        MouseEventKind::ScrollDown => app.wheel(false),
                        _ => {}
                    }
                    Action::Nothing
                }
                _ => Action::Nothing,
            };
            match action {
                Action::Nothing => {}
                Action::Leave => return Ok(()),
                Action::Start(job, stop) => talks.start(app, job, stop),
            }
            if !event::poll(Duration::ZERO)? {
                break;
            }
        }
    }
}
