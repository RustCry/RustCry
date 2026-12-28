//! The pages tried with made-up results, at several sizes and in both
//! languages.

use super::{
    app::{Action, App, Tab},
    art::Colours,
    settings::{Bar, Lang, Settings},
    view,
    worker::{Detail, Job, Message, Outcome, Tools},
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};
use rustcry_core::{
    finding::{Finding, Severity},
    map::{Area, Coverage, Map, State},
    path::RelPath,
};
use rustcry_engine::{
    Affected, Certainty, Channel, Decision, DecisionState, Described, Excerpt, Explain, Impact,
    Kind, Known, LastRun, Listed, Machine, MapView, ModuleInfo, NextStep, Note, Report, Results,
    Resume, Since, Source, SourceLine, Status,
};
use std::time::Instant;

fn listed(n: u8, severity: Severity, title: &str, path: &str, line: u32) -> Listed {
    Listed::unremembered(
        format!("{n:010x}"),
        Finding {
            module: "opengrep".into(),
            rule: "python.rule".into(),
            title: title.into(),
            severity,
            path: RelPath::from_bytes(path),
            line: Some(line),
            message: None,
        },
    )
}

pub fn report(findings: Vec<Listed>) -> Report {
    Report {
        root: "/projects/shop".into(),
        ran: Vec::new(),
        not_installed: Vec::new(),
        findings,
        suppressions: Vec::new(),
        coverage: vec![Coverage {
            capability: "dependencies".into(),
            label: "Known flaws in libraries".into(),
            state: State::NotRun,
            reason: "The tool is not installed.".into(),
        }],
        rejected_modules: Vec::new(),
    }
}

const LONG: &str = "A value that comes from the request is put into a command that the system runs, \
    so whoever sends the request chooses what the system does with it in the end";

fn sample() -> Report {
    report(vec![
        listed(
            1,
            Severity::High,
            LONG,
            "shop/admin/tools/run_a_command_for_the_administrator.py",
            6,
        ),
        listed(2, Severity::Medium, "Debug mode is on", "shop/app.py", 40),
        listed(
            3,
            Severity::Info,
            "GET /run (Parameters: query: code)",
            "shop/app.py",
            12,
        ),
    ])
}

fn settings(lang: Lang) -> Settings {
    Settings {
        language: lang,
        colours: Default::default(),
        logo: true,
        ascii: false,
        mouse: true,
        tabs: Bar::Line,
        animations: true,
        hints: true,
        ai_program: "codex".to_owned(),
        ..Settings::default()
    }
}

/// A console holding what every page shows.
fn full(lang: Lang) -> App {
    let mut app = App::new("/projects/shop".into(), settings(lang), None);
    let note = |id: &str, kind, text: &str, decision| Note {
        id: id.into(),
        kind,
        text: text.into(),
        at: 0,
        channel: Channel::Terminal,
        about: Vec::new(),
        to_review: false,
        closed: false,
        decision,
    };
    let module = |name: &str, installed| ModuleInfo {
        name: name.into(),
        version: 1,
        source: Source::BuiltIn,
        capability: "code".into(),
        label: "Flaws in the code".into(),
        scope: "The files of the project".into(),
        image: "registry.example.com/tool@sha256:0".into(),
        passport: None,
        installed,
        unknown: false,
        data_date: None,
    };
    app.receive(Message::Done(Box::new(Outcome {
        report: Some(sample()),
        ..Outcome::default()
    })));
    app.data.map = Some(MapView {
        root: "/projects/shop".into(),
        map: Map {
            areas: vec![Area {
                path: RelPath::from_bytes("shop"),
                files: 12,
                bytes: 4_000,
                languages: Default::default(),
            }],
            parts: Vec::new(),
            declared: Vec::new(),
            undeclared: Vec::new(),
            unknown_types: Default::default(),
            binary_files: 0,
            coverage: sample().coverage,
        },
    });
    app.data.tools = Some(Tools {
        modules: vec![module("opengrep", true), module("osv", false)],
        machine: Machine {
            tools: Vec::new(),
            memory_total_mib: Some(6_000),
            memory_available_mib: Some(2_000),
            data_dir: "/data".into(),
            disk_encryption: rustcry_engine::Encryption::Unknown,
        },
        runs: vec![LastRun {
            module: "opengrep".into(),
            at: 0,
            ended: "complete",
        }],
    });
    app.data.notebook = Some(Resume {
        profile: None,
        profile_draft: None,
        root: "/projects/shop".into(),
        about: None,
        goal: None,
        since: Since {
            compared_with: "reading",
            at: None,
            added: Vec::new(),
            changed: Vec::new(),
            removed: Vec::new(),
            not_seen: 0,
            not_compared: 0,
        },
        decisions: vec![Decision {
            note: note(
                "d1",
                Kind::Decision,
                "Keep the admin page off",
                Some(DecisionState::Proposed),
            ),
            state: DecisionState::Proposed,
            why: None,
            alternatives: Vec::new(),
            consequences: Vec::new(),
            by: None,
            replaces: None,
            replaced_by: None,
            history: Vec::new(),
        }],
        todo: vec![note("t1", Kind::Todo, "Fix the command", None)],
        questions: Vec::new(),
        notes: Vec::new(),
        results: Results {
            open: 2,
            information: 1,
            to_confirm: 0,
            rejected: 0,
        },
        runs: Vec::new(),
        not_covered: Vec::new(),
    });
    app
}

fn press(app: &mut App, code: KeyCode) -> Action {
    app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn keys(app: &mut App, typed: &str) {
    for c in typed.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn screen(app: &mut App, width: u16, height: u16) -> String {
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

/// The words of a screen, whatever line they ended up on.
fn words(screen: &str) -> Vec<&str> {
    screen.split_whitespace().collect()
}

#[test]
fn the_arrows_go_through_the_tabs_only_with_an_empty_box() {
    let mut app = full(Lang::En);
    let order = [Tab::Findings, Tab::Coverage, Tab::Notebook, Tab::Session];
    for tab in order {
        press(&mut app, KeyCode::Right);
        assert_eq!(app.tab, tab);
    }
    press(&mut app, KeyCode::Left);
    assert_eq!(app.tab, Tab::Notebook);
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.tab, Tab::Coverage);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.tab, Tab::Session);
    keys(&mut app, "ab");
    press(&mut app, KeyCode::Left);
    assert_eq!(app.tab, Tab::Session);
    keys(&mut app, "X");
    assert_eq!(app.session.editor.text(), "aXb");
    // Tab still changes page, and what was typed stays.
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.tab, Tab::Findings);
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.session.editor.text(), "aXb");
}

#[test]
fn every_page_is_drawn_at_every_size_in_both_languages() {
    for lang in [Lang::En, Lang::Pt] {
        for bar in [Bar::Line, Bar::Underline, Bar::Bottom] {
            let mut app = full(lang);
            app.settings.tabs = bar;
            for _ in 0..5 {
                for (width, height) in [(120, 40), (80, 24), (60, 20), (40, 12), (8, 4), (1, 1)] {
                    screen(&mut app, width, height);
                }
                press(&mut app, KeyCode::Tab);
            }
        }
    }
}

#[test]
fn a_long_finding_is_never_cut() {
    for (width, height) in [(60, 20), (80, 24), (120, 40)] {
        let mut app = full(Lang::En);
        app.go(Tab::Findings);
        let shown = screen(&mut app, width, height);
        let got = words(&shown);
        for word in LONG.split_whitespace() {
            assert!(got.contains(&word), "{width}: {word}\n{shown}");
        }
        // The end of the path, where the file is, stays.
        assert!(shown.contains("administrator.py:6"), "{shown}");
    }
}

#[test]
fn a_finding_is_opened_read_and_rejected_with_a_reason() {
    let mut app = full(Lang::En);
    app.go(Tab::Findings);
    screen(&mut app, 100, 30);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    // What its page needs is asked for without another key.
    let Action::Start(Job::Detail { id, line, .. }, _) = app.next() else {
        panic!("no job");
    };
    assert_eq!(line, Some(40));
    app.receive(Message::Done(Box::new(Outcome {
        detail: Some(Detail {
            id,
            explanation: Some(Explain {
                what: "The program says too much.".into(),
                why: "Anyone can read it.".into(),
                fix: "Turn it off.".into(),
                confirm: "Run the check again.".into(),
            }),
            excerpt: Some(Excerpt {
                lines: vec![SourceLine {
                    number: 40,
                    text: "app.run(debug=True)".into(),
                }],
            }),
        }),
        ..Outcome::default()
    })));
    let shown = screen(&mut app, 100, 40);
    for part in [
        "Debug mode is on",
        "shop/app.py:40",
        "app.run(debug=True)",
        "How to fix it",
        "Turn it off.",
        "r reject",
        "a ask AI",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    press(&mut app, KeyCode::Char('r'));
    assert!(screen(&mut app, 100, 30).contains("why is it not a problem?"));
    // Arrows move inside the line and never change the page.
    keys(&mut app, "only loca");
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.tab, Tab::Findings);
    keys(&mut app, "l");
    let Action::Start(Job::Reject { why, .. }, _) = press(&mut app, KeyCode::Enter) else {
        panic!("no job");
    };
    assert_eq!(why.as_deref(), Some("only local"));
    assert!(app.typing.is_none());
}

#[test]
fn who_uses_a_file_is_answered_without_leaving_the_findings() {
    let mut app = full(Lang::En);
    app.go(Tab::Findings);
    screen(&mut app, 100, 30);
    let Action::Start(Job::Impact(path), _) = press(&mut app, KeyCode::Char('u')) else {
        panic!("no job");
    };
    app.receive(Message::Done(Box::new(Outcome {
        impact: Some((
            path.clone(),
            Impact {
                root: "/projects/shop".into(),
                asked: path.display(),
                of: vec![path.clone()],
                affected: vec![Affected {
                    path: RelPath::from_bytes("shop/main.py"),
                    distance: 1,
                    through: path.clone(),
                    certainty: Certainty::Possible,
                }],
                declared: Vec::new(),
                results: Vec::new(),
                notes: Vec::new(),
                left_out: Default::default(),
                known: Known {
                    read_before: true,
                    never_read: 0,
                    changed_since: 0,
                    partly: 0,
                    without_rules: 2,
                    unread: 0,
                },
            },
        )),
        ..Outcome::default()
    })));
    let uses = screen(&mut app, 100, 30);
    for part in ["shop/main.py", "possible", "Incomplete: 2", "not calls"] {
        assert!(uses.contains(part), "{part}: {uses}");
    }
    press(&mut app, KeyCode::Esc);
    assert!(app.findings.uses.is_none() && app.tab == Tab::Findings);
}

#[test]
fn coverage_says_what_was_looked_at_and_with_what() {
    let mut app = full(Lang::En);
    app.go(Tab::Coverage);
    let shown = screen(&mut app, 100, 40);
    for part in [
        "not done",
        "Known flaws in libraries",
        "opengrep",
        "not installed",
        "12 files",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
}

#[test]
fn a_tool_is_looked_at_and_installed_only_after_yes() {
    let mut app = full(Lang::En);
    app.go(Tab::Coverage);
    let shown = screen(&mut app, 100, 30);
    for part in ["opengrep", "osv", "not installed", "This computer"] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    press(&mut app, KeyCode::End);
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, 100, 30).contains("registry.example.com"));
    keys(&mut app, "i");
    assert!(screen(&mut app, 100, 30).contains("> No, not now"));
    assert!(matches!(press(&mut app, KeyCode::Enter), Action::Nothing));
    keys(&mut app, "i");
    press(&mut app, KeyCode::Down);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        Action::Start(Job::Install(_), _)
    ));
}

#[test]
fn the_notebook_adds_closes_and_approves() {
    let mut app = full(Lang::En);
    app.go(Tab::Notebook);
    let shown = screen(&mut app, 100, 30);
    for part in [
        "To do",
        "Fix the command",
        "(proposed) Keep the admin page off",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, 100, 30).contains("> No, keep it open"));
    press(&mut app, KeyCode::Down);
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        Action::Start(Job::Close(_), _)
    ));
    app.receive(Message::Done(Box::default()));
    // What changed is read again.
    assert!(matches!(app.next(), Action::Start(Job::Notebook, _)));

    let mut app = full(Lang::En);
    app.go(Tab::Notebook);
    screen(&mut app, 100, 30);
    press(&mut app, KeyCode::Down);
    assert!(matches!(
        press(&mut app, KeyCode::Char('a')),
        Action::Start(Job::Rule { approve: true, .. }, _)
    ));
    app.receive(Message::Done(Box::default()));
    keys(&mut app, "n");
    keys(&mut app, "look here");
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        Action::Start(
            Job::Note {
                kind: Kind::Note,
                ..
            },
            _
        )
    ));
}

#[test]
fn an_action_asked_for_while_reading_runs_right_after() {
    let mut app = App::new("/projects/shop".into(), settings(Lang::En), None);
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
    keys(&mut app, "/doctor");
    assert!(matches!(press(&mut app, KeyCode::Enter), Action::Nothing));
    assert!(app.session.editor.is_empty());
    app.receive(Message::Done(Box::new(Outcome {
        nothing: true,
        ..Outcome::default()
    })));
    assert!(matches!(app.next(), Action::Start(Job::Doctor, _)));
}

#[test]
fn a_page_that_cannot_be_read_says_so_once() {
    let mut app = App::new("/projects/shop".into(), settings(Lang::En), None);
    app.go(Tab::Notebook);
    assert!(matches!(app.next(), Action::Start(Job::Notebook, _)));
    app.receive(Message::Done(Box::new(Outcome {
        error: Some("cannot read the tools".into()),
        ..Outcome::default()
    })));
    assert!(matches!(app.next(), Action::Nothing));
    assert!(screen(&mut app, 100, 20).contains("cannot read the tools"));
    // Coming back tries again.
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Left);
    assert!(matches!(app.next(), Action::Start(Job::Notebook, _)));
}

#[test]
fn settings_change_the_language_at_once_and_are_kept() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("rustcry/config.toml");
    let mut app = App::new(
        "/projects/shop".into(),
        settings(Lang::En),
        Some(file.clone()),
    );
    keys(&mut app, "/settings");
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, 80, 24).contains("Language"));
    press(&mut app, KeyCode::Right);
    assert_eq!(app.settings.language, Lang::Pt);
    let shown = screen(&mut app, 80, 24);
    assert!(
        shown.contains("Idioma") && shown.contains("Falhas"),
        "{shown}"
    );
    assert_eq!(Settings::load(Some(&file)).0.language, Lang::Pt);
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
}

/// An answer about the folder left behind is never shown as about the new one.
#[test]
fn a_late_answer_about_another_folder_is_dropped() {
    let other = tempfile::tempdir().unwrap();
    let mut app = App::new("/projects/shop".into(), settings(Lang::En), None);
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
    let typed = format!("/folder {}", other.path().display());
    keys(&mut app, &typed);
    press(&mut app, KeyCode::Enter);
    app.receive(Message::Done(Box::new(Outcome {
        report: Some(sample()),
        ..Outcome::default()
    })));
    assert!(app.data.report.is_none());
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
}

/// What is picked stays picked when something arrives above it.
#[test]
fn the_choice_follows_the_finding_and_the_record() {
    let mut app = full(Lang::En);
    app.go(Tab::Findings);
    screen(&mut app, 100, 30);
    press(&mut app, KeyCode::Down);
    let mut more = sample();
    more.findings
        .insert(0, listed(9, Severity::High, "New one", "a/new.py", 1));
    app.receive(Message::Done(Box::new(Outcome {
        report: Some(more),
        ..Outcome::default()
    })));
    screen(&mut app, 100, 30);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.findings.open.as_deref(), Some("0000000002"));
}

#[test]
fn nothing_is_lost_or_stopped_while_work_runs() {
    let mut app = full(Lang::En);
    keys(&mut app, "/check");
    let Action::Start(Job::Check(None), stop) = press(&mut app, KeyCode::Enter) else {
        panic!("no job");
    };
    // Going back on a page is only going back.
    app.go(Tab::Findings);
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    assert!(!stop.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(app.tab, Tab::Session);
    // Nothing is asked that could not be done.
    app.go(Tab::Coverage);
    screen(&mut app, 100, 30);
    press(&mut app, KeyCode::End);
    keys(&mut app, "i");
    assert!(app.ask.is_none());
    assert!(screen(&mut app, 100, 30).contains("Busy"));

    // While something is only being read, one thing waits and no more, and
    // leaving waits for it.
    let mut app = App::new("/projects/shop".into(), settings(Lang::En), None);
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
    keys(&mut app, "/note a");
    press(&mut app, KeyCode::Enter);
    keys(&mut app, "/note b");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.session.editor.text(), "/note b");
    app.session.editor.clear();
    keys(&mut app, "/quit");
    assert!(matches!(press(&mut app, KeyCode::Enter), Action::Nothing));
    assert!(app.leaving() && app.pending());
    app.receive(Message::Done(Box::default()));
    assert!(matches!(app.next(), Action::Start(Job::Note { .. }, _)));
}

/// The end of a page is reached even when it cannot be picked.
#[test]
fn what_follows_the_last_finding_is_reached() {
    let mut app = report_of(12);
    app.go(Tab::Findings);
    screen(&mut app, 80, 24);
    press(&mut app, KeyCode::End);
    let shown = screen(&mut app, 80, 24);
    assert!(shown.contains("Not looked at"), "{shown}");
}

fn report_of(count: u8) -> App {
    let mut app = full(Lang::En);
    let many = (1..=count)
        .map(|n| listed(n, Severity::High, "A flaw", &format!("a/{n}.py"), 1))
        .collect();
    app.receive(Message::Done(Box::new(Outcome {
        report: Some(report(many)),
        ..Outcome::default()
    })));
    app
}

#[test]
fn the_name_comes_in_unless_a_key_or_the_settings_say_otherwise() {
    let mut app = full(Lang::En);
    app.opened = Some(Instant::now());
    assert!(app.reveal().is_some());
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.reveal(), None);

    app.opened = Some(Instant::now());
    app.settings.animations = false;
    assert_eq!(app.reveal(), None);
}

#[test]
fn the_last_line_can_be_left_without_keys() {
    let mut app = full(Lang::En);
    assert!(screen(&mut app, 100, 30).contains("? help"));
    app.settings.hints = false;
    let shown = screen(&mut app, 100, 30);
    assert!(!shown.contains("? help"), "{shown}");
}

#[test]
fn a_check_stopped_half_way_reads_the_pages_again() {
    let mut app = App::new("/projects/shop".into(), settings(Lang::En), None);
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
    app.receive(Message::Done(Box::new(Outcome {
        nothing: true,
        ..Outcome::default()
    })));
    keys(&mut app, "/check");
    assert!(matches!(
        press(&mut app, KeyCode::Enter),
        Action::Start(Job::Check(_), _)
    ));
    app.receive(Message::Done(Box::new(Outcome {
        error: Some("cancelled".into()),
        ..Outcome::default()
    })));
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
}

#[test]
fn a_settings_file_that_cannot_be_used_is_set_aside_and_not_lost() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("config.toml");
    std::fs::write(&file, "tabs = \"botom\"\n").unwrap();
    let mut app = App::new(
        "/projects/shop".into(),
        settings(Lang::En),
        Some(file.clone()),
    );
    app.spare_settings = true;
    keys(&mut app, "/settings");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    assert_eq!(
        std::fs::read_to_string(folder.path().join("config.toml.old")).unwrap(),
        "tabs = \"botom\"\n"
    );
    assert_eq!(Settings::load(Some(&file)).1, None);
}

#[test]
fn an_empty_list_does_not_say_there_is_no_flaw_when_not_all_was_looked_at() {
    let mut app = App::new("/projects/shop".into(), settings(Lang::En), None);
    app.data.report = Some(report(Vec::new()));
    app.go(Tab::Findings);
    let shown = screen(&mut app, 100, 30);
    assert!(shown.contains("only covers what was looked at"), "{shown}");
    assert!(shown.contains("Not looked at"), "{shown}");
}

#[test]
fn a_suspicion_of_the_ai_goes_back_to_the_ai_and_not_to_a_tool() {
    let mut app = full(Lang::En);
    let mut flaw = listed(9, Severity::High, "Any row can be read", "shop/app.py", 7);
    flaw.finding.module = rustcry_engine::AI_MODULE.to_owned();
    flaw.finding.message = Some("read another row\nask for one\ncompare the owner\nlow".into());
    app.receive(Message::Done(Box::new(Outcome {
        report: Some(report(vec![flaw])),
        ..Outcome::default()
    })));
    app.go(Tab::Findings);
    screen(&mut app, 100, 40);
    press(&mut app, KeyCode::Enter);
    let shown = screen(&mut app, 100, 40);
    assert!(shown.contains("compare the owner"), "{shown}");

    // Nothing leaves before the person says so, and no tool is run.
    assert!(matches!(
        press(&mut app, KeyCode::Char('a')),
        Action::Nothing
    ));
    assert_eq!(app.tab, Tab::Session);
    assert!(app.ask.is_some());
}

#[test]
fn a_finding_of_a_tool_can_be_taken_to_the_ai_after_a_yes() {
    let mut app = full(Lang::En);
    app.go(Tab::Findings);
    screen(&mut app, 100, 30);
    assert!(matches!(
        press(&mut app, KeyCode::Char('a')),
        Action::Nothing
    ));
    assert_eq!(app.tab, Tab::Session);
    assert!(app.ask.is_some());
}

#[test]
fn the_list_says_how_much_an_ai_read_once_it_is_known() {
    let mut app = full(Lang::En);
    app.go(Tab::Findings);
    let Action::Start(Job::Seen, _) = app.next() else {
        panic!("no job");
    };
    app.receive(Message::Done(Box::new(Outcome {
        status: Some(Status {
            checked: true,
            changed: false,
            tools: 2,
            assessed: 0,
            false_alarms: 0,
            suspicions: 0,
            to_confirm: 0,
            gone: 0,
            rejected: 0,
            high: 1,
            routes: 11,
            unread: 4,
            ai_looked: true,
            described: Described::No,
            next: NextStep::ReadTheRest,
        }),
        ..Outcome::default()
    })));
    let shown = screen(&mut app, 100, 30);
    assert!(shown.contains("read 7 of 11"), "{shown}");
}

#[test]
fn esc_stops_the_work_before_it_touches_what_is_being_typed() {
    let mut app = full(Lang::En);
    keys(&mut app, "/check");
    let Action::Start(Job::Check(None), stop) = press(&mut app, KeyCode::Enter) else {
        panic!("no job");
    };
    keys(&mut app, "a next question");
    press(&mut app, KeyCode::Esc);
    assert!(stop.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(app.session.editor.text(), "a next question");
}

#[test]
fn status_tools_distinguishes_podman_not_answering_from_podman_missing() {
    use rustcry_engine::{Tool, ToolState};

    for (lang, missing, unresponsive) in [
        (Lang::En, "missing", "does not answer"),
        (Lang::Pt, "em falta", "não responde"),
    ] {
        let mut app = App::new("/projects/shop".into(), settings(lang), None);
        app.go(Tab::Coverage);
        for (state, expected, other) in [
            (ToolState::NotAnswering, unresponsive, missing),
            (ToolState::NotFound, missing, unresponsive),
        ] {
            app.data.tools = Some(Tools {
                modules: Vec::new(),
                machine: Machine {
                    tools: vec![Tool {
                        name: "podman",
                        used_for: "closed rooms",
                        path: (state == ToolState::NotAnswering).then(|| "/bin/podman".into()),
                        version: None,
                        state,
                        rootless: None,
                    }],
                    memory_total_mib: None,
                    memory_available_mib: None,
                    data_dir: "/data".into(),
                    disk_encryption: rustcry_engine::Encryption::Unknown,
                },
                runs: Vec::new(),
            });
            let screen = screen(&mut app, 100, 20);
            let podman = screen.lines().find(|line| line.contains("Podman")).unwrap();
            assert!(
                podman.contains(expected) && !podman.contains(other),
                "{podman}"
            );
        }
    }
}

#[test]
fn a_page_is_read_while_the_ai_works_and_the_ai_goes_on() {
    let mut app = App::new("/projects/shop".into(), settings(Lang::En), None);
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
    app.receive(Message::Done(Box::new(Outcome {
        report: Some(sample()),
        ..Outcome::default()
    })));
    keys(&mut app, "is there a flaw here");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(app.busy.is_some(), "{}", screen(&mut app, 100, 20));

    app.go(Tab::Notebook);
    let Action::Start(Job::Notebook, stop) = app.next() else {
        panic!("the notebook waits for the AI");
    };
    assert!(app.is_aside(&stop));
    app.receive(Message::Read(Box::default()));
    // The question is still with the AI.
    assert!(app.busy.is_some());
    assert!(!app.is_aside(&stop));
}

#[test]
fn a_question_written_while_the_ai_works_waits_and_is_not_sent_after_a_stop() {
    let asking = || {
        let mut app = full(Lang::En);
        keys(&mut app, "is there a flaw here");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        keys(&mut app, "and in the other file");
        assert!(matches!(press(&mut app, KeyCode::Enter), Action::Nothing));
        assert!(app.session.editor.is_empty());
        app
    };

    let mut app = asking();
    app.receive(Message::Done(Box::new(Outcome {
        answer: Some("No.".into()),
        ..Outcome::default()
    })));
    let Action::Start(Job::Ask(question), _) = app.next() else {
        panic!("the second question is not sent");
    };
    assert_eq!(question, "and in the other file");

    let mut app = asking();
    app.receive(Message::Done(Box::new(Outcome {
        stopped: true,
        ..Outcome::default()
    })));
    assert!(!matches!(app.next(), Action::Start(Job::Ask(_), _)));
    assert_eq!(app.session.editor.text(), "and in the other file");
}

/// What the AI suspects or judges is kept while it works, with no check run.
#[test]
fn the_pages_are_read_again_after_the_ai_answers() {
    let mut app = full(Lang::En);
    keys(&mut app, "is there a flaw here");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    app.receive(Message::Done(Box::new(Outcome {
        answer: Some("Yes.".into()),
        ..Outcome::default()
    })));
    assert!(matches!(app.next(), Action::Start(Job::Findings, _)));
}

#[test]
fn a_waiting_question_is_neither_sent_nor_lost_when_the_person_stops() {
    let mut app = full(Lang::En);
    keys(&mut app, "is there a flaw here");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    keys(&mut app, "and in the other file");
    press(&mut app, KeyCode::Enter);
    keys(&mut app, "a draft");
    press(&mut app, KeyCode::Esc);
    // The answer was already on its way when the stop was asked for.
    app.receive(Message::Done(Box::new(Outcome {
        answer: Some("No.".into()),
        ..Outcome::default()
    })));
    assert!(!matches!(app.next(), Action::Start(Job::Ask(_), _)));
    assert_eq!(app.session.editor.text(), "a draft");
    press(&mut app, KeyCode::Up);
    assert_eq!(app.session.editor.text(), "and in the other file");
}
