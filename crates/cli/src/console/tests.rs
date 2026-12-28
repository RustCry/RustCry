//! The console tried without a terminal: keys go in, a screen comes out.

use super::{
    app::{Action, App, Typing},
    art::Colours,
    editor::Editor,
    page_tests::report,
    pages::Purpose,
    session::Tone,
    settings::{Lang, Settings},
    view,
    worker::{Job, Message, Outcome},
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};
use rustcry_core::finding::RunStatus;
use rustcry_engine::{Kind, Progress};
use std::sync::atomic::Ordering;

pub fn settings() -> Settings {
    Settings {
        language: Lang::En,
        ai_program: "codex".to_owned(),
        ..Settings::default()
    }
}

/// A console that has already heard there is nothing remembered.
fn app() -> App {
    let mut app = App::new("/projects/shop".into(), settings(), None);
    app.data.unchecked = true;
    app
}

pub fn press(app: &mut App, code: KeyCode) -> Action {
    app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl(app: &mut App, c: char) -> Action {
    app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

/// What the program is given for the bytes a terminal writes, as the library
/// that reads the keyboard decodes them.
fn sends(app: &mut App, bytes: &[u8]) -> Action {
    let (code, modifiers) = match bytes {
        b"\x1b\x08" => (
            KeyCode::Char('h'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        ),
        b"\x1b\x7f" => (KeyCode::Backspace, KeyModifiers::ALT),
        b"\x1b\r" => (KeyCode::Enter, KeyModifiers::ALT),
        b"\x7f" => (KeyCode::Backspace, KeyModifiers::NONE),
        b"\r" => (KeyCode::Enter, KeyModifiers::NONE),
        [control @ 1..=26] => (
            KeyCode::Char(char::from(b'a' + control - 1)),
            KeyModifiers::CONTROL,
        ),
        other => panic!("unknown bytes {other:?}"),
    };
    app.key(KeyEvent::new(code, modifiers))
}

fn text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

pub fn line(app: &mut App, typed: &str) -> Action {
    text(app, typed);
    press(app, KeyCode::Enter)
}

pub fn screen(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| view::draw(frame, app, Colours::None))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        for x in 0..width {
            out.push_str(buffer.cell((x, y)).map_or(" ", |c| c.symbol()));
        }
        out.push('\n');
    }
    out
}

fn done(outcome: Outcome) -> Message {
    Message::Done(Box::new(outcome))
}

#[test]
fn the_first_screen_says_where_it_is_and_what_to_type() {
    let mut app = app();
    let wide = screen(&mut app, 120, 48);
    for part in [
        "/projects/shop",
        "/check",
        "/audit",
        "? help",
        "or / to see the commands",
        "▓",
    ] {
        assert!(wide.contains(part), "{part}: {wide}");
    }
    // The name is drawn and never also written.
    assert!(!wide.contains("RustCry"), "{wide}");
    // A small terminal writes the name once instead of drawing it.
    let small = screen(&mut app, 50, 14);
    assert_eq!(small.matches("RustCry").count(), 1, "{small}");
    assert!(small.contains("/projects/shop"), "{small}");
    assert!(!small.contains('▓'), "{small}");
    // Nothing is assumed about a size that cannot hold anything.
    screen(&mut app, 3, 3);
}

#[test]
fn every_way_a_terminal_deletes_deletes() {
    let mut app = app();
    // Backspace arrives as Ctrl-H in some terminals and as 127 in others.
    for backspace in [b"\x08", b"\x7f"] {
        app.session.editor.clear();
        text(&mut app, "abc");
        sends(&mut app, backspace);
        assert_eq!(app.session.editor.text(), "ab");
    }
    for word in [&b"\x1b\x08"[..], b"\x1b\x7f", b"\x17"] {
        app.session.editor.clear();
        text(&mut app, "/note one two");
        sends(&mut app, word);
        assert_eq!(app.session.editor.text(), "/note one ", "{word:?}");
    }
    sends(&mut app, b"\x19");
    assert_eq!(app.session.editor.text(), "/note one two");
    sends(&mut app, b"\x15");
    assert_eq!(app.session.editor.text(), "");
    text(&mut app, "abc");
    sends(&mut app, b"\x01");
    sends(&mut app, b"\x04");
    assert_eq!(app.session.editor.text(), "bc");
    sends(&mut app, b"\x0b");
    assert_eq!(app.session.editor.text(), "");
}

#[test]
fn a_new_line_is_asked_for_and_never_runs() {
    let mut app = app();
    text(&mut app, "/note a");
    assert!(matches!(sends(&mut app, b"\x0a"), Action::Nothing));
    text(&mut app, "b\\");
    assert!(matches!(sends(&mut app, b"\r"), Action::Nothing));
    text(&mut app, "c");
    assert!(matches!(sends(&mut app, b"\x1b\r"), Action::Nothing));
    text(&mut app, "d");
    assert_eq!(app.session.editor.text(), "/note a\nb\nc\nd");
    let shown = screen(&mut app, 80, 20);
    assert!(
        shown.contains("› /note a") && shown.contains("  d"),
        "{shown}"
    );
    let Action::Start(Job::Note { text, .. }, _) = sends(&mut app, b"\r") else {
        panic!("no job");
    };
    assert_eq!(text, "a\nb\nc\nd");
}

#[test]
fn what_was_being_typed_is_never_lost_to_the_arrows() {
    let mut app = app();
    text(&mut app, "half");
    // With no history the arrows leave the text alone.
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.session.editor.text(), "half");
    app.session.editor.clear();
    line(&mut app, "/clear");
    line(&mut app, "/help");
    // The help opened over the page.
    press(&mut app, KeyCode::Esc);
    text(&mut app, "half");
    press(&mut app, KeyCode::Up);
    assert_eq!(app.session.editor.text(), "/help");
    press(&mut app, KeyCode::Up);
    assert_eq!(app.session.editor.text(), "/clear");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.session.editor.text(), "half");
}

#[test]
fn the_menu_is_gone_through_and_taken() {
    let mut app = app();
    text(&mut app, "/re");
    let shown = screen(&mut app, 100, 30);
    assert!(shown.contains("> /report"), "{shown}");
    press(&mut app, KeyCode::Down);
    assert!(screen(&mut app, 100, 30).contains("> /reject"));
    // It needs more, so Enter only writes it.
    assert!(matches!(press(&mut app, KeyCode::Enter), Action::Nothing));
    assert_eq!(app.session.editor.text(), "/reject ");
    app.session.editor.clear();
    text(&mut app, "/re");
    // Up from the first choice goes round to the last.
    press(&mut app, KeyCode::Up);
    assert!(matches!(press(&mut app, KeyCode::Enter), Action::Nothing));
    assert_eq!(app.session.editor.text(), "/reopen ");
}

#[test]
fn a_menu_on_a_short_screen_follows_the_choice() {
    let mut app = app();
    text(&mut app, "/");
    press(&mut app, KeyCode::Up);
    let shown = screen(&mut app, 80, 14);
    assert!(shown.contains("> /quit"), "{shown}");
    assert!(shown.contains("› /"), "{shown}");
}

#[test]
fn esc_closes_the_menu_then_stops_then_empties() {
    let mut app = app();
    let Action::Start(Job::Check(None), stop) = line(&mut app, "/check") else {
        panic!("no job");
    };
    text(&mut app, "/ma");
    press(&mut app, KeyCode::Esc);
    assert!(app.session.menu().is_empty());
    assert!(!stop.load(Ordering::SeqCst));
    press(&mut app, KeyCode::Esc);
    assert!(stop.load(Ordering::SeqCst));
    assert_eq!(app.session.editor.text(), "/ma");
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app, 100, 20).contains("Esc again empties"));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.session.editor.text(), "");
    // What was emptied can be had again.
    press(&mut app, KeyCode::Up);
    assert_eq!(app.session.editor.text(), "/ma");
}

#[test]
fn a_line_sent_during_a_job_stays_in_the_box() {
    let mut app = app();
    let Action::Start(Job::Check(None), _) = line(&mut app, "/check") else {
        panic!("no job");
    };
    assert!(matches!(line(&mut app, "/doctor"), Action::Nothing));
    assert_eq!(app.session.editor.text(), "/doctor");
    assert!(screen(&mut app, 60, 20).contains("your line is kept"));
    // The first Esc stops the work, two more empty the box; then bring it back.
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.session.editor.text(), "");
    press(&mut app, KeyCode::Up);

    app.receive(Message::Progress(Progress::Started {
        module: "gitleaks".into(),
        number: 1,
        of: 4,
    }));
    assert!(screen(&mut app, 100, 20).contains("check: gitleaks (1/4)"));
    app.receive(Message::Progress(Progress::Ended {
        module: "gitleaks".into(),
        status: RunStatus::Failed,
    }));
    app.receive(done(Outcome {
        error: Some("cancelled".into()),
        ..Outcome::default()
    }));
    assert!(app.busy.is_none());
    let shown = screen(&mut app, 100, 20);
    assert!(shown.contains("✗ gitleaks: no result"), "{shown}");
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        Action::Start(Job::Doctor, _)
    ));
}

#[test]
fn leaving_takes_two_presses_and_waits_for_a_check_to_stop() {
    let mut app = app();
    text(&mut app, "x");
    assert!(matches!(ctrl(&mut app, 'c'), Action::Nothing));
    assert!(app.session.editor.is_empty());
    assert!(matches!(ctrl(&mut app, 'c'), Action::Nothing));
    assert!(screen(&mut app, 100, 20).contains("Press Ctrl-C again"));
    // Another key takes the warning back.
    text(&mut app, "y");
    app.session.editor.clear();
    assert!(matches!(ctrl(&mut app, 'c'), Action::Nothing));
    assert!(matches!(ctrl(&mut app, 'c'), Action::Leave));

    let mut busy = self::app();
    let Action::Start(_, stop) = line(&mut busy, "/check") else {
        panic!("no job");
    };
    // The first Ctrl-C only stops the work.
    assert!(matches!(ctrl(&mut busy, 'c'), Action::Nothing));
    assert!(stop.load(Ordering::SeqCst) && !busy.leaving());
    assert!(matches!(ctrl(&mut busy, 'd'), Action::Nothing));
    assert!(matches!(ctrl(&mut busy, 'd'), Action::Nothing));
    assert!(busy.leaving());

    // Nothing to wait for when the job only reads.
    let mut reading = self::app();
    line(&mut reading, "/doctor");
    assert!(matches!(line(&mut reading, "/quit"), Action::Leave));

    // What the person said is kept first.
    let mut writing = self::app();
    line(&mut writing, "/note keep this");
    assert!(matches!(line(&mut writing, "/quit"), Action::Nothing));
    assert!(writing.leaving());
}

#[test]
fn a_download_is_only_started_by_choosing_yes() {
    let mut app = app();
    assert!(matches!(
        line(&mut app, "/install gitleaks"),
        Action::Start(Job::Offer(_), _)
    ));
    let offer = || {
        done(Outcome {
            offer: Some("gitleaks".into()),
            ..Outcome::default()
        })
    };
    app.receive(offer());
    let shown = screen(&mut app, 100, 20);
    assert!(shown.contains("> No, not now"), "{shown}");
    // Typing changes nothing, and Enter takes the choice, which is no.
    text(&mut app, "yyy");
    assert!(matches!(press(&mut app, KeyCode::Enter), Action::Nothing));
    assert!(app.busy.is_none() && app.session.editor.is_empty());
    app.receive(offer());
    assert!(matches!(ctrl(&mut app, 'c'), Action::Nothing));
    assert!(app.ask.is_none());
    app.receive(offer());
    press(&mut app, KeyCode::Down);
    assert!(screen(&mut app, 100, 20).contains("> Yes, download it"));
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        Action::Start(Job::Install(_), _)
    ));
    // A question does not take away what is being written.
    app.typing = Some(Typing {
        purpose: Purpose::Note(Kind::Note),
        editor: Editor::default(),
    });
    app.receive(offer());
    assert!(app.ask.is_none() && app.typing.is_some());
}

#[test]
fn reading_further_up_stays_there_when_more_arrives() {
    let mut app = app();
    for n in 1..=60 {
        app.session.say(Tone::Plain, &format!("line {n}."));
    }
    assert!(screen(&mut app, 80, 20).contains("line 60."));
    app.wheel(true);
    app.wheel(true);
    let before = screen(&mut app, 80, 20);
    assert!(before.contains("more below"), "{before}");
    app.session.say(Tone::Plain, "line 61.\nline 62.");
    let after = screen(&mut app, 80, 20);
    let body = |s: &str| s.lines().take(12).collect::<Vec<_>>().join("\n");
    assert_eq!(body(&before), body(&after));
    press(&mut app, KeyCode::End);
    assert!(screen(&mut app, 80, 20).contains("line 62."));
    press(&mut app, KeyCode::Home);
    assert!(screen(&mut app, 80, 20).contains("line 1."));
}

#[test]
fn text_from_outside_cannot_command_the_terminal() {
    let mut app = app();
    app.session.say(Tone::Plain, "a\u{1b}[2Jb\u{202e}c");
    app.paste("/open\r\n/check\r");
    assert_eq!(app.session.editor.text(), "/open\n/check");
    app.paste("\u{1b}]0;x\u{7}\u{202e}");
    let shown = screen(&mut app, 80, 20);
    assert!(
        !shown.contains('\u{1b}') && !shown.contains('\u{202e}'),
        "{shown}"
    );
    assert!(shown.contains("a\\u{1b}[2Jb"), "{shown}");
}

#[test]
fn a_number_that_was_never_listed_says_what_to_do() {
    let mut app = app();
    line(&mut app, "/why 1");
    assert!(screen(&mut app, 100, 20).contains("/check looks for flaws"));
    app.receive(done(Outcome {
        report: Some(report(Vec::new())),
        ..Outcome::default()
    }));
    line(&mut app, "/why 1");
    assert!(screen(&mut app, 100, 20).contains("/findings shows them"));
}

#[test]
fn another_folder_is_read_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app();
    let typed = format!("/folder {}", folder.path().display());
    assert!(matches!(line(&mut app, &typed), Action::Nothing));
    // What is remembered of it is read without being asked.
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
    assert_eq!(app.folder, folder.path().canonicalize().unwrap());
}

#[test]
fn words_of_the_command_line_are_turned_into_commands_of_here() {
    let mut app = app();
    line(&mut app, "/report");
    app.receive(done(Outcome {
        text: "No goal written. rustcry note <folder> \"...\" --as goal".into(),
        ..Outcome::default()
    }));
    let shown = screen(&mut app, 100, 20);
    assert!(shown.contains("No goal written. /goal <text>"), "{shown}");
}

#[test]
fn the_help_opens_over_the_page_and_scrolls() {
    let mut app = app();
    press(&mut app, KeyCode::Char('?'));
    let shown = screen(&mut app, 80, 24);
    assert!(
        shown.contains("This tab") && shown.contains("run what is typed"),
        "{shown}"
    );
    press(&mut app, KeyCode::End);
    assert!(screen(&mut app, 80, 24).contains("/quit"));
    press(&mut app, KeyCode::Esc);
    assert!(!screen(&mut app, 80, 24).contains("This tab"));
}

#[test]
fn changing_an_earlier_command_keeps_what_was_being_typed() {
    let mut app = app();
    line(&mut app, "/help");
    // The help opened over the page.
    press(&mut app, KeyCode::Esc);
    text(&mut app, "/note a long idea");
    press(&mut app, KeyCode::Up);
    sends(&mut app, b"\x08");
    // Esc closes the menu, so that the arrow goes through the history again.
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.session.editor.text(), "/note a long idea");
}

#[test]
fn asked_again_while_waiting_it_leaves_at_once() {
    let mut app = app();
    // Work that writes: leaving waits for it.
    line(&mut app, "/note kept");
    assert!(matches!(ctrl(&mut app, 'c'), Action::Nothing));
    assert!(matches!(ctrl(&mut app, 'c'), Action::Nothing));
    let shown = screen(&mut app, 100, 20);
    assert!(shown.contains("once more leaves at once"), "{shown}");
    assert!(matches!(ctrl(&mut app, 'c'), Action::Leave));
}

#[test]
fn a_narrow_screen_cuts_nothing_of_the_start_or_of_the_menu() {
    let mut app = app();
    let shown = screen(&mut app, 60, 20);
    assert!(shown.contains("looks for flaws"), "{shown}");
    for c in super::command::COMMANDS {
        for lang in [Lang::En, Lang::Pt] {
            assert!(c.help(lang).chars().count() <= 45, "{}", c.name);
        }
    }
    text(&mut app, "/");
    let all = super::command::COMMANDS.len();
    assert!(screen(&mut app, 80, 20).contains(&format!("1/{all}")));
}

#[test]
fn an_answer_is_shown_formatted() {
    let mut app = App::new(
        std::path::PathBuf::from("/tmp/loja"),
        Default::default(),
        None,
    );
    app.session
        .say(super::session::Tone::Typed, "quem vê o quê?");
    app.session.say(
        super::session::Tone::Ai,
        "Há **duas falhas** graves:\n\n1. **Qualquer cliente pode apagar outra conta.**\n   \
         `web/src/rotas/gestao.js:10` só pede sessão. A listagem ao lado já exige gestor, e esta \
         rota não.\n\n2. **Lê-se a encomenda de outra pessoa.**\n   `encomendas.js:5` não \
         compara o dono.\n\n## Não vi\n- o painel Java",
    );
    let shown = screen(&mut app, 80, 24);
    println!("{shown}");
    assert!(shown.contains("1. Qualquer cliente"), "{shown}");
    assert!(
        !shown.contains("**") && !shown.contains("##") && !shown.contains('`'),
        "{shown}"
    );
}

/// A first use, on the screen of the given step and with two programs found.
fn first_use() -> App {
    use super::pages::setup::{Found, Step};
    let settings = Settings {
        language: Lang::En,
        ..Settings::default()
    };
    let mut app = App::new("/projects/shop".into(), settings, None);
    app.set_up(true, Step::Language);
    let found = Found {
        accounts: vec![("claude".into(), Some(true)), ("codex".into(), Some(false))],
        models: vec![rustcry_agent::Model {
            id: "made-up-1".into(),
            efforts: vec!["low".into(), "high".into()],
        }],
        rooms: Some(true),
        of: "claude".into(),
    };
    app.receive(super::worker::Message::Done(Box::new(
        super::worker::Outcome {
            found: Some(found.clone()),
            ..Default::default()
        },
    )));
    if let Some(super::pages::overlay::Overlay::Setup(setup)) = &mut app.overlay {
        setup.found = Some(found);
    }
    app
}

/// Presses Enter, and hears the end of the look it may have asked for.
fn enter(app: &mut App) {
    if matches!(press(app, KeyCode::Enter), Action::Start(..)) {
        app.busy = None;
    }
}

#[test]
fn the_first_use_cannot_be_passed_over_and_nothing_is_read_during_it() {
    let mut app = first_use();
    assert!(matches!(app.next(), Action::Nothing));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('q'));
    text(&mut app, "/check");
    assert!(app.overlay.is_some() && !app.settings.setup_done);
    assert!(matches!(ctrl(&mut app, 'c'), Action::Leave));
}

#[test]
fn what_is_chosen_in_the_first_screens_is_what_is_kept() {
    let mut app = first_use();
    press(&mut app, KeyCode::Down);
    enter(&mut app); // Portuguese.
    enter(&mut app); // The first program.
    assert_eq!(app.settings.ai_program, "claude");
    press(&mut app, KeyCode::Right); // Its first model.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Left); // The heaviest effort.
    enter(&mut app);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Right); // More memory.
    enter(&mut app);
    enter(&mut app);
    assert!(app.overlay.is_none() && app.settings.setup_done);
    let kept = &app.settings;
    assert_eq!(kept.language, Lang::Pt);
    assert_eq!(kept.ai_model, "made-up-1");
    assert_eq!(kept.ai_effort, "high");
    assert!(!kept.ai_may_check);
    assert_eq!(kept.tool_memory_mib, 1024);
}

#[test]
fn choosing_no_ai_asks_nothing_about_models_and_nothing_can_be_sent() {
    let mut app = first_use();
    enter(&mut app);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    enter(&mut app); // None.
    enter(&mut app); // Tools.
    enter(&mut app); // Start.
    assert!(app.settings.setup_done && app.settings.ai_program.is_empty());
    line(&mut app, "is there a flaw?");
    assert!(app.ask.is_none() && app.busy.is_none());
    assert!(screen(&mut app, 100, 20).contains("No AI is chosen"));
}

#[test]
fn every_step_fits_a_small_screen_with_what_is_picked_in_sight() {
    let mut app = first_use();
    for picked in ["English", "claude", "Model", "The AI runs", "Start"] {
        let shown = screen(&mut app, 60, 16);
        assert!(shown.contains(picked), "{picked}: {shown}");
        enter(&mut app);
    }
}

#[test]
fn the_language_already_in_use_is_the_one_picked_at_the_start() {
    for lang in [Lang::En, Lang::Pt] {
        let settings = Settings {
            language: lang,
            ..Settings::default()
        };
        let mut app = App::new("/projects/shop".into(), settings, None);
        app.set_up(true, super::pages::setup::Step::Language);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.settings.language, lang);
    }
}

fn found_for(of: &str, models: &[&str]) -> super::worker::Message {
    use super::pages::setup::Found;
    super::worker::Message::Done(Box::new(super::worker::Outcome {
        found: Some(Found {
            accounts: vec![("claude".into(), Some(true)), ("codex2".into(), Some(true))],
            models: models
                .iter()
                .map(|id| rustcry_agent::Model {
                    id: (*id).to_owned(),
                    efforts: Vec::new(),
                })
                .collect(),
            of: of.to_owned(),
            rooms: None,
        }),
        ..Default::default()
    }))
}

fn set_up_with(ai: &str) -> App {
    let settings = Settings {
        language: Lang::En,
        ai_program: ai.to_owned(),
        ai_model: "mine".to_owned(),
        setup_done: true,
        ..Settings::default()
    };
    let mut app = App::new("/projects/shop".into(), settings, None);
    app.data.unchecked = true;
    app
}

#[test]
fn going_through_the_choice_of_ai_again_keeps_the_one_in_use() {
    for ai in ["codex2", ""] {
        let mut app = set_up_with(ai);
        line(&mut app, "/account");
        app.receive(found_for(ai, &[]));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.settings.ai_program, ai);
        assert_eq!(app.settings.ai_model, "mine");
    }
}

#[test]
fn models_of_another_program_are_not_offered() {
    let mut app = set_up_with("codex2");
    line(&mut app, "/model");
    app.receive(found_for("claude", &["not-of-codex"]));
    press(&mut app, KeyCode::Right);
    assert_eq!(app.settings.ai_model, "mine");
}

#[test]
fn closing_the_screens_opened_again_changes_nothing() {
    let mut app = set_up_with("codex2");
    let before = app.settings.clone();
    line(&mut app, "/setup");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.settings.language, Lang::Pt);
    ctrl(&mut app, 'c');
    assert!(app.overlay.is_none());
    assert_eq!(app.settings, before);
}

#[test]
fn an_effort_that_does_not_exist_is_not_kept() {
    let mut app = set_up_with("codex2");
    line(&mut app, "/effort alto");
    assert!(app.settings.ai_effort.is_empty());
    line(&mut app, "/effort high");
    assert_eq!(app.settings.ai_effort, "high");
    line(&mut app, "/model default");
    assert!(app.settings.ai_model.is_empty());
}
