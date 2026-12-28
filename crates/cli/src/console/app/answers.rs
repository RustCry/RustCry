//! The yes or no questions, which start at "no".

use super::*;

impl App {
    /// Moves what was said, so that what is asked about can be read before the
    /// answer. Says whether `key` is one that does this.
    pub(super) fn read_back(&mut self, key: KeyCode) -> bool {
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
    pub(super) fn still_typing(&mut self) -> bool {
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

    pub(super) fn answer(&mut self, key: KeyCode, control: bool) -> Action {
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
                let program = self.ai_program();
                self.settings.allow_sending(&self.folder, &program);
                if self.settings_file.is_some() {
                    self.keep_settings();
                }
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

    /// The question is asked where it can be answered and read.
    pub(super) fn ask_here(&mut self, question: Question) {
        self.go(Tab::Session);
        self.overlay = None;
        self.ask = Some(Ask {
            question,
            yes: false,
        });
        self.session.scroll = 0;
    }
}
