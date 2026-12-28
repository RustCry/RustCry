//! What a line typed on the session page does.

use super::*;

impl App {
    pub(super) fn enter(&mut self) -> Action {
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
        // A question written while the AI works waits its turn, in sight.
        if let Command::Ask(question) = &command
            && self.next_question.is_none()
            && self.busy.as_ref().is_some_and(|b| b.ai && !b.dropped)
        {
            let said = format!("{} {line}", self.t("  next:", "  a seguir:"));
            self.session.say(Tone::Quiet, &said);
            self.next_question = Some((line, question.clone()));
            self.session.editor.clear();
            return Action::Nothing;
        }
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
            Command::Setup => self.set_up(false, SetupStep::Language),
            Command::Account => self.set_up(false, SetupStep::Ai),
            Command::Model(_) | Command::Effort(_) if self.settings.ai_program.is_empty() => {
                let text = self.t(
                    "No AI is chosen. /account chooses one.",
                    "Não há IA escolhida. Escolhe uma com /account.",
                );
                self.session.say(Tone::Warning, text);
            }
            Command::Model(None) | Command::Effort(None) => {
                self.set_up(false, SetupStep::Model);
            }
            Command::Model(Some(model)) => {
                // `default` goes back to that of the account.
                self.settings.ai_model = if model == "default" {
                    String::new()
                } else {
                    model
                };
                self.said_choice();
            }
            Command::Effort(Some(effort)) => {
                const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
                if effort == "default" {
                    self.settings.ai_effort.clear();
                } else if EFFORTS.contains(&effort.as_str()) {
                    self.settings.ai_effort = effort;
                } else {
                    let text = format!(
                        "{} {}, default",
                        self.t("The efforts are:", "Os esforços são:"),
                        EFFORTS.join(", ")
                    );
                    self.session.say(Tone::Warning, &text);
                    return Action::Nothing;
                }
                self.said_choice();
            }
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
            Command::Map | Command::Tools => self.go(Tab::Coverage),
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

    pub(super) fn job(&self, command: Command) -> Result<Job, String> {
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
    pub(super) fn id_of(&self, which: &str) -> Result<String, String> {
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

    pub(super) fn change_folder(&mut self, path: &str) {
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
                self.coverage = CoveragePage::default();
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

    fn said_choice(&mut self) {
        self.keep_settings();
        let or = |value: &str| match value {
            "" => self.t("that of the account", "o da conta").to_owned(),
            chosen => sanitize_short(chosen, 60),
        };
        let text = format!(
            "{} {} · {} {}",
            self.t("Model:", "Modelo:"),
            or(&self.settings.ai_model),
            self.t("effort:", "esforço:"),
            or(&self.settings.ai_effort),
        );
        self.session.say(Tone::Quiet, &text);
    }
}
