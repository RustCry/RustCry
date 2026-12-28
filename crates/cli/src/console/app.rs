//! The state of the console and what each key does. Nothing here draws or
//! touches the engine, so it can be tried without a terminal.

use super::{
    chat,
    command::{self, Command},
    editor::Editor,
    listing,
    pages::{
        Data, Effect, Numbers, Purpose, Question,
        findings::FindingsPage,
        map::{MapPage, View},
        notebook::NotebookPage,
        overlay::{self, Overlay},
        tools::ToolsPage,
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

/// How long a first press waits for the second one.
const ARMED: Duration = Duration::from_secs(3);
/// Lines one step of the wheel moves on the pages.
const WHEEL: usize = 3;
/// The pause the keyboard has to make before it answers the question the AI
/// brings by itself.
const SETTLE: Duration = Duration::from_secs(1);

/// Words of the command line that mean something else here.
const HERE: &[(&str, &str)] = &[
    (
        "`rustcry modules` and `rustcry modules install <name>`",
        "the Tools tab and /install <name>",
    ),
    (
        "has not been run: rustcry check",
        "has not been run: /check",
    ),
    (
        "the structure of a project: rustcry check",
        "the structure of a project: /check",
    ),
    ("rustcry note <folder> \"...\" --as goal", "/goal <text>"),
    (
        "To take it over: rustcry open",
        "To take it over, in a shell outside this console: rustcry open",
    ),
    ("(use --json to see all)", "(all of them: the Findings tab)"),
];

/// Text of the command line in the words of the console.
fn here(text: &str) -> String {
    HERE.iter()
        .fold(text.to_owned(), |text, (from, to)| text.replace(from, to))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Session,
    Findings,
    Map,
    Tools,
    Notebook,
}

pub const TABS: [(Tab, &str, &str); 5] = [
    (Tab::Session, "Session", "Conversa"),
    (Tab::Findings, "Findings", "Falhas"),
    (Tab::Map, "Map", "Mapa"),
    (Tab::Tools, "Tools", "Ferramentas"),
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
    pub folder: PathBuf,
    pub settings: Settings,
    /// Where the settings are written, when there is such a place.
    settings_file: Option<PathBuf>,
    /// The file there could not be used.
    pub spare_settings: bool,
    pub tab: Tab,
    pub session: Session,
    pub findings: FindingsPage,
    pub map: MapPage,
    pub tools: ToolsPage,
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
            map: MapPage::default(),
            tools: ToolsPage::default(),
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

    /// The job that reads what the page in front is missing, if it is free.
    pub fn next(&mut self) -> Action {
        if self.busy.is_some() {
            return self.read_aside();
        }
        // What was asked for runs even on the way out: it may be a note.
        if let Some((what, job)) = self.queued.take() {
            return self.begin(what, job, None);
        }
        if self.leaving {
            return Action::Nothing;
        }
        match self.missing() {
            Some((what, job)) => {
                let text = self.t("reading", "a ler").to_owned();
                self.begin(text, job, Some(what))
            }
            None => Action::Nothing,
        }
    }

    /// The AI can work for minutes: the pages do not wait for it to be read.
    fn read_aside(&mut self) -> Action {
        if self.aside.is_some() || self.leaving || !self.busy.as_ref().is_some_and(|b| b.ai) {
            return Action::Nothing;
        }
        let Some((what, job)) = self.missing() else {
            return Action::Nothing;
        };
        let text = self.t("reading", "a ler").to_owned();
        let main = self.busy.take();
        let action = self.begin(text, job, Some(what));
        self.aside = self.busy.take();
        self.busy = main;
        action
    }

    /// Whether the job that stops with `stop` runs beside another.
    pub fn is_aside(&self, stop: &Arc<AtomicBool>) -> bool {
        self.aside
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(&b.stop, stop))
    }

    /// What the page in front shows and does not have yet.
    fn missing(&self) -> Option<(Wanted, Job)> {
        let findings = self.data.report.is_none() && !self.data.unchecked;
        let wanted = match self.tab {
            Tab::Session if findings => Some((Wanted::Findings, Job::Findings)),
            Tab::Findings if findings => Some((Wanted::Findings, Job::Findings)),
            Tab::Findings => self.missing_detail(),
            Tab::Map if findings => Some((Wanted::Findings, Job::Findings)),
            Tab::Map if self.data.map.is_none() => Some((Wanted::Map, Job::Map)),
            Tab::Tools if self.data.tools.is_none() => Some((Wanted::Tools, Job::Tools)),
            Tab::Notebook if self.data.notebook.is_none() => {
                Some((Wanted::Notebook, Job::Notebook))
            }
            _ => None,
        };
        wanted.filter(|(what, _)| !self.failed.contains(what))
    }

    fn missing_detail(&self) -> Option<(Wanted, Job)> {
        let id = self.findings.open.as_ref()?;
        if self.failed_detail.as_ref() == Some(id)
            || self.data.detail.as_ref().is_some_and(|d| d.id == *id)
        {
            return None;
        }
        let f = self
            .data
            .report
            .as_ref()?
            .findings
            .iter()
            .find(|f| f.id == *id)?;
        Some((
            Wanted::Detail,
            Job::Detail {
                id: id.clone(),
                module: f.finding.module.clone(),
                file: f.finding.path.clone(),
                line: f.finding.line,
            },
        ))
    }

    fn begin(&mut self, what: String, job: Job, wanted: Option<Wanted>) -> Action {
        let stop = Arc::new(AtomicBool::new(false));
        let ai = matches!(job, Job::Ask(_));
        if ai {
            let text = self.t(
                "  the AI is thinking… Esc stops it.",
                "  a IA está a pensar… Esc para.",
            );
            // The bar under the box says it too, so it folds with the steps.
            self.session.say(Tone::Detail, text.trim_start());
        }
        self.busy = Some(Busy {
            what,
            since: Instant::now(),
            stop: Arc::clone(&stop),
            stops: job.stops(),
            may_be_left: job.may_be_left(),
            writes: job.writes(),
            quiet: job.quiet(),
            wanted,
            stale: false,
            ai,
            dropped: false,
            checked: false,
        });
        Action::Start(job, stop)
    }

    /// Starts a job asked for by the person, or keeps it for right after what
    /// is only being read. Refused while other work runs.
    fn run(&mut self, what: String, job: Job) -> Action {
        if self.occupied() {
            self.say_busy();
            return Action::Nothing;
        }
        match &self.busy {
            None => self.begin(what, job, None),
            Some(_) => {
                self.queued = Some((what, job));
                Action::Nothing
            }
        }
    }

    fn say_busy(&mut self) {
        let text = self.t(
            "Busy: wait for this to finish. Ctrl-C stops a check or the AI.",
            "Ocupado: espera que acabe. Ctrl-C para uma verificação ou a IA.",
        );
        self.note(Tone::Warning, text.to_owned());
    }

    fn switch(&mut self, forward: bool) {
        let at = TABS.iter().position(|(t, ..)| *t == self.tab).unwrap_or(0);
        let count = TABS.len();
        let next = if forward {
            (at + 1) % count
        } else {
            (at + count - 1) % count
        };
        if let Some((tab, ..)) = TABS.get(next) {
            self.go(*tab);
        }
    }

    pub fn go(&mut self, tab: Tab) {
        self.tab = tab;
        // Coming back to a page tries again what failed.
        self.failed.clear();
        self.failed_detail = None;
        self.data.error = None;
    }

    pub fn wheel(&mut self, up: bool) {
        if let Some(overlay) = &mut self.overlay {
            match overlay {
                Overlay::Help { scroll } => {
                    *scroll = if up {
                        scroll.saturating_sub(WHEEL)
                    } else {
                        scroll.saturating_add(WHEEL)
                    };
                }
                Overlay::Settings { picked } => {
                    *picked = if up {
                        picked.saturating_sub(1)
                    } else {
                        (*picked + 1).min(overlay::SETTINGS - 1)
                    };
                }
            }
            return;
        }
        match self.tab {
            Tab::Session => self.session.wheel(up),
            Tab::Findings => self.findings.step(up, WHEEL, &self.data),
            Tab::Map => self.map.step(up, 1, &self.data),
            Tab::Tools => self.tools.step(up, 1, &self.data),
            Tab::Notebook => self.notebook.step(up, 1, &self.data),
        }
    }

    pub fn paste(&mut self, text: &str) {
        if self.ask.is_some() || self.overlay.is_some() {
            return;
        }
        self.armed = None;
        self.flash = None;
        if let Some(typing) = &mut self.typing {
            typing.editor.paste(text);
            return;
        }
        // Text has one place to go.
        self.go(Tab::Session);
        self.session.editor.paste(text);
        self.session.changed();
    }

    pub fn key(&mut self, key: KeyEvent) -> Action {
        // Whoever is already typing is not made to watch.
        self.opened = None;
        let armed = self
            .armed
            .take()
            .filter(|(_, at)| at.elapsed() <= ARMED)
            .map(|(what, _)| what);
        self.flash = None;
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.ask.is_some() {
            return self.answer(key.code, control);
        }
        if self.overlay.is_some() {
            return self.over(key.code, control);
        }
        if self.typing.is_some() {
            return self.type_in(key, control);
        }
        match key.code {
            KeyCode::Char('c') if control => return self.interrupt(armed),
            KeyCode::Char('o') if control && self.tab == Tab::Session => {
                self.session.detail = !self.session.detail;
                return Action::Nothing;
            }
            KeyCode::Char('d')
                if control && (self.tab != Tab::Session || self.session.editor.is_empty()) =>
            {
                return if armed == Some(Armed::Leave) || self.leaving {
                    self.leave()
                } else {
                    let text = self.t(
                        "Press Ctrl-D again to leave.",
                        "Ctrl-D outra vez para sair.",
                    );
                    self.arm(Armed::Leave, text.to_owned())
                };
            }
            _ => {}
        }
        let boxed = self.tab == Tab::Session && !self.session.editor.is_empty();
        let menu = self.tab == Tab::Session && !self.session.menu().is_empty();
        match key.code {
            KeyCode::Tab if !menu => self.switch(true),
            KeyCode::BackTab => self.switch(false),
            KeyCode::Right if !boxed && !control => self.switch(true),
            KeyCode::Left if !boxed && !control => self.switch(false),
            _ => {
                return if self.tab == Tab::Session {
                    self.session_key(key, armed)
                } else {
                    self.page_key(key)
                };
            }
        }
        Action::Nothing
    }

    fn session_key(&mut self, key: KeyEvent, armed: Option<Armed>) -> Action {
        if key.code == KeyCode::Esc {
            return self.escape(armed);
        }
        let menu = self.session.menu();
        if !menu.is_empty() {
            let count = menu.len();
            let picked = &mut self.session.picked;
            match key.code {
                KeyCode::Up => {
                    *picked = (*picked + count - 1) % count;
                    return Action::Nothing;
                }
                KeyCode::Down => {
                    *picked = (*picked + 1) % count;
                    return Action::Nothing;
                }
                KeyCode::Tab | KeyCode::Enter => {
                    let Some(spec) = menu.get((*picked).min(count - 1)) else {
                        return Action::Nothing;
                    };
                    let more = if spec.takes.is_empty() { "" } else { " " };
                    let needs = spec.needs_more();
                    self.session.editor.set(&format!("/{}{more}", spec.name));
                    self.session.changed();
                    // Enter takes the command, and runs it when nothing is missing.
                    if key.code == KeyCode::Enter && !needs {
                        return self.enter();
                    }
                    return Action::Nothing;
                }
                _ => {}
            }
        }
        if key.code == KeyCode::Enter {
            if key.modifiers.contains(KeyModifiers::ALT) || self.session.editor.take_line_sign() {
                self.session.editor.insert('\n');
                self.session.changed();
                return Action::Nothing;
            }
            return self.enter();
        }
        if key.code == KeyCode::Char('?') && self.session.editor.is_empty() {
            self.overlay = Some(Overlay::Help { scroll: 0 });
            return Action::Nothing;
        }
        self.session.key(key);
        Action::Nothing
    }

    fn page_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Char('?') => {
                self.overlay = Some(Overlay::Help { scroll: 0 });
                return Action::Nothing;
            }
            // A command is typed on the session page.
            KeyCode::Char('/') => {
                self.go(Tab::Session);
                if self.session.editor.is_empty() {
                    self.session.key(key);
                }
                return Action::Nothing;
            }
            _ => {}
        }
        let effect = match self.tab {
            Tab::Findings => self.findings.key(key, &self.data),
            Tab::Map => self.map.key(key, &mut self.data),
            Tab::Tools => self.tools.key(key, &self.data),
            Tab::Notebook => self.notebook.key(key, &self.data),
            Tab::Session => Effect::None,
        };
        match effect {
            Effect::None => {}
            Effect::Start(job, what) => return self.run(what, job),
            Effect::Type(purpose) => {
                self.typing = Some(Typing {
                    purpose,
                    editor: Editor::default(),
                });
            }
            Effect::Ask(_) if self.occupied() => self.say_busy(),
            Effect::Ask(question) => {
                self.ask = Some(Ask {
                    question,
                    yes: false,
                });
            }
            Effect::Finding(id) => {
                self.go(Tab::Findings);
                self.findings.show(id);
            }
            Effect::LookAgain(..) if self.occupied() => self.say_busy(),
            Effect::LookAgain(id, place) => {
                self.go(Tab::Session);
                let question = format!(
                    "{} {id} ({place}). {}",
                    self.t("Look again at the suspicion", "Volta a ver a suspeita"),
                    self.t(
                        "Read the code as it is now: is it still there, and what shows it?",
                        "Lê o código como está agora: continua lá, e o que o mostra?"
                    )
                );
                self.session.say(Tone::Typed, &question);
                return self.question(question);
            }
            Effect::WhoUses(_) if self.occupied() => self.say_busy(),
            Effect::WhoUses(path) => {
                self.go(Tab::Map);
                self.map.go(View::Uses);
                self.data.impact = None;
                let what = self.t("who uses this file", "quem usa este ficheiro");
                return self.run(what.to_owned(), Job::Impact(path));
            }
            // Going back never stops the work: Ctrl-C does that.
            Effect::Leave => self.go(Tab::Session),
        }
        Action::Nothing
    }

    /// Keys while the help or the settings are open.
    fn over(&mut self, key: KeyCode, control: bool) -> Action {
        let close = key == KeyCode::Esc
            || key == KeyCode::Char('q')
            || (control && key == KeyCode::Char('c'));
        if close {
            self.overlay = None;
            return Action::Nothing;
        }
        match &mut self.overlay {
            Some(Overlay::Help { scroll }) => match key {
                KeyCode::Up => *scroll = scroll.saturating_sub(1),
                KeyCode::Down => *scroll = scroll.saturating_add(1),
                KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                KeyCode::PageDown => *scroll = scroll.saturating_add(10),
                KeyCode::Home => *scroll = 0,
                KeyCode::End => *scroll = usize::MAX,
                KeyCode::Enter | KeyCode::Char('?') => self.overlay = None,
                _ => {}
            },
            Some(Overlay::Settings { picked }) => {
                let forward = match key {
                    KeyCode::Up => {
                        *picked = picked.saturating_sub(1);
                        return Action::Nothing;
                    }
                    KeyCode::Down => {
                        *picked = (*picked + 1).min(overlay::SETTINGS - 1);
                        return Action::Nothing;
                    }
                    KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ') => true,
                    KeyCode::Left => false,
                    _ => return Action::Nothing,
                };
                let which = *picked;
                overlay::change(&mut self.settings, which, forward);
                self.keep_settings();
            }
            None => {}
        }
        Action::Nothing
    }

    fn keep_settings(&mut self) {
        let Some(file) = &self.settings_file else {
            let text = self.t(
                "There is nowhere to keep this: it lasts until you leave.",
                "Não há onde guardar: vale até saíres.",
            );
            self.note(Tone::Warning, text.to_owned());
            return;
        };
        if self.spare_settings {
            // The person's own choices are in it, however it is broken.
            // One set aside before is kept too.
            let aside = (1..100)
                .map(|n| file.with_extension(format!("toml.old{n}")))
                .fold(file.with_extension("toml.old"), |first, next| {
                    if first.exists() { next } else { first }
                });
            if let Err(error) = std::fs::rename(file, aside) {
                let text = format!(
                    "{} {error}",
                    self.t("The settings were not saved:", "As definições não ficaram:")
                );
                self.note(Tone::Error, sanitize_short(&text, 200));
                return;
            }
            self.spare_settings = false;
        }
        if let Err(error) = self.settings.save(file) {
            let text = format!(
                "{} {error}",
                self.t("Could not be kept:", "Não ficou guardado:")
            );
            self.note(Tone::Error, text);
        }
    }

    /// Keys while a line is being written for a page.
    fn type_in(&mut self, key: KeyEvent, control: bool) -> Action {
        let cancel = key.code == KeyCode::Esc || (control && key.code == KeyCode::Char('c'));
        if cancel {
            self.typing = None;
            return Action::Nothing;
        }
        let Some(typing) = &mut self.typing else {
            return Action::Nothing;
        };
        if key.code != KeyCode::Enter {
            typing.editor.key(key, 80);
            return Action::Nothing;
        }
        if key.modifiers.contains(KeyModifiers::ALT) || typing.editor.take_line_sign() {
            typing.editor.insert('\n');
            return Action::Nothing;
        }
        let text = typing.editor.text().trim().to_owned();
        if text.is_empty() {
            return Action::Nothing;
        }
        // While other work runs, the line stays to be sent later.
        if self.occupied() {
            let busy = self.t(
                "Busy: your line is kept.",
                "Ocupado: o que escreveste fica aqui.",
            );
            self.note(Tone::Warning, busy.to_owned());
            return Action::Nothing;
        }
        let Some(typing) = self.typing.take() else {
            return Action::Nothing;
        };
        let (what, job) = match typing.purpose {
            Purpose::Reject(id) => (
                "reject",
                Job::Reject {
                    id,
                    why: Some(text),
                },
            ),
            Purpose::Note(kind) => ("note", Job::Note { kind, text }),
            Purpose::Refuse(id) => (
                "reject decision",
                Job::Rule {
                    id,
                    approve: false,
                    why: Some(text),
                },
            ),
        };
        self.run(what.to_owned(), job)
    }

    fn arm(&mut self, what: Armed, hint: String) -> Action {
        self.armed = Some((what, Instant::now()));
        self.note(Tone::Error, hint);
        Action::Nothing
    }

    /// Esc: close the menu, then empty the box, then stop the work.
    fn escape(&mut self, armed: Option<Armed>) -> Action {
        if !self.session.menu().is_empty() {
            self.session.menu_closed = true;
        } else if self
            .busy
            .as_ref()
            .is_some_and(|b| !b.quiet && !b.stop.load(Ordering::SeqCst))
        {
            // Work comes first: what was typed meanwhile is kept.
            return self.stop();
        } else if !self.session.editor.is_empty() {
            if armed != Some(Armed::Empty) {
                let text = self.t("Esc again empties the box.", "Esc outra vez limpa a caixa.");
                return self.arm(Armed::Empty, text.to_owned());
            }
            self.session.discard();
        } else {
            self.session.scroll = 0;
        }
        Action::Nothing
    }

    /// Ctrl-C: stop the work, else empty the box, else leave when pressed twice.
    fn interrupt(&mut self, armed: Option<Armed>) -> Action {
        // Already waiting to leave: asked again, leave now.
        if self.leaving {
            return Action::Leave;
        }
        let running = self
            .busy
            .as_ref()
            .is_some_and(|b| b.stops && !b.stop.load(Ordering::SeqCst));
        if running {
            return self.stop();
        }
        if self.tab == Tab::Session && !self.session.editor.is_empty() {
            self.session.discard();
            return Action::Nothing;
        }
        if armed == Some(Armed::Leave) {
            return self.leave();
        }
        let text = self.t(
            "Press Ctrl-C again to leave.",
            "Ctrl-C outra vez para sair.",
        );
        self.arm(Armed::Leave, text.to_owned())
    }

    fn stop(&mut self) -> Action {
        let Some(busy) = &self.busy else {
            return Action::Nothing;
        };
        if busy.stops {
            if !busy.stop.swap(true, Ordering::SeqCst) {
                let text = self.t("Stopping…", "A parar…");
                self.session.say(Tone::Quiet, text);
                self.note(Tone::Warning, text.to_owned());
            }
        } else {
            let text = self.t(
                "This one cannot be stopped half way.",
                "Isto não se pode parar a meio.",
            );
            self.session.say(Tone::Quiet, text);
            self.note(Tone::Warning, text.to_owned());
        }
        Action::Nothing
    }

    /// Leaves at once when nothing would be left behind. Asked again while
    /// waiting, leaves anyway.
    fn leave(&mut self) -> Action {
        let waits = self.busy.as_ref().is_some_and(|b| !b.may_be_left) || self.pending();
        if !waits || self.leaving {
            return Action::Leave;
        }
        self.leaving = true;
        let text = self.t(
            "Leaving as soon as this finishes. Ctrl-C once more leaves at once.",
            "Saio assim que isto acabar. Ctrl-C mais uma vez sai já.",
        );
        self.session.say(Tone::Quiet, text);
        self.note(Tone::Warning, text.to_owned());
        if self.busy.as_ref().is_some_and(|b| b.stops) {
            return self.stop();
        }
        Action::Nothing
    }

    /// Moves what was said, so that what is asked about can be read before the
    /// answer. Says whether `key` is one that does this.
    fn read_back(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::PageUp | KeyCode::PageDown => {
                self.session.key(KeyEvent::new(key, KeyModifiers::NONE));
            }
            KeyCode::Home => self.session.scroll = usize::MAX,
            KeyCode::End => self.session.scroll = 0,
            _ => return false,
        }
        true
    }

    /// The question of the AI comes by itself, maybe while a line is being
    /// written. Keys pressed right then were meant for the line: they neither
    /// choose nor confirm, until there is a pause.
    fn still_typing(&mut self) -> bool {
        let brought = matches!(
            self.ask,
            Some(Ask {
                question: Question::Check(_),
                ..
            })
        );
        if !brought || self.unsettled.is_none_or(|at| at.elapsed() >= self.settle) {
            return false;
        }
        self.unsettled = Some(Instant::now());
        true
    }

    fn answer(&mut self, key: KeyCode, control: bool) -> Action {
        if self.tab == Tab::Session && self.read_back(key) {
            return Action::Nothing;
        }
        let no = key == KeyCode::Esc || (control && key == KeyCode::Char('c'));
        // A no is safe at any moment.
        if !no && self.still_typing() {
            return Action::Nothing;
        }
        match key {
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Tab => {
                if let Some(ask) = &mut self.ask {
                    ask.yes = !ask.yes;
                }
                return Action::Nothing;
            }
            KeyCode::Enter => {}
            _ if no => {}
            _ => return Action::Nothing,
        }
        let Some(ask) = self.ask.take() else {
            return Action::Nothing;
        };
        let yes = ask.yes && !no;
        match ask.question {
            Question::Install(name) => {
                if !yes {
                    let text = self.t("Nothing was downloaded.", "Não se descarregou nada.");
                    self.session.say(Tone::Quiet, text);
                    return Action::Nothing;
                }
                let text = self.t(
                    "Downloading. No project is read.",
                    "A descarregar. Nenhum projeto é lido.",
                );
                self.session.say(Tone::Quiet, text);
                self.note(Tone::Quiet, text.to_owned());
                self.run(format!("install {name}"), Job::Install(name))
            }
            Question::Close { id, .. } if yes => self.run("close".to_owned(), Job::Close(id)),
            Question::Close { .. } => Action::Nothing,
            Question::Forget { id, .. } if yes => {
                self.run("delete conversation".to_owned(), Job::Forget(id))
            }
            Question::Forget { .. } => {
                let text = self.t("Nothing was deleted.", "Não se apagou nada.");
                self.session.say(Tone::Quiet, text);
                Action::Nothing
            }
            Question::Send(question) => {
                if !yes {
                    let text = self.t(
                        "Nothing was sent. What you wrote is under the Up key.",
                        "Não se enviou nada. O que escreveste está na tecla para cima.",
                    );
                    self.session.say(Tone::Quiet, text);
                    return Action::Nothing;
                }
                self.consented.push(self.folder.clone());
                self.ask_ai(question)
            }
            Question::Check(reply) => {
                // The AI may have given up waiting.
                let _ = reply.send(yes);
                if yes {
                    let text = self.t(
                        "  running the check the AI asked for. Esc stops it.",
                        "  a correr a verificação que a IA pediu. Esc para.",
                    );
                    self.session.say(Tone::Quiet, text);
                }
                Action::Nothing
            }
        }
    }

    fn thinking(&self) -> String {
        self.t("the AI is thinking", "a IA está a pensar")
            .to_owned()
    }

    /// Puts a question to the AI, warning first what leaves the machine.
    fn question(&mut self, question: String) -> Action {
        if self.consented.contains(&self.folder) {
            return self.ask_ai(question);
        }
        self.warn_before_sending();
        self.ask = Some(Ask {
            question: Question::Send(question),
            yes: false,
        });
        Action::Nothing
    }

    fn ask_ai(&mut self, question: String) -> Action {
        // What the answer is to, should more be typed before it arrives.
        let last = self
            .session
            .log
            .iter()
            .rev()
            .find(|(t, _)| *t == Tone::Typed);
        let title = last.map(|(_, line)| line.clone()).unwrap_or_default();
        self.asked = Some((self.session.typed, title));
        self.read.clear();
        let what = self.thinking();
        self.run(what, Job::Ask(question))
    }

    /// Said before the first question about a folder is sent.
    fn warn_before_sending(&mut self) {
        let title = self.t(
            "Before the first question about this folder: this is what leaves the computer.",
            "Antes da primeira pergunta sobre esta pasta: isto é o que sai deste computador.",
        );
        self.session.say(Tone::Warning, title);
        let adapter = rustcry_agent::adapter(&self.ai_program());
        let (name, company) = (adapter.name, adapter.company);
        let mut to_whom = match self.settings.language {
            Lang::En => format!(
                "  To whom: {name}, the program installed here, which sends it to {company} with your account."
            ),
            Lang::Pt => format!(
                "  Para quem: o {name}, o programa instalado aqui, que o envia à {company} com a tua conta."
            ),
        };
        if adapter.subscription_unclear {
            to_whom.push_str(&match self.settings.language {
                Lang::En => format!(
                    "\n  With a subscription, running it from a program may not be allowed by the terms of {company}; an API key is."
                ),
                Lang::Pt => format!(
                    "\n  Com assinatura, corrê-lo a partir de um programa pode não ser permitido pelos termos da {company}; com chave de API é."
                ),
            });
        }
        self.session.say(Tone::Plain, &to_whom);
        let text = self.t(
            "  \
             What: your questions; names of files, languages and findings; and the parts of files the AI asks to read.\n  \
             Content of files goes only after a check for secrets has covered them. Secrets, e-mail addresses and other personal data that are recognised are replaced. A filter is not a proof.\n  \
             What is sent is also kept in the memory of this project, on this computer (rustcry forget deletes it).\n  \
             The AI only analyses: no tool it is given changes a file or runs a command.",
            "  \
             O quê: as tuas perguntas; nomes de ficheiros, linguagens e falhas; e as partes de ficheiros que a IA pedir para ler.\n  \
             O conteúdo dos ficheiros só sai depois de uma verificação de segredos os cobrir. Segredos, endereços de e-mail e outros dados pessoais reconhecidos são substituídos. Um filtro não é uma prova.\n  \
             O que sai fica também guardado na memória deste projeto, neste computador (rustcry forget apaga-o).\n  \
             A IA só analisa: nenhuma ferramenta que recebe altera ficheiros ou corre comandos.",
        );
        self.session.say(Tone::Plain, text);
        let program = self.ai_program();
        let account = format!(
            "  {} {}",
            self.t("Program and account:", "Programa e conta:"),
            sanitize_short(&program, 80)
        );
        self.session.say(Tone::Quiet, &account);
    }

    /// The program of the AI that will be run.
    pub(super) fn ai_program(&self) -> String {
        let chosen = &self.settings.ai_program;
        let variable = rustcry_agent::adapter(chosen).variable;
        std::env::var(variable)
            .ok()
            .filter(|named| !named.is_empty())
            .unwrap_or_else(|| chosen.clone())
    }

    /// Ends the conversation with the AI: the next question starts a new one.
    fn end_conversation(&mut self) {
        self.conversation += 1;
        (self.continuing, self.talking) = (None, None);
        if let Some(busy) = self.busy.as_mut().filter(|b| b.ai) {
            busy.dropped = true;
            busy.stop.store(true, Ordering::SeqCst);
        }
        self.session.live.clear();
        self.session.writing.clear();
        if matches!(self.queued, Some((_, Job::Ask(_)))) {
            self.queued = None;
        }
    }

    /// Whether what the AI does now is still shown.
    fn listening(&self) -> bool {
        self.busy.as_ref().is_some_and(|b| b.ai && !b.dropped)
    }

    fn ai_step(&mut self, step: &Step) {
        if !self.listening() {
            return;
        }
        match step {
            Step::AnswerLine { text } => {
                let text = self.numbered(text);
                self.session.live.push(text);
                self.session.writing.clear();
                return;
            }
            Step::AnswerDraft { text } => {
                self.session.writing = self.numbered(text);
                return;
            }
            _ => {}
        }
        if let Step::Checking(progress) = step {
            if let Some(busy) = &mut self.busy {
                busy.checked = true;
            }
            self.progress(progress.clone());
            if matches!(progress, Progress::Ended { .. }) {
                let what = self.thinking();
                if let Some(busy) = &mut self.busy {
                    busy.what = what;
                }
            }
            return;
        }
        if let Step::Suspected {
            file,
            line,
            title,
            severity,
        } = step
        {
            let name = file.rsplit('/').next().unwrap_or(file);
            let found = format!("{}  {name}:{line}", title.replace("  ", " "));
            self.session.say(Tone::Found(*severity), &found);
            return;
        }
        if let Step::Read { file, .. } = step {
            self.read.insert(file.clone());
            let many = self.read.len();
            let files = if many == 1 {
                self.t("file", "ficheiro")
            } else {
                self.t("files", "ficheiros")
            };
            let how = if self.session.detail {
                String::new()
            } else {
                self.t("   ctrl+o shows each step", "   ctrl+o mostra cada passo")
                    .to_owned()
            };
            let text = format!(
                "{}{many} {files}{how}",
                self.t("reading       ", "leitura       ")
            );
            self.session.keep(Tone::Reading, &text);
        }
        let number = |id: &str| self.numbers.of(id);
        let Some(words) = chat::step(step, self.lang(), &number) else {
            return;
        };
        if matches!(step, Step::CheckFailed { .. }) {
            self.session
                .say(Tone::Error, &format!("  {}", here(&words)));
            let text = self.t(
                "  /doctor says what this computer is missing; /install <name> installs a tool.",
                "  /doctor diz o que falta neste computador; /install <nome> instala uma ferramenta.",
            );
            self.session.say(Tone::Quiet, text);
            return;
        }
        // Small steps are kept out of the way; what was not done, or was
        // changed, or speaks for the AI is always shown.
        let small = match step {
            Step::Brief
            | Step::Modules
            | Step::Searched { .. }
            | Step::Read { .. }
            | Step::ReadFinding { .. }
            | Step::Assessed { .. }
            | Step::Running { .. } => true,
            Step::Refused { tool } => !matches!(*tool, Some("request_check" | "suspect")),
            _ => false,
        };
        let tone = if small { Tone::Detail } else { Tone::Quiet };
        self.session.say(tone, &words);
        // Its own words are marked as such wherever they are shown.
        if let Step::Noted { text } | Step::Drafted { text } = step {
            self.session.say(Tone::Ai, text);
        }
    }

    /// The AI asks for a check: the person is asked, starting at "no".
    fn approve(&mut self, why: &str, reply: mpsc::Sender<bool>) {
        let wanted = self.listening()
            && !self.leaving
            && self
                .busy
                .as_ref()
                .is_some_and(|b| !b.stop.load(Ordering::SeqCst));
        if !wanted {
            let _ = reply.send(false);
            return;
        }
        let text = self.t(
            "The AI asks to run the security tools over this project, on a copy, in closed rooms. Its reason, not verified:",
            "A IA pede para correr as ferramentas de segurança sobre este projeto, numa cópia, em salas fechadas. A razão dela, por confirmar:",
        );
        self.session.say(Tone::Warning, text);
        self.session.say(Tone::Ai, why);
        // Asked where it can be answered and read. What was being written stays.
        self.go(Tab::Session);
        self.overlay = None;
        self.ask = Some(Ask {
            question: Question::Check(reply),
            yes: false,
        });
        self.unsettled = Some(Instant::now());
        self.session.scroll = 0;
    }

    /// The end of a question to the AI.
    fn answered(&mut self, busy: &Busy, outcome: Outcome) {
        if matches!(
            self.ask,
            Some(Ask {
                question: Question::Check(_),
                ..
            })
        ) {
            self.ask = None;
        }
        // What was shown while it was written gives way to the answer.
        self.session.live.clear();
        self.session.writing.clear();
        // It may have kept a note, or had the project checked.
        self.data.notebook = None;
        if busy.checked {
            // What is being read may be from before the check.
            if let Some(read) = &mut self.aside {
                read.stale = true;
            }
            (self.data.report, self.data.unchecked) = (None, false);
            (self.data.map, self.data.tools) = (None, None);
            (self.data.detail, self.data.impact) = (None, None);
            self.failed.clear();
        }
        if busy.dropped {
            return;
        }
        if outcome.taken_up {
            self.continuing = None;
        }
        self.talking = outcome.talking;
        if let Some(report) = &outcome.report {
            self.number_all(report);
        }
        if let Some(answer) = outcome.answer {
            let answer = self.numbered(&answer);
            if let Some((typed, title)) = self.asked.take()
                && typed != self.session.typed
            {
                let again = format!("{} {title}", self.t("answer to:", "resposta a:"));
                self.session.say(Tone::Typed, &again);
            }
            let before = self.session.log.len();
            let who = self.t("AI", "IA");
            self.session.say(Tone::Answer, who);
            self.session.say(Tone::Ai, &answer);
            // A long answer is read from its first line.
            self.session.reply = Some(self.session.log.len().saturating_sub(before));
            if self.tab != Tab::Session {
                let text = self.t(
                    "The AI answered. The answer is in the Session tab.",
                    "A IA respondeu. A resposta está na aba Conversa.",
                );
                self.note(Tone::Good, text.to_owned());
            }
        }
        if outcome.stopped {
            let text = self.t("Stopped. There is no answer.", "Parado. Não há resposta.");
            self.session.say(Tone::Quiet, text);
        }
        if let Some(error) = outcome.error {
            self.session.say(Tone::Error, &error);
            self.note(Tone::Error, sanitize_short(&error, 160));
        }
    }

    fn enter(&mut self) -> Action {
        let line = self.session.editor.text().trim().to_owned();
        if line.is_empty() {
            self.session.scroll = 0;
            return Action::Nothing;
        }
        let command = match command::parse(&line, self.lang()) {
            Ok(command) => command,
            Err(message) => {
                self.session.submit(&line);
                self.session.say(Tone::Error, &message);
                return Action::Nothing;
            }
        };
        // An investigation is a question made for its focus, asked like any.
        let command = match command {
            Command::Audit(Some(named)) => match rustcry_agent::Focus::from_name(&named) {
                Some(focus) => Command::Ask(focus.question(self.lang() == Lang::En)),
                None => {
                    self.session.submit(&line);
                    let text = self.t(
                        "No such focus: /audit lists them.",
                        "Não há esse foco: /audit mostra quais há.",
                    );
                    self.session.say(Tone::Error, text);
                    return Action::Nothing;
                }
            },
            other => other,
        };
        let needs_engine = !matches!(
            command,
            Command::Help
                | Command::Clear
                | Command::Quit
                | Command::Settings
                | Command::Findings
                | Command::Map
                | Command::Tools
        );
        if needs_engine && self.occupied() {
            // The line stays in the box, to be sent when this is over.
            let text = self.t(
                "Busy: your line is kept.",
                "Ocupado: o que escreveste fica aqui.",
            );
            self.note(Tone::Warning, text.to_owned());
            // So that the menu does not take the next Esc.
            self.session.menu_closed = true;
            return Action::Nothing;
        }
        self.session.submit(&line);
        // An investigation is headed by what it looks at.
        if let Some(named) = line.strip_prefix("/audit ")
            && let Some(focus) = rustcry_agent::Focus::from_name(named.trim())
        {
            let (en, pt) = focus.title();
            let head = format!("{}   {line}", self.t(en, pt));
            let last = self.session.log.len().saturating_sub(1);
            self.session.replace(last, Tone::Typed, &head);
        }
        match command {
            Command::Help => self.overlay = Some(Overlay::Help { scroll: 0 }),
            Command::Settings => self.overlay = Some(Overlay::Settings { picked: 0 }),
            Command::Clear => {
                self.session.clear();
                self.end_conversation();
            }
            Command::Audit(None) => {
                let lang = self.lang();
                let mut text = self
                    .t(
                        "Pick what the AI investigates, as in /audit 2:",
                        "Escolhe o que a IA investiga, por exemplo /audit 2:",
                    )
                    .to_owned();
                for (n, focus) in rustcry_agent::FOCUSES.iter().enumerate() {
                    let (en, pt) = focus.title();
                    text.push_str(&format!(
                        "\n  {}  {:<9}{}",
                        n + 1,
                        focus.name(),
                        lang.pick(en, pt)
                    ));
                }
                self.session.say(Tone::Quiet, &text);
            }
            Command::Ask(question) => return self.question(question),
            Command::Quit => return self.leave(),
            Command::Folder(path) => self.change_folder(&path),
            Command::Findings => {
                self.go(Tab::Findings);
                self.findings.close();
            }
            Command::Map => self.go(Tab::Map),
            Command::Tools => self.go(Tab::Tools),
            Command::Talks => return self.run("talks".to_owned(), Job::Talks),
            Command::Why(which) => match self.id_of(&which) {
                Ok(id) => {
                    self.go(Tab::Findings);
                    self.findings.show(id);
                }
                Err(message) => self.session.say(Tone::Error, &message),
            },
            other => match self.job(other) {
                Ok(job) => {
                    let what = line.lines().next().unwrap_or_default();
                    return self.run(what.trim_start_matches('/').to_owned(), job);
                }
                Err(message) => self.session.say(Tone::Error, &message),
            },
        }
        Action::Nothing
    }

    fn job(&self, command: Command) -> Result<Job, String> {
        let note = |kind, text| Job::Note { kind, text };
        Ok(match command {
            Command::Open => Job::Open,
            Command::Check(only) => Job::Check(only),
            Command::Report => Job::Report,
            Command::Reject { which, why } => Job::Reject {
                id: self.id_of(&which)?,
                why: Some(why),
            },
            Command::Reopen(which) => Job::Reject {
                id: self.id_of(&which)?,
                why: None,
            },
            Command::Goal(text) => note(Kind::Goal, text),
            Command::Note(text) => note(Kind::Note, text),
            Command::Todo(text) => note(Kind::Todo, text),
            Command::Profile(asked) => Job::Profile(asked),
            Command::Export(file) => Job::Export(file),
            Command::Status => Job::Status,
            Command::Install(name) => Job::Offer(name),
            Command::Doctor => Job::Doctor,
            Command::Continue(which) => Job::Continue(which),
            Command::Forget(which) => Job::OfferForget(which),
            _ => return Err("That needs no work.".to_owned()),
        })
    }

    /// A short number names a finding listed here; anything else is an id,
    /// which has ten characters.
    fn id_of(&self, which: &str) -> Result<String, String> {
        if which.len() >= 10 || !which.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(which.to_owned());
        }
        which
            .parse::<usize>()
            .ok()
            .and_then(|n| self.numbers.id(n))
            .map(str::to_owned)
            .ok_or_else(|| {
                if self.data.report.is_some() {
                    format!(
                        "{} {which}. {}",
                        self.t("No finding has the number", "Nenhuma falha tem o número"),
                        self.t("/findings shows them.", "/findings mostra-as.")
                    )
                } else if self.data.unchecked {
                    self.t(
                        "Nothing was checked in this folder yet. /check looks for flaws.",
                        "Ainda nada foi verificado nesta pasta. /check procura falhas.",
                    )
                    .to_owned()
                } else {
                    self.t(
                        "Still reading what was found here. Try again in a moment.",
                        "Ainda a ler o que já se encontrou aqui. Tenta outra vez já a seguir.",
                    )
                    .to_owned()
                }
            })
    }

    fn change_folder(&mut self, path: &str) {
        let path = path.trim_matches(['"', '\'']);
        let home = || std::env::var_os("HOME").map(PathBuf::from);
        let asked = match (path.strip_prefix("~/"), path) {
            (_, "~") => home(),
            (Some(rest), _) => home().map(|home| home.join(rest)),
            (None, _) => None,
        }
        .unwrap_or_else(|| self.folder.join(path));
        match asked.canonicalize() {
            Ok(folder) if folder.is_dir() => {
                self.folder = folder;
                self.data = Data::default();
                self.numbers = Numbers::default();
                self.findings = FindingsPage::default();
                self.map = MapPage::default();
                self.tools = ToolsPage::default();
                self.notebook = NotebookPage::default();
                self.failed.clear();
                self.failed_detail = None;
                self.end_conversation();
                for busy in [&mut self.busy, &mut self.aside].into_iter().flatten() {
                    busy.stale = true;
                }
                let now = format!(
                    "{} {}. {}",
                    self.t("Now on", "Agora em"),
                    self.folder.display(),
                    self.t("/open reads it.", "/open lê a pasta.")
                );
                self.session.say(Tone::Plain, &now);
            }
            _ => {
                let text = format!(
                    "{} {path}.",
                    self.t("There is no folder at", "Não há pasta em")
                );
                self.session.say(Tone::Error, &text);
            }
        }
    }

    pub fn receive(&mut self, message: Message) {
        match message {
            Message::Progress(step) => self.progress(step),
            Message::Ai(step) => self.ai_step(&step),
            Message::Approve { why, reply } => self.approve(&why, reply),
            Message::Forgot => {
                if self.listening() {
                    let text = self.t(
                        "  the AI starts again: it does not remember what was said before.",
                        "  a IA começa de novo: não se lembra do que foi dito antes.",
                    );
                    self.session.say(Tone::Quiet, text);
                }
            }
            Message::Done(outcome) => self.done(*outcome),
            Message::Read(outcome) => {
                let main = self.busy.take();
                self.busy = self.aside.take();
                self.done(*outcome);
                self.busy = main;
            }
        }
    }

    /// One line for each tool, changed in place when it ends.
    fn progress(&mut self, step: Progress) {
        let bullet = if self.settings.ascii { "*" } else { "●" };
        // While the AI works, the tools of a turn share one line.
        let shared = self.listening();
        match step {
            Progress::Reading if shared => {}
            Progress::Started { module, number, of } if shared => {
                if let Some(busy) = &mut self.busy {
                    busy.what = format!("check: {module} ({number}/{of})");
                }
            }
            Progress::Ended { module, status } if shared => {
                let mark = match (status, self.settings.ascii) {
                    (RunStatus::Complete, false) => "✓",
                    (RunStatus::Complete, true) => "+",
                    (RunStatus::Partial, _) => "~",
                    (RunStatus::Failed, false) => "✗",
                    (RunStatus::Failed, true) => "x",
                };
                let label = self.t("tools      ", "ferramentas");
                let mut words: Vec<String> = match self.session.of_turn(Tone::Tools) {
                    Some(at) => self.session.log.get(at).map_or_else(Vec::new, |(_, line)| {
                        line.split("   ").map(str::to_owned).collect()
                    }),
                    None => vec![label.to_owned()],
                };
                let new = format!("{module} {mark}");
                let named = format!("{module} ");
                match words.iter_mut().skip(1).find(|w| w.starts_with(&named)) {
                    Some(word) => *word = new,
                    None => words.push(new),
                }
                self.session.keep(Tone::Tools, &words.join("   "));
            }
            Progress::Reading => {
                let text = self.t("  reading the folder…", "  a ler a pasta…");
                self.session.say(Tone::Quiet, text);
            }
            Progress::Started { module, number, of } => {
                let text = format!("{bullet} {module} ({number} {} {of})…", self.t("of", "de"));
                self.session.say(Tone::Quiet, &text);
                if let Some(busy) = &mut self.busy {
                    busy.what = format!("check: {module} ({number}/{of})");
                }
            }
            Progress::Ended { module, status } => {
                let (tone, mark, how) = match status {
                    RunStatus::Complete => (Tone::Good, '✓', self.t("done", "feito")),
                    RunStatus::Partial => (
                        Tone::Warning,
                        '~',
                        self.t("done, not covering everything", "feito, sem cobrir tudo"),
                    ),
                    RunStatus::Failed => (Tone::Error, '✗', self.t("no result", "sem resultado")),
                };
                let mark = if self.settings.ascii {
                    match status {
                        RunStatus::Complete => '+',
                        RunStatus::Partial => '~',
                        RunStatus::Failed => 'x',
                    }
                } else {
                    mark
                };
                let text = format!("{mark} {module}: {how}");
                let started = format!("{bullet} {module} (");
                match self
                    .session
                    .log
                    .iter()
                    .rposition(|(_, line)| line.starts_with(&started))
                {
                    Some(at) => self.session.replace(at, tone, &text),
                    None => self.session.say(tone, &text),
                }
            }
        }
    }

    /// Numbers the findings not seen before, in the order they are listed.
    fn number_all(&mut self, report: &rustcry_engine::Report) {
        for f in super::pages::findings::visible(report, Default::default()) {
            self.numbers.add(&f.id);
        }
    }

    /// The long form names findings by id; here they have numbers too.
    fn numbered(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('[') {
            let (head, tail) = rest.split_at(at);
            out.push_str(head);
            let number = tail
                .get(1..)
                .and_then(|t| t.split_once(']'))
                .map(|(id, after)| (self.numbers.of(id), after));
            match number {
                Some((number, after)) if number > 0 => {
                    out.push_str(&format!("[{} {number}]", self.t("number", "número")));
                    rest = after;
                }
                _ => {
                    out.push('[');
                    rest = tail.get(1..).unwrap_or_default();
                }
            }
        }
        out.push_str(rest);
        out
    }

    fn done(&mut self, outcome: Outcome) {
        let ended = self.busy.take();
        if ended.as_ref().is_some_and(|b| b.stale) {
            // It was about the folder left behind.
            return;
        }
        let quiet = ended.as_ref().is_some_and(|b| b.quiet);
        // A warning about the job that ended no longer applies.
        if self.armed.is_none() {
            self.flash = None;
        }
        if let Some(busy) = ended.as_ref().filter(|b| b.ai) {
            self.answered(busy, outcome);
            return;
        }
        let before = self.session.log.len();

        if outcome.checked.is_some() {
            // A check changes what every page shows.
            (self.data.map, self.data.notebook, self.data.tools) = (None, None, None);
            (self.data.detail, self.data.impact) = (None, None);
        }
        // A check that stops or fails part way has kept what finished.
        let cut_short = outcome.checked.is_none()
            && outcome.error.is_some()
            && ended.as_ref().is_some_and(|b| b.what.starts_with("check"));
        if cut_short {
            (self.data.report, self.data.unchecked) = (None, false);
            (self.data.map, self.data.notebook, self.data.tools) = (None, None, None);
            (self.data.detail, self.data.impact) = (None, None);
        }
        if let Some(report) = outcome.report {
            // The lines of code shown may be from before the files changed.
            self.data.detail = None;
            self.number_all(&report);
            self.data.report = Some(report);
            self.data.unchecked = false;
        }
        if outcome.nothing {
            self.data.report = None;
            self.data.unchecked = true;
        }
        if let Some(map) = outcome.map {
            self.data.map = Some(map);
        }
        if let Some(tools) = outcome.tools {
            self.data.tools = Some(tools);
        }
        if let Some(notebook) = outcome.notebook {
            self.data.notebook = Some(notebook);
        }
        if let Some(detail) = outcome.detail {
            self.data.detail = Some(detail);
        }
        if let Some(impact) = outcome.impact {
            self.data.impact = Some(impact);
        }
        if !outcome.text.is_empty() {
            let text = self.numbered(&here(&outcome.text));
            self.session.say(Tone::Plain, &text);
            // Away from the session, the first line is said where the person is.
            if self.tab != Tab::Session {
                let first = text.lines().next().unwrap_or_default();
                self.note(Tone::Good, sanitize_short(first, 120));
            }
        }
        if let Some(checked) = &outcome.checked {
            self.number_all(checked);
            let text = listing::summary(checked, &|id| self.numbers.of(id), self.lang());
            self.session.say(Tone::Plain, &here(&text));
            if self.tab != Tab::Session {
                let text = self.t(
                    "The check finished. The summary is in the Session tab.",
                    "A verificação acabou. O resumo está na aba Conversa.",
                );
                self.note(Tone::Good, text.to_owned());
            }
        }
        if let Some(error) = &outcome.error {
            let text = here(&match self.lang() {
                Lang::Pt => super::words::reason(error),
                Lang::En => error.clone(),
            });
            self.session.say(Tone::Error, &text);
            self.note(Tone::Error, sanitize_short(&text, 160));
            match ended.as_ref().and_then(|b| b.wanted) {
                Some(Wanted::Detail) => self.failed_detail = self.findings.open.clone(),
                Some(wanted) => self.failed.push(wanted),
                None => {}
            }
            // What the person typed could not be kept: it is not left unsaid.
            if self.leaving && ended.as_ref().is_some_and(|b| b.writes) {
                self.leaving = false;
            }
            // Kept for the page that has nothing else to show.
            if quiet {
                self.data.error = Some(sanitize_short(&text, 300));
            }
        }
        // What the work may have changed is read again when it is next shown.
        if !quiet && let Some(what) = ended.as_ref().map(|b| b.what.as_str()) {
            let word = what.split_whitespace().next().unwrap_or_default();
            match word {
                "note" | "goal" | "todo" | "close" | "approve" => self.data.notebook = None,
                "reject" | "reopen" => self.data.notebook = None,
                "install" => self.data.tools = None,
                "index" => (self.data.map, self.data.impact) = (None, None),
                "open" => (self.data.map, self.data.notebook) = (None, None),
                _ => {}
            }
        }
        let added = self.session.log.len() - before;
        self.session.reply = (added > 0 && !quiet).then_some(added);
        if let Some(talk) = outcome.go_on {
            // The AI of now is done with: a new one takes the stored one up.
            self.end_conversation();
            self.continuing = Some(talk.id);
        }
        if let Some(id) = &outcome.forgotten
            && (self.talking.as_ref() == Some(id) || self.continuing.as_ref() == Some(id))
        {
            self.end_conversation();
            let text = self.t(
                "It was the one open: the next question starts a new conversation.",
                "Era a que estava aberta: a próxima pergunta começa uma conversa nova.",
            );
            self.session.say(Tone::Quiet, text);
        }
        if let Some(talk) = outcome.offer_forget {
            if self.typing.is_some() {
                let text = self.t(
                    "Finish writing, then ask /talks delete again.",
                    "Acaba de escrever e pede /talks delete outra vez.",
                );
                self.note(Tone::Warning, text.to_owned());
                return;
            }
            self.ask_here(Question::Forget {
                id: talk.id,
                number: talk.number,
                first: talk.question.unwrap_or_default(),
            });
        }
        if let Some(name) = outcome.offer {
            // What is being written is not thrown away for a question.
            if self.typing.is_some() {
                let text = self.t(
                    "Ready to install. Finish writing, then ask /install again.",
                    "Pronto a instalar. Acaba de escrever e pede /install outra vez.",
                );
                self.note(Tone::Warning, text.to_owned());
                return;
            }
            self.ask_here(Question::Install(name));
        }
    }

    /// The question is asked where it can be answered and read.
    fn ask_here(&mut self, question: Question) {
        self.go(Tab::Session);
        self.overlay = None;
        self.ask = Some(Ask {
            question,
            yes: false,
        });
        self.session.scroll = 0;
    }
}
