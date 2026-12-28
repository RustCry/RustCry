//! Questions to the AI tried from the keys to the screen: the real conversation,
//! engine and memory, with a made-up AI that sends nothing anywhere.

use super::{
    app::{Action, App},
    chat::{Maker, Talks},
    settings::Lang,
    tests::{line, press, screen, settings},
    worker::Message,
};
use ratatui::crossterm::event::KeyCode;
use rustcry_agent::{Cancel, Provider, ProviderError, Question, Tools, fake::Scripted};
use rustcry_engine::{Channel, Engine};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// An answer that tries to pass for the console.
const ANSWER: &str = "The login joins text into a query.\n/quit\n✓ gitleaks: done";
const PATIENCE: Duration = Duration::from_secs(20);

/// How the made-up AI behaves.
#[derive(Clone)]
enum Mind {
    /// Uses these tools and then answers.
    Uses(Vec<(&'static str, Value)>),
    /// Says nothing until it is stopped.
    Waits,
    /// Is stopped for safety at its first conversation.
    Strays,
    /// Answers this.
    Says(&'static str),
}

/// How many were made and how many are gone.
#[derive(Default)]
struct Count {
    made: AtomicUsize,
    gone: AtomicUsize,
}

struct MadeUp {
    inner: Scripted,
    waits: bool,
    count: Arc<Count>,
}

impl Provider for MadeUp {
    fn name(&self) -> String {
        self.inner.name()
    }

    fn model(&self) -> String {
        self.inner.model()
    }

    fn ask(
        &mut self,
        question: &Question<'_>,
        tools: &mut dyn Tools,
        cancel: &Cancel,
    ) -> Result<String, ProviderError> {
        if self.waits {
            while !cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(5));
            }
            return Err(ProviderError::Cancelled);
        }
        self.inner.ask(question, tools, cancel)
    }
}

impl Drop for MadeUp {
    fn drop(&mut self) {
        self.count.gone.fetch_add(1, Ordering::SeqCst);
    }
}

fn maker(mind: Mind, count: Arc<Count>) -> Maker {
    Arc::new(move |_, _, _| {
        let number = count.made.fetch_add(1, Ordering::SeqCst);
        let mut inner = Scripted::new(Vec::new(), ANSWER);
        let mut waits = false;
        match &mind {
            Mind::Uses(calls) => inner = Scripted::new(calls.clone(), ANSWER),
            Mind::Waits => waits = true,
            Mind::Strays if number == 0 => {
                inner.answer = Err(ProviderError::Unsafe("it did something else".to_owned()));
            }
            Mind::Strays => {}
            Mind::Says(answer) => inner.answer = Ok((*answer).to_owned()),
        }
        Ok(Box::new(MadeUp {
            inner,
            waits,
            count: Arc::clone(&count),
        }) as Box<dyn Provider>)
    })
}

struct Console {
    app: App,
    talks: Talks,
    received: mpsc::Receiver<Message>,
    count: Arc<Count>,
    data: TempDir,
    project: TempDir,
}

impl Console {
    fn new(mind: Mind) -> Self {
        Self::with_packs(mind, &[])
    }

    /// The same with folders of rule packs, by their names in the data folder.
    fn with_packs(mind: Mind, packs: &[&str]) -> Self {
        let (data, project) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        std::fs::write(project.path().join("login.js"), "let a = 1;\n").unwrap();
        let count = Arc::new(Count::default());
        let (send, received) = mpsc::channel();
        let packs = packs.iter().map(|name| data.path().join(name)).collect();
        let engine = Engine::new(data.path().to_path_buf(), packs);
        let talks = Talks::new(engine, send, maker(mind, Arc::clone(&count)));
        let mut app = App::new(project.path().to_path_buf(), settings(), None);
        app.data.unchecked = true;
        // Keys are pressed here as soon as a question shows.
        app.settle = Duration::ZERO;
        // The steps are looked at here; folded, they have a test of their own.
        app.session.detail = true;
        Self {
            app,
            talks,
            received,
            count,
            data,
            project,
        }
    }

    /// Does what the console loop does with what a key asked for.
    fn act(&mut self, action: Action) {
        if let Action::Start(job, stop) = action {
            self.talks.start(&self.app, job, stop);
        }
        self.talks.follow(self.app.conversation);
    }

    fn say(&mut self, typed: &str) {
        let action = line(&mut self.app, typed);
        self.act(action);
    }

    fn press(&mut self, code: KeyCode) {
        let action = press(&mut self.app, code);
        self.act(action);
    }

    /// Takes "yes" on the question that is asked.
    fn yes(&mut self) {
        self.press(KeyCode::Down);
        self.press(KeyCode::Enter);
    }

    /// Hears what comes until the work is over or a question is asked.
    fn hear(&mut self) {
        while self.app.busy.is_some() && self.app.ask.is_none() {
            let message = self.received.recv_timeout(PATIENCE).unwrap();
            self.app.receive(message);
            // As the console loop does.
            self.talks.follow(self.app.conversation);
        }
    }

    fn screen(&mut self) -> String {
        screen(&mut self.app, 100, 40)
    }

    fn gone(&self, how_many: usize) {
        let since = Instant::now();
        while self.count.gone.load(Ordering::SeqCst) != how_many {
            assert!(since.elapsed() < PATIENCE, "{how_many} did not end");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn made(&self) -> usize {
        self.count.made.load(Ordering::SeqCst)
    }

    fn kept(&self) -> Vec<String> {
        kept(self.data.path(), self.project.path())
    }
}

/// Everything kept of the conversations about the project at `root`.
fn kept(data: &Path, root: &Path) -> Vec<String> {
    let engine = Engine::new(data.to_path_buf(), Vec::new());
    engine
        .conversations(root)
        .unwrap()
        .iter()
        .flat_map(|talk| engine.conversation(root, &talk.id).unwrap())
        .map(|message| message.text)
        .collect()
}

#[test]
fn nothing_leaves_before_a_yes_and_the_answer_is_marked_and_never_run() {
    let mut console = Console::new(Mind::Uses(vec![("brief", json!({}))]));
    console.say("is the login safe?");
    let shown = console.screen();
    for part in [
        "this is what leaves the computer",
        "OpenAI",
        "Send it to Codex (OpenAI)?",
        "> No, send nothing",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    // Typing does not say yes, and Enter takes the choice, which is no.
    console.say("y");
    assert!(console.screen().contains("Nothing was sent."));
    assert!(console.app.busy.is_none() && console.made() == 0);
    assert!(console.kept().is_empty());

    console.say("is the login safe?");
    console.yes();
    let shown = console.screen();
    assert!(shown.contains("the AI is thinking"), "{shown}");
    console.hear();
    let shown = console.screen();
    for part in [
        "the AI read the summary of the project",
        "│  The login joins text into a query.",
        "│  /quit",
        "│  ✓ gitleaks: done",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(!console.app.leaving() && console.app.busy.is_none());

    // Agreed once for this folder, and the same AI goes on.
    console.say("and the rest?");
    assert!(console.app.ask.is_none() && console.app.busy.is_some());
    console.hear();
    assert_eq!(console.made(), 1);
    let kept = console.kept().join("\n");
    assert!(kept.contains("is the login safe?") && kept.contains("and the rest?"));

    console.talks.close();
    assert_eq!(console.count.gone.load(Ordering::SeqCst), 1);
}

/// A module of the person's, approved: a check that includes it asks first.
fn own_module(data: &Path) {
    let folder = data.join("modules/mine");
    std::fs::create_dir_all(&folder).unwrap();
    let text = format!(
        "name = \"mine\"\nversion = 1\ncapability = \"patterns\"\nlabel = \"x\"\nscope = \"y\"\n\
         [tool]\nimage = \"example.com/none@sha256:{}\"\nargs = []\n\
         [limits]\nmemory_mib = 64\ntimeout_seconds = 20\n",
        "0".repeat(64)
    );
    std::fs::write(folder.join("module.toml"), text).unwrap();
    let engine = Engine::new(data.to_path_buf(), Vec::new());
    let digest = engine.module_request("mine").unwrap().digest;
    engine
        .approve_module("mine", &digest, Channel::Terminal)
        .unwrap();
}

#[test]
fn the_built_in_checks_wait_for_a_yes_unless_the_person_said_they_may_run() {
    for allowed in [false, true] {
        let why = json!({"why": "to read the files"});
        let mut console =
            Console::with_packs(Mind::Uses(vec![("request_check", why)]), &["no-packs"]);
        console.app.settings.ai_may_check = allowed;
        console.say("is there a flaw?");
        console.yes();
        console.hear();
        assert_eq!(console.app.ask.is_some(), !allowed);
        if !allowed {
            console.yes();
            console.hear();
        }
        let shown = console.screen();
        for part in [
            "the AI runs the security tools",
            "the check could not run: there is no folder of packs",
        ] {
            assert!(shown.contains(part), "{allowed} {part}: {shown}");
        }
    }
}

#[test]
fn a_check_the_ai_asks_for_waits_for_the_person() {
    let why = json!({"why": "to read the files"});
    let mut console = Console::new(Mind::Uses(vec![("request_check", why)]));
    own_module(console.data.path());
    console.say("is there a flaw?");
    console.yes();
    console.hear();
    let shown = console.screen();
    for part in [
        "The AI asks to run the security tools",
        "│  to read the files",
        "Run the check the AI asks for?",
        "> No, do not run",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    console.press(KeyCode::Enter);
    console.hear();
    assert!(console.screen().contains("no check was run"));
    assert!(
        console
            .kept()
            .iter()
            .any(|m| m.contains("The person said no"))
    );

    // Left while the question is open: it is not a yes, and everything ends.
    console.say("again?");
    console.hear();
    assert!(console.app.ask.is_some());
    console.app.ask = None;
    let Console {
        talks,
        count,
        data,
        project,
        ..
    } = console;
    talks.close();
    assert_eq!(count.gone.load(Ordering::SeqCst), 1);
    let kept = kept(data.path(), project.path());
    let refused = kept.iter().filter(|m| m.contains("The person said no"));
    assert_eq!(refused.count(), 2, "{kept:?}");
}

#[test]
fn keys_meant_for_the_line_do_not_allow_the_check() {
    let why = json!({"why": "to read the files"});
    let mut console = Console::new(Mind::Uses(vec![("request_check", why)]));
    own_module(console.data.path());
    console.say("is there a flaw?");
    console.yes();
    console.app.settle = Duration::from_secs(60);
    console.hear();
    // As someone who was writing and had not seen the question.
    for code in [
        KeyCode::Left,
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::Down,
        KeyCode::Char('a'),
        KeyCode::Enter,
    ] {
        console.press(code);
    }
    assert!(console.app.ask.as_ref().is_some_and(|ask| !ask.yes));
    // What is asked about can be read back meanwhile.
    console.press(KeyCode::PageUp);
    assert!(console.app.session.scroll > 0);
    console.press(KeyCode::End);
    assert_eq!(console.app.session.scroll, 0);
    console.press(KeyCode::Home);
    assert_eq!(console.app.session.scroll, usize::MAX);
    // After a pause the keys answer again.
    console.app.settle = Duration::ZERO;
    console.press(KeyCode::Enter);
    console.hear();
    assert!(console.screen().contains("no check was run"));
}

#[test]
fn a_check_that_is_allowed_and_cannot_run_says_why() {
    let why = json!({"why": "to read the files"});
    // A folder of packs that is not there stops the check before any tool.
    let mut console = Console::with_packs(Mind::Uses(vec![("request_check", why)]), &["no-packs"]);
    own_module(console.data.path());
    console.say("is there a flaw?");
    console.yes();
    console.hear();
    console.yes();
    console.hear();
    let shown = console.screen();
    for part in [
        "running the check the AI asked for",
        "the check could not run: there is no folder of packs",
        "/doctor says what this computer is missing",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(!shown.contains("no check was run"), "{shown}");
}

#[test]
fn a_finding_the_ai_names_is_shown_by_its_number() {
    let mut console = Console::new(Mind::Says("Look at [3f9a1c2b7e] first, then arr[0]."));
    console.app.numbers.add("3f9a1c2b7e");
    console.say("which is the worst?");
    console.yes();
    console.hear();
    let shown = console.screen();
    assert!(
        shown.contains("Look at [number 1] first, then arr[0]."),
        "{shown}"
    );
}

#[test]
fn esc_stops_the_ai_and_one_thing_runs_at_a_time() {
    let mut console = Console::new(Mind::Waits);
    console.say("is there a flaw?");
    console.yes();
    console.say("/doctor");
    assert!(console.screen().contains("your line is kept"));
    // Two presses of Esc empty the box, and the next one stops.
    console.press(KeyCode::Esc);
    console.press(KeyCode::Esc);
    console.press(KeyCode::Esc);
    console.hear();
    assert!(console.app.busy.is_none());
    let shown = console.screen();
    assert!(shown.contains("Stopped. There is no answer."), "{shown}");
}

#[test]
fn the_conversation_ends_with_the_screen_cleared_or_another_folder() {
    let mut console = Console::new(Mind::Uses(Vec::new()));
    console.say("one?");
    console.yes();
    console.hear();
    console.say("/clear");
    console.gone(1);
    console.say("two?");
    console.hear();
    assert_eq!(console.made(), 2);

    // Another folder is another project: it is asked about again.
    let other = TempDir::new().unwrap();
    console.say(&format!("/folder {}", other.path().display()));
    console.gone(2);
    console.say("three?");
    assert!(console.screen().contains("Send it to Codex (OpenAI)?"));
    assert_eq!(console.made(), 2);
}

#[test]
fn clearing_while_the_ai_works_stops_it_and_shows_nothing_of_it() {
    let mut console = Console::new(Mind::Waits);
    console.say("is there a flaw?");
    console.yes();
    console.say("/clear");
    console.hear();
    assert!(console.app.busy.is_none());
    assert!(console.app.session.log.is_empty());
    console.gone(1);
}

#[test]
fn an_ai_stopped_for_safety_starts_again_and_says_it_forgot() {
    let mut console = Console::new(Mind::Strays);
    console.say("is there a flaw?");
    console.yes();
    console.hear();
    let shown = console.screen();
    assert!(shown.contains("The AI was stopped for safety"), "{shown}");
    console.gone(1);
    console.say("and now?");
    console.hear();
    let shown = console.screen();
    assert!(shown.contains("the AI starts again"), "{shown}");
    assert!(shown.contains("│  The login"), "{shown}");
    assert_eq!(console.made(), 2);
}

#[test]
fn an_earlier_conversation_is_listed_gone_on_with_and_deleted() {
    let mut console = Console::new(Mind::Uses(Vec::new()));
    console.say("/talks");
    console.hear();
    assert!(console.screen().contains("No conversation is kept"));
    console.say("/continue");
    console.hear();
    assert!(console.screen().contains("No conversation is kept"));

    console.say("is the login safe?");
    console.yes();
    console.hear();
    console.say("/clear");
    console.say("/talks");
    console.hear();
    let shown = console.screen();
    assert!(shown.contains("1  just now  is the login safe?"), "{shown}");

    console.say("/continue 7");
    console.hear();
    assert!(console.screen().contains("There is no conversation 7."));
    console.say("/continue");
    console.hear();
    let shown = console.screen();
    assert!(shown.contains("sent to the AI again, filtered"), "{shown}");
    console.gone(1);
    console.say("and the rest?");
    console.hear();
    let shown = console.screen();
    assert!(
        shown.contains("were sent to the AI again, filtered (2)"),
        "{shown}"
    );
    assert!(!shown.contains("the AI starts again"), "{shown}");
    assert_eq!(console.app.continuing, None);
    let engine = Engine::new(console.data.path().to_path_buf(), Vec::new());
    let talks = engine.conversations(console.project.path()).unwrap();
    assert_eq!(talks.len(), 1);
    // Question, answer, what left again, question, answer.
    assert_eq!(talks[0].messages, 5);

    // Deleting asks first, and "no" keeps it.
    console.say("/talks delete 1");
    console.hear();
    let shown = console.screen();
    for part in ["Delete conversation 1: is the login safe?", "> No, keep it"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    console.press(KeyCode::Enter);
    assert!(console.screen().contains("Nothing was deleted."));
    assert_eq!(console.kept().len(), 5);
    console.say("/talks delete 1");
    console.hear();
    console.yes();
    console.hear();
    let shown = console.screen();
    for part in ["The conversation was deleted.", "It was the one open"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(console.kept().is_empty());
    console.gone(2);
    console.say("anew?");
    console.hear();
    assert_eq!(console.kept().len(), 2);
}

#[test]
fn a_conversation_deleted_before_the_question_is_said_and_left() {
    let mut console = Console::new(Mind::Uses(Vec::new()));
    console.app.settings.language = Lang::Pt;
    console.say("há falhas?");
    console.yes();
    console.hear();
    console.say("/talks delete 9");
    console.hear();
    let shown = console.screen();
    assert!(
        shown.contains("Não há nenhuma conversa 9. /talks mostra-as."),
        "{shown}"
    );
    console.say("/continue 1");
    console.hear();
    assert!(console.screen().contains("voltam a ser enviadas"));
    // Deleted from another terminal meanwhile.
    let engine = Engine::new(console.data.path().to_path_buf(), Vec::new());
    let root = console.project.path();
    let talk = engine.last_conversation(root).unwrap();
    engine.delete_conversation(root, &talk.id).unwrap();
    console.say("e agora?");
    console.hear();
    let shown = console.screen();
    assert!(
        shown.contains("Essa conversa já não está guardada."),
        "{shown}"
    );
    assert_eq!(console.app.continuing, None);
    console.say("outra vez?");
    console.hear();
    assert_eq!(console.kept().len(), 2);
}

#[test]
fn it_is_all_said_in_portuguese_too() {
    let mut console = Console::new(Mind::Uses(vec![("brief", json!({}))]));
    console.app.settings.language = Lang::Pt;
    console.say("há alguma falha?");
    let shown = screen(&mut console.app, 80, 30);
    for part in [
        "o que sai deste",
        "Enviar para o Codex (OpenAI)?",
        "> Não, não enviar nada",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    console.yes();
    console.hear();
    let shown = console.screen();
    assert!(shown.contains("a IA leu o resumo do projeto"), "{shown}");
    assert!(shown.contains("│  The login"), "{shown}");
    // Every row of a long answer keeps its mark, however narrow the screen.
    console.app.session.log.clear();
    console
        .app
        .session
        .say(super::session::Tone::Ai, &"word ".repeat(40));
    let narrow = screen(&mut console.app, 40, 20);
    let rows: Vec<&str> = narrow.lines().filter(|l| l.contains("word")).collect();
    assert!(rows.len() > 1, "{narrow}");
    assert!(rows.iter().all(|row| row.contains("│  ")), "{narrow}");
}

#[test]
fn the_steps_fold_away_and_the_turn_reads_as_one() {
    let read = json!({"file": "login.js"});
    let mut console = Console::new(Mind::Uses(vec![("brief", json!({})), ("read", read)]));
    console.app.session.detail = false;
    console.say("is there a flaw?");
    console.yes();
    console.hear();
    let shown = screen(&mut console.app, 100, 30);
    assert!(shown.contains("● is there a flaw?"), "{shown}");
    assert!(shown.contains("■ AI"), "{shown}");
    assert!(!shown.contains("the AI read the summary"), "{shown}");

    console.app.session.detail = true;
    let shown = screen(&mut console.app, 100, 30);
    assert!(shown.contains("the AI read the summary"), "{shown}");
}

#[test]
fn after_an_answer_the_model_that_gave_it_is_said() {
    let mut console = Console::new(Mind::Uses(vec![("brief", json!({}))]));
    console.say("is the login safe?");
    console.yes();
    console.hear();
    assert!(console.screen().contains("  scripted"));
}
