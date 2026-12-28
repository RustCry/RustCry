//! The conversation with the AI.

use super::*;

impl App {
    pub(super) fn thinking(&self) -> String {
        self.t("the AI is thinking", "a IA está a pensar")
            .to_owned()
    }

    /// Puts a question to the AI, warning first what leaves the machine.
    pub(super) fn question(&mut self, question: String) -> Action {
        let program = self.ai_program();
        if program.is_empty() {
            let text = self.t(
                "No AI is chosen, so nothing was sent. /account chooses one.",
                "Não há IA escolhida, por isso nada saiu. Escolhe uma com /account.",
            );
            self.session.say(Tone::Warning, text);
            return Action::Nothing;
        }
        if self.settings.may_send(&self.folder, &program) {
            return self.ask_ai(question);
        }
        self.warn_before_sending();
        self.ask = Some(Ask {
            question: Question::Send(question),
            yes: false,
        });
        Action::Nothing
    }

    pub(super) fn ask_ai(&mut self, question: String) -> Action {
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
    pub(super) fn warn_before_sending(&mut self) {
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
        let kept = self.t(
            "  Your yes is remembered for this folder and this AI, also after you leave. rustcry forget takes it back.",
            "  O teu sim fica guardado para esta pasta e esta IA, mesmo depois de saíres. rustcry forget retira-o.",
        );
        self.session.say(Tone::Plain, kept);
        let program = self.ai_program();
        let account = format!(
            "  {} {}",
            self.t("Program and account:", "Programa e conta:"),
            sanitize_short(&program, 80)
        );
        self.session.say(Tone::Quiet, &account);
    }

    /// The program of the AI that will be run.
    pub(in crate::console) fn ai_program(&self) -> String {
        let chosen = &self.settings.ai_program;
        // No AI was chosen, whatever the environment names.
        if chosen.is_empty() {
            return String::new();
        }
        let variable = rustcry_agent::adapter(chosen).variable;
        std::env::var(variable)
            .ok()
            .filter(|named| !named.is_empty())
            .unwrap_or_else(|| chosen.clone())
    }

    /// Ends the conversation with the AI: the next question starts a new one.
    pub(super) fn end_conversation(&mut self) {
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
    pub(super) fn listening(&self) -> bool {
        self.busy.as_ref().is_some_and(|b| b.ai && !b.dropped)
    }

    pub(super) fn ai_step(&mut self, step: &Step) {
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

    /// Which model answered and what it took.
    fn spent(&self, model: &str, used: Option<rustcry_agent::Usage>) -> String {
        let mut line = format!("  {}", sanitize_short(model, 60));
        if !self.settings.ai_effort.is_empty() {
            let effort = sanitize_short(&self.settings.ai_effort, 20);
            line.push_str(&format!(" · {} {effort}", self.t("effort", "esforço")));
        }
        let Some(used) = used else {
            return line;
        };
        let thousands = |n: u64| format!("{}k", n.div_ceil(1000));
        line.push_str(&format!(
            " · {} {} tokens · {} {}",
            self.t("read", "leu"),
            thousands(used.input),
            self.t("wrote", "escreveu"),
            thousands(used.output),
        ));
        if let Some((held, window)) = used.context.filter(|(_, window)| *window > 0) {
            let part = held.saturating_mul(100) / window;
            line.push_str(&match self.settings.language {
                Lang::En => format!(" · conversation {part}% full"),
                Lang::Pt => format!(" · conversa {part}% cheia"),
            });
        }
        line
    }

    /// The AI asks for a check: the person is asked, starting at "no".
    pub(super) fn approve(&mut self, why: &str, own: bool, reply: mpsc::Sender<bool>) {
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
        if self.settings.ai_may_check && !own {
            let _ = reply.send(true);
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
    pub(super) fn answered(&mut self, busy: &Busy, outcome: Outcome) {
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
        // It may have kept a note, a suspicion or what it makes of a finding,
        // or had the project checked. What is being read may be from before.
        self.data.notebook = None;
        (self.data.report, self.data.unchecked) = (None, false);
        (self.data.detail, self.data.status) = (None, None);
        if let Some(read) = &mut self.aside {
            read.stale = true;
        }
        if busy.checked {
            (self.data.map, self.data.tools) = (None, None);
            self.data.impact = None;
            self.failed.clear();
        }
        // Nothing more is sent after a stop or a failure, even when the answer
        // was already on its way: the line goes back to the box, or else stays
        // in the history for the arrows to bring back.
        let stopped = busy.stop.load(Ordering::SeqCst);
        if (stopped || busy.dropped || outcome.stopped || outcome.error.is_some())
            && let Some((line, _)) = self.next_question.take()
        {
            if self.session.editor.is_empty() {
                self.session.editor.set(&line);
            } else {
                self.session.remember(&line);
            }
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
            if let Some((model, used)) = &outcome.used {
                let line = self.spent(model, *used);
                self.session.say(Tone::Quiet, &line);
            }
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
}
