//! What each key does.

use super::*;

impl App {
    pub(super) fn switch(&mut self, forward: bool) {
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
                Overlay::Setup(_) => {}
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
            Tab::Coverage => self.coverage.step(up, 1, &self.data),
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

    pub(super) fn session_key(&mut self, key: KeyEvent, armed: Option<Armed>) -> Action {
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

    pub(super) fn page_key(&mut self, key: KeyEvent) -> Action {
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
            Tab::Coverage => self.coverage.key(key, &self.data),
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
            Effect::AskAbout { .. } if self.occupied() => self.say_busy(),
            Effect::AskAbout {
                id,
                place,
                suspicion,
            } => {
                self.go(Tab::Session);
                let (ask, what) = if suspicion {
                    (
                        self.t("Look again at the suspicion", "Volta a ver a suspeita"),
                        self.t(
                            "Read the code as it is now: is it still there, and what shows it?",
                            "Lê o código como está agora: continua lá, e o que o mostra?",
                        ),
                    )
                } else {
                    (
                        self.t("Look at the finding", "Vê a falha"),
                        self.t(
                            "Read the code: is it real, what shows it, and what should change?",
                            "Lê o código: é real, o que o mostra e o que se deve mudar?",
                        ),
                    )
                };
                let question = format!("{ask} {id} ({place}). {what}");
                self.session.say(Tone::Typed, &self.numbered(&question));
                return self.question(question);
            }
            Effect::WhoUses(_) if self.occupied() => self.say_busy(),
            Effect::WhoUses(path) => {
                self.go(Tab::Findings);
                self.findings.uses = Some(UsesView::default());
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
    pub(super) fn over(&mut self, key: KeyCode, control: bool) -> Action {
        if matches!(self.overlay, Some(Overlay::Setup(_))) {
            return self.setting_up(key, control);
        }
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
            Some(Overlay::Setup(_)) | None => {}
        }
        Action::Nothing
    }

    /// Opens the first screens at `step`.
    pub fn set_up(&mut self, first: bool, step: SetupStep) -> Action {
        self.overlay = Some(Overlay::Setup(Box::new(Setup::new(
            first,
            step,
            &self.settings,
        ))));
        if step == SetupStep::Model {
            return self.look(false);
        }
        Action::Nothing
    }

    pub(super) fn look(&mut self, rooms: bool) -> Action {
        let what = self.t("looking", "a ver").to_owned();
        let program = self.settings.ai_program.clone();
        self.run(what, Job::Look { program, rooms })
    }

    fn setting_up(&mut self, key: KeyCode, control: bool) -> Action {
        let Some(Overlay::Setup(setup)) = &mut self.overlay else {
            return Action::Nothing;
        };
        let first = setup.first;
        let next = if control && matches!(key, KeyCode::Char('c' | 'd')) {
            if first {
                return self.leave();
            }
            Next::Close
        } else {
            setup.key(key, &mut self.settings)
        };
        match next {
            Next::Stay => {}
            Next::Look { rooms } => return self.look(rooms),
            Next::Close => {
                self.overlay = None;
                self.keep_settings();
            }
            Next::Finish => {
                self.overlay = None;
                self.settings.setup_done = true;
                self.keep_settings();
            }
        }
        Action::Nothing
    }

    pub(super) fn keep_settings(&mut self) {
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
    pub(super) fn type_in(&mut self, key: KeyEvent, control: bool) -> Action {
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

    pub(super) fn arm(&mut self, what: Armed, hint: String) -> Action {
        self.armed = Some((what, Instant::now()));
        self.note(Tone::Error, hint);
        Action::Nothing
    }

    /// Esc: close the menu, then empty the box, then stop the work.
    pub(super) fn escape(&mut self, armed: Option<Armed>) -> Action {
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
    pub(super) fn interrupt(&mut self, armed: Option<Armed>) -> Action {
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

    pub(super) fn stop(&mut self) -> Action {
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
    pub(super) fn leave(&mut self) -> Action {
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
}
