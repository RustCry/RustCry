//! Work for the engine: what is read, what runs and what comes back.

use super::*;

impl App {
    /// The job that reads what the page in front is missing, if it is free.
    pub fn next(&mut self) -> Action {
        // The screens of the setup look at the computer and at nothing else.
        if let Some(Overlay::Setup(setup)) = &mut self.overlay
            && self.queued.is_none()
        {
            let Some(rooms) = setup.wanted.take() else {
                return Action::Nothing;
            };
            let program = self.settings.ai_program.clone();
            let what = self.t("looking", "a ver").to_owned();
            return self.begin(what, Job::Look { program, rooms }, None);
        }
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
        // Its links were dropped by what ran since: nothing would read them.
        if self.data.impact.is_none() && self.data.error.is_none() {
            self.findings.uses = None;
        }
        if let Some((line, question)) = self.next_question.take() {
            // The new turn is followed, not the start of the answer before.
            self.session.reply = None;
            self.session.say(Tone::Typed, &line);
            return self.question(question);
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
    pub(super) fn read_aside(&mut self) -> Action {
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
    pub(super) fn missing(&self) -> Option<(Wanted, Job)> {
        let findings = self.data.report.is_none() && !self.data.unchecked;
        let wanted = match self.tab {
            Tab::Session if findings => Some((Wanted::Findings, Job::Findings)),
            Tab::Findings if findings => Some((Wanted::Findings, Job::Findings)),
            Tab::Findings => self.missing_detail().or_else(|| {
                (self.data.status.is_none() && self.data.report.is_some())
                    .then_some((Wanted::Seen, Job::Seen))
            }),
            Tab::Coverage if findings => Some((Wanted::Findings, Job::Findings)),
            Tab::Coverage if self.data.tools.is_none() => Some((Wanted::Tools, Job::Tools)),
            Tab::Coverage if self.data.map.is_none() => Some((Wanted::Map, Job::Map)),
            Tab::Coverage if self.data.status.is_none() && self.data.report.is_some() => {
                Some((Wanted::Seen, Job::Seen))
            }
            Tab::Notebook if self.data.notebook.is_none() => {
                Some((Wanted::Notebook, Job::Notebook))
            }
            // For the count on the tabs.
            Tab::Notebook if findings => Some((Wanted::Findings, Job::Findings)),
            _ => None,
        };
        wanted.filter(|(what, _)| !self.failed.contains(what))
    }

    pub(super) fn missing_detail(&self) -> Option<(Wanted, Job)> {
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

    pub(super) fn begin(&mut self, what: String, job: Job, wanted: Option<Wanted>) -> Action {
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
    pub(super) fn run(&mut self, what: String, job: Job) -> Action {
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

    pub(super) fn say_busy(&mut self) {
        let text = self.t(
            "Busy: wait for this to finish. Ctrl-C stops a check or the AI.",
            "Ocupado: espera que acabe. Ctrl-C para uma verificação ou a IA.",
        );
        self.note(Tone::Warning, text.to_owned());
    }

    /// What was looked at for the first screens.
    fn looked(&mut self, found: Found) {
        if let Some(Overlay::Setup(setup)) = &mut self.overlay {
            setup.looked(found, &self.settings);
        }
    }

    pub fn receive(&mut self, message: Message) {
        match message {
            Message::Progress(step) => self.progress(step),
            Message::Ai(step) => self.ai_step(&step),
            Message::Approve { why, own, reply } => self.approve(&why, own, reply),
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
    pub(super) fn progress(&mut self, step: Progress) {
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
    pub(super) fn number_all(&mut self, report: &rustcry_engine::Report) {
        for f in crate::console::pages::findings::visible(report, Default::default()) {
            self.numbers.add(&f.id);
        }
    }

    /// The long form names findings by id; here they have numbers too.
    pub(super) fn numbered(&self, text: &str) -> String {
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

    pub(super) fn done(&mut self, outcome: Outcome) {
        let mut outcome = outcome;
        if let Some(found) = outcome.found.take() {
            self.looked(found);
        }
        let ended = self.busy.take();
        if ended.as_ref().is_some_and(|b| b.stale) {
            // It was about the folder left behind.
            return;
        }
        let quiet = ended.as_ref().is_some_and(|b| b.quiet);
        // A warning about the job that ended no longer applies.
        if self.armed.is_none() && !quiet {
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
            self.data.status = None;
        }
        // A check that stops or fails part way has kept what finished.
        let cut_short = outcome.checked.is_none()
            && outcome.error.is_some()
            && ended.as_ref().is_some_and(|b| b.what.starts_with("check"));
        if cut_short {
            (self.data.report, self.data.unchecked) = (None, false);
            (self.data.map, self.data.notebook, self.data.tools) = (None, None, None);
            (self.data.detail, self.data.impact) = (None, None);
            self.data.status = None;
        }
        if let Some(report) = outcome.report {
            // The lines of code shown may be from before the files changed.
            (self.data.detail, self.data.status) = (None, None);
            self.number_all(&report);
            self.data.report = Some(report);
            self.data.unchecked = false;
        }
        if outcome.nothing {
            self.data.report = None;
            self.data.unchecked = true;
        }
        if let Some(status) = outcome.status {
            self.data.status = Some(status);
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
                Lang::Pt => crate::console::words::reason(error),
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
                "install" => (self.data.tools, self.data.map) = (None, None),
                "index" => (self.data.map, self.data.impact) = (None, None),
                "open" => (self.data.map, self.data.notebook) = (None, None),
                _ => {}
            }
        }
        let added = self.session.log.len() - before;
        if !quiet {
            self.session.reply = (added > 0).then_some(added);
        }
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
}
