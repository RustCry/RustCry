//! The state of the console and what each key does. Nothing here draws or
//! touches the engine, so it can be tried without a terminal.

use super::{
    chat,
    command::{self, Command},
    editor::Editor,
    listing,
    pages::{
        Data, Effect, Numbers, Purpose, Question,
        coverage::CoveragePage,
        findings::FindingsPage,
        notebook::NotebookPage,
        overlay::{self, Overlay},
        uses::UsesView,
    },
    session::{Session, Tone},
    settings::{Lang, Settings},
    worker::{Job, Message, Outcome},
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rustcry_agent::Step;
use rustcry_core::{finding::RunStatus, text::sanitize_short};
use rustcry_engine::{Kind, Progress};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

mod ai;
mod answers;
mod commands;
mod input;
mod jobs;
mod text;

use text::here;

/// How long a first press waits for the second one.
const ARMED: Duration = Duration::from_secs(3);
/// Lines one step of the wheel moves on the pages.
const WHEEL: usize = 3;
/// The pause the keyboard has to make before it answers the question the AI
/// brings by itself.
const SETTLE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Session,
    Findings,
    Coverage,
    Notebook,
}

pub const TABS: [(Tab, &str, &str); 4] = [
    (Tab::Session, "Session", "Conversa"),
    (Tab::Findings, "Findings", "Falhas"),
    (Tab::Coverage, "Coverage", "Cobertura"),
    (Tab::Notebook, "Notebook", "Caderno"),
];

/// A job under way.
pub struct Busy {
    pub what: String,
    pub since: Instant,
    pub stop: Arc<AtomicBool>,
    pub stops: bool,
    may_be_left: bool,
    /// It keeps something the person wrote.
    writes: bool,
    quiet: bool,
    /// What it reads, so that a failure is not tried again and again.
    wanted: Option<Wanted>,
    /// The console moved to another folder since it started: its answer is
    /// about something else.
    stale: bool,
    /// It is a question to the AI.
    ai: bool,
    /// The conversation it belongs to was ended: nothing more of it is shown.
    dropped: bool,
    /// The AI had a check run.
    checked: bool,
}

/// What a page is missing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Findings,
    Map,
    Tools,
    Notebook,
    Detail,
    Seen,
}

/// A yes or no question, which starts at "no".
pub struct Ask {
    pub question: Question,
    pub yes: bool,
}

/// A line being written for a page.
pub struct Typing {
    pub purpose: Purpose,
    pub editor: Editor,
}

/// What a second press of the same key will do.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Armed {
    Empty,
    Leave,
}

/// What the console loop has to do after a key.
#[derive(Debug)]
pub enum Action {
    Nothing,
    Start(Job, Arc<AtomicBool>),
    Leave,
}

/// How long the drawn name takes to come in.
const REVEAL: Duration = Duration::from_millis(600);

pub struct App {
    /// A question written while the AI worked, as typed and as it is sent.
    /// It goes when the answer is in.
    next_question: Option<(String, String)>,
    pub folder: PathBuf,
    pub settings: Settings,
    /// Where the settings are written, when there is such a place.
    settings_file: Option<PathBuf>,
    /// The file there could not be used.
    pub spare_settings: bool,
    pub tab: Tab,
    pub session: Session,
    pub findings: FindingsPage,
    pub coverage: CoveragePage,
    pub notebook: NotebookPage,
    pub data: Data,
    pub numbers: Numbers,
    /// What was last asked: how many lines had been sent, and its heading.
    asked: Option<(usize, String)>,
    /// The files the AI read for the question that runs.
    read: std::collections::BTreeSet<String>,
    pub overlay: Option<Overlay>,
    pub typing: Option<Typing>,
    pub ask: Option<Ask>,
    /// [`SETTLE`], which tries without a keyboard make shorter.
    pub settle: Duration,
    /// When the AI's question came, or the last key pressed too soon after it.
    unsettled: Option<Instant>,
    pub busy: Option<Busy>,
    /// Asked for while something was being read, to run right after.
    queued: Option<(String, Job)>,
    /// A page being read while the AI works.
    aside: Option<Busy>,
    /// What could not be read, not to be tried again until something changes.
    failed: Vec<Wanted>,
    /// The finding whose page could not be read.
    failed_detail: Option<String>,
    armed: Option<(Armed, Instant)>,
    /// Said in place of the keys until the next one.
    pub flash: Option<(Tone, String)>,
    leaving: bool,
    /// When the screen was first drawn, while the name is still coming in.
    pub opened: Option<Instant>,
    /// Which conversation with the AI this is. It changes when one ends.
    pub conversation: u64,
    /// The stored conversation the next question goes on with.
    pub continuing: Option<String>,
    /// The stored conversation the AI is holding now.
    talking: Option<String>,
    /// The folders the person agreed to send to the AI, until leaving.
    consented: Vec<PathBuf>,
}

impl App {
    pub fn new(folder: PathBuf, settings: Settings, settings_file: Option<PathBuf>) -> Self {
        Self {
            folder,
            settings,
            settings_file,
            spare_settings: false,
            tab: Tab::Session,
            session: Session::default(),
            findings: FindingsPage::default(),
            coverage: CoveragePage::default(),
            next_question: None,
            notebook: NotebookPage::default(),
            data: Data::default(),
            numbers: Numbers::default(),
            overlay: None,
            typing: None,
            ask: None,
            settle: SETTLE,
            unsettled: None,
            busy: None,
            queued: None,
            aside: None,
            failed: Vec::new(),
            failed_detail: None,
            armed: None,
            flash: None,
            leaving: false,
            opened: None,
            conversation: 0,
            continuing: None,
            talking: None,
            asked: None,
            read: std::collections::BTreeSet::new(),
            consented: Vec::new(),
        }
    }

    fn lang(&self) -> Lang {
        self.settings.language
    }

    fn t<'a>(&self, en: &'a str, pt: &'a str) -> &'a str {
        self.lang().pick(en, pt)
    }

    /// How much of the drawn name is in, while it is still coming.
    pub fn reveal(&self) -> Option<usize> {
        let since = self.opened.filter(|_| self.settings.animations)?.elapsed();
        (since < REVEAL).then(|| {
            let part = since.as_millis() * super::art::width() as u128 / REVEAL.as_millis();
            usize::try_from(part).unwrap_or(usize::MAX)
        })
    }

    /// Whether the console is waiting for a job before it can leave.
    pub fn leaving(&self) -> bool {
        self.leaving
    }

    /// Something asked for is still to run.
    pub fn pending(&self) -> bool {
        self.queued.is_some()
    }

    /// Whether another thing asked for now would have to be turned away: work
    /// runs, or one is already waiting for what is being read.
    fn occupied(&self) -> bool {
        self.queued.is_some() || self.busy.as_ref().is_some_and(|b| !b.quiet)
    }

    /// What is said at the foot, while it is fresh.
    pub fn hint(&self) -> Option<&(Tone, String)> {
        match self.armed {
            Some((_, at)) if at.elapsed() > ARMED => None,
            _ => self.flash.as_ref(),
        }
    }

    fn note(&mut self, tone: Tone, text: impl Into<String>) {
        self.flash = Some((tone, text.into()));
    }
}
