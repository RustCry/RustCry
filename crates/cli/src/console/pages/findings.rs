//! The Findings page: a list moved through with the arrows, and one finding in
//! full.

use super::{Data, Effect, Numbers, Purpose, counts, uses::UsesView};
use crate::console::{
    draw::{Theme, middle, paragraph, scrolled, wrap},
    worker::Job,
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};
use rustcry_core::{
    finding::Severity,
    map::State,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{AI_MODULE, HIDDEN, HIDDEN_CHANGED, Listed, Reading, Report};

/// How far one page key moves.
const JUMP: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    High,
    Medium,
    Low,
    Information,
    Rejected,
}

/// The AI's reading of a finding, in the language of the screen.
fn reading_of(theme: Theme, item: &Listed, reading: Reading) -> &'static str {
    // A suspicion is only read again after its file changed.
    let again = item.finding.module == rustcry_engine::AI_MODULE;
    match reading {
        Reading::Holds if again => theme.t("still there", "continua lá"),
        Reading::DoesNotHold if again => theme.t("no longer there", "já não está lá"),
        Reading::Holds => theme.t("looks real", "parece real"),
        Reading::DoesNotHold => theme.t("looks like a false alarm", "parece falso alarme"),
        Reading::Unsure => theme.t("not sure", "não sabe dizer"),
    }
}

impl Filter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::High,
            Self::High => Self::Medium,
            Self::Medium => Self::Low,
            Self::Low => Self::Information,
            Self::Information => Self::Rejected,
            Self::Rejected => Self::All,
        }
    }

    fn name(self, theme: Theme) -> &'static str {
        let (en, pt) = match self {
            Self::All => ("all", "todas"),
            Self::High => ("high", "altas"),
            Self::Medium => ("medium", "médias"),
            Self::Low => ("low", "baixas"),
            Self::Information => ("information", "informação"),
            Self::Rejected => ("rejected", "rejeitadas"),
        };
        match theme.lang {
            crate::console::settings::Lang::En => en,
            crate::console::settings::Lang::Pt => pt,
        }
    }
}

/// Which part of the list a finding belongs to.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    /// To deal with.
    Open,
    /// Such as the addresses a program answers.
    Information,
    Rejected,
}

fn group(f: &Listed) -> Group {
    if f.rejected.is_some() {
        Group::Rejected
    } else if f.finding.severity == Severity::Info {
        Group::Information
    } else {
        Group::Open
    }
}

/// What was not looked at is never left unsaid.
pub fn unseen(report: &Report, theme: Theme, width: usize) -> Vec<Line<'static>> {
    let mut partly: Vec<String> = report
        .coverage
        .iter()
        .filter(|c| c.state != State::Complete)
        .map(|c| sanitize(theme.known(&c.label)))
        .collect();
    partly.dedup();
    if partly.is_empty() {
        return Vec::new();
    }
    let text = format!(
        "{} {}. {}",
        theme.t(
            "Not looked at, or only in part:",
            "Por ver, ou visto só em parte:"
        ),
        partly.join(", "),
        theme.t("Why: the Coverage tab.", "Porquê: aba Cobertura.")
    );
    paragraph(&text, 0, width, theme.colours.yellow())
}

/// One finding for each cause, in the order they are listed.
pub fn visible(report: &Report, filter: Filter) -> Vec<&Listed> {
    let mut list: Vec<&Listed> = report
        .findings
        .iter()
        .filter(|f| f.id == f.cause)
        .filter(|f| match filter {
            Filter::All => true,
            Filter::High => group(f) == Group::Open && f.finding.severity == Severity::High,
            Filter::Medium => group(f) == Group::Open && f.finding.severity == Severity::Medium,
            Filter::Low => group(f) == Group::Open && f.finding.severity == Severity::Low,
            Filter::Information => group(f) == Group::Information,
            Filter::Rejected => group(f) == Group::Rejected,
        })
        .collect();
    list.sort_by_key(|f| group(f));
    list
}

/// `file:line`, shortened in the middle when it does not fit.
pub fn place(f: &Listed, room: usize) -> String {
    let line = f.finding.line.map(|l| format!(":{l}")).unwrap_or_default();
    let path = sanitize(&f.finding.path.display());
    format!("{}{line}", middle(&path, room.saturating_sub(line.len())))
}

/// The heading a finding is listed under.
fn heading(f: &Listed, theme: Theme) -> &'static str {
    match (group(f), f.finding.severity) {
        (Group::Rejected, _) => theme.t("REJECTED", "REJEITADAS"),
        (Group::Information, _) | (_, Severity::Info) => theme.t("INFORMATION", "INFORMAÇÃO"),
        (_, Severity::High) => theme.t("HIGH", "ALTA"),
        (_, Severity::Medium) => theme.t("MEDIUM", "MÉDIA"),
        (_, Severity::Low) => theme.t("LOW", "BAIXA"),
    }
}

/// A finding in the list: on one line when it fits, and never cut.
fn row(
    report: &Report,
    f: &Listed,
    numbers: &Numbers,
    theme: Theme,
    width: usize,
    here: bool,
) -> Vec<Line<'static>> {
    const HEAD: usize = 7;
    let like = report
        .findings
        .iter()
        .filter(|o| o.cause == f.cause)
        .count()
        .saturating_sub(1);
    let mut title = sanitize_short(&theme.headline(&f.finding), 400);
    if like > 0 {
        title.push_str(&format!(" (+{like})"));
    }
    let mut marks = String::new();
    if f.finding.module == AI_MODULE {
        marks.push_str(&format!("  {}", theme.t("AI", "IA")));
    }
    if f.stale {
        marks.push_str(theme.t("  (to confirm)", "  (por confirmar)"));
    }
    if let Some(opinion) = &f.opinion {
        marks.push_str(&format!(
            "  {}: {}",
            theme.t("AI", "IA"),
            reading_of(theme, f, opinion.reading)
        ));
    }
    let room = width.saturating_sub(HEAD);
    let under = format!(
        "{}{marks}",
        place(f, room.saturating_sub(marks.chars().count()).max(16))
    );
    let style = if here {
        theme.colours.row()
    } else {
        Style::new()
    };
    let text = if group(f) == Group::Rejected {
        theme.dim()
    } else if here {
        theme.title()
    } else {
        Style::new()
    };
    let one_line = title.chars().count() + 2 + under.chars().count() <= room;
    let parts = if one_line {
        vec![title]
    } else {
        wrap(&title, room)
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (n, part) in parts.into_iter().enumerate() {
        let mut spans = if n == 0 {
            let mark = if here { theme.signs().picked } else { " " };
            vec![
                Span::styled(format!("{mark} "), theme.strong()),
                Span::styled(format!("{:>3}  ", numbers.of(&f.id)), theme.dim()),
            ]
        } else {
            vec![Span::raw(" ".repeat(HEAD))]
        };
        let used = part.chars().count();
        spans.push(Span::styled(part, text));
        if one_line {
            let gap = room.saturating_sub(used + under.chars().count());
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(under.clone(), theme.dim()));
        }
        lines.push(Line::from(spans).style(style));
    }
    if !one_line {
        lines.extend(
            wrap(&under, room).into_iter().map(|l| {
                Line::styled(format!("{}{l}", " ".repeat(HEAD)), theme.dim()).style(style)
            }),
        );
    }
    lines
}

#[derive(Default)]
pub struct FindingsPage {
    pub picked: usize,
    /// The id of the picked one, which stays when the list changes.
    picked_id: Option<String>,
    from: usize,
    pub filter: Filter,
    /// The id of the finding shown in full.
    pub open: Option<String>,
    scroll: usize,
    /// Who uses a file, over the list or the finding.
    pub uses: Option<UsesView>,
}

impl FindingsPage {
    pub fn show(&mut self, id: String) {
        self.open = Some(id);
        self.uses = None;
        self.scroll = 0;
    }

    pub fn close(&mut self) {
        (self.open, self.uses) = (None, None);
    }

    /// Scrolls a finding in full, or moves through the list.
    pub fn step(&mut self, up: bool, by: usize, data: &Data) {
        if let Some(uses) = &mut self.uses {
            uses.step(up, by);
            return;
        }
        if self.open.is_some() {
            self.scroll = if up {
                self.scroll.saturating_sub(by)
            } else {
                self.scroll.saturating_add(by)
            };
            return;
        }
        let Some(report) = &data.report else {
            return;
        };
        let list = visible(report, self.filter);
        let at = self.at(&list);
        self.picked = if up {
            at.saturating_sub(by)
        } else {
            at.saturating_add(by)
        }
        .min(list.len().saturating_sub(1));
        self.picked_id = list.get(self.picked).map(|f| f.id.clone());
    }

    /// Where the picked finding is now.
    fn at(&self, list: &[&Listed]) -> usize {
        self.picked_id
            .as_ref()
            .and_then(|id| list.iter().position(|f| f.id == *id))
            .unwrap_or(self.picked)
            .min(list.len().saturating_sub(1))
    }

    pub fn key(&mut self, key: KeyEvent, data: &Data) -> Effect {
        if let Some(uses) = &mut self.uses {
            if matches!(key.code, KeyCode::Esc | KeyCode::Backspace) {
                self.uses = None;
                return Effect::None;
            }
            return uses.key(key);
        }
        match key.code {
            KeyCode::Up => self.step(true, 1, data),
            KeyCode::Down => self.step(false, 1, data),
            KeyCode::PageUp => self.step(true, JUMP, data),
            KeyCode::PageDown => self.step(false, JUMP, data),
            KeyCode::Home => self.step(true, usize::MAX, data),
            KeyCode::End => self.step(false, usize::MAX, data),
            _ => {}
        }
        let Some(report) = &data.report else {
            return match key.code {
                KeyCode::Char('c') => Effect::Start(Job::Check(None), "check".to_owned()),
                KeyCode::Esc => Effect::Leave,
                _ => Effect::None,
            };
        };
        let opened = self
            .open
            .as_ref()
            .and_then(|id| report.findings.iter().find(|f| f.id == *id));
        if self.open.is_some() {
            let Some(f) = opened else {
                self.open = None;
                return Effect::None;
            };
            return match key.code {
                KeyCode::Char('r') => reject(f),
                KeyCode::Char('a') => ask_about(f),
                KeyCode::Char('u') => Effect::WhoUses(f.finding.path.clone()),
                // No tool reported what the AI suspects: there is none to run.
                KeyCode::Char('c') if f.finding.module != AI_MODULE => {
                    let module = f.finding.module.clone();
                    let what = format!("check {module}");
                    Effect::Start(Job::Check(Some(module)), what)
                }
                KeyCode::Esc | KeyCode::Backspace => {
                    self.open = None;
                    Effect::None
                }
                _ => Effect::None,
            };
        }
        let list = visible(report, self.filter);
        let picked = list.get(self.at(&list));
        match (key.code, picked) {
            (KeyCode::Enter, Some(f)) => {
                self.show(f.id.clone());
                Effect::None
            }
            (KeyCode::Char('r'), Some(f)) => reject(f),
            (KeyCode::Char('a'), Some(f)) => ask_about(f),
            (KeyCode::Char('u'), Some(f)) => Effect::WhoUses(f.finding.path.clone()),
            (KeyCode::Char('f'), _) => {
                self.filter = self.filter.next();
                (self.picked, self.from, self.picked_id) = (0, 0, None);
                Effect::None
            }
            (KeyCode::Char('c'), _) => Effect::Start(Job::Check(None), "check".to_owned()),
            (KeyCode::Esc, _) if self.filter != Filter::All => {
                self.filter = Filter::All;
                Effect::None
            }
            (KeyCode::Esc, _) => Effect::Leave,
            _ => Effect::None,
        }
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        data: &Data,
        numbers: &Numbers,
        theme: Theme,
    ) {
        let width = usize::from(area.width.saturating_sub(3));
        let waiting = data.waiting(theme);
        if let Some(uses) = &mut self.uses {
            uses.draw(frame, area, data, numbers, theme);
            return;
        }
        let Some(report) = &data.report else {
            let text = if data.unchecked {
                theme.t(
                    "Nothing was checked in this folder yet.\n\nPress c to look for flaws. Nothing in the folder is run.",
                    "Ainda nada foi verificado nesta pasta.\n\nCarrega em c para procurar falhas. Nada da pasta é executado.",
                )
            } else {
                waiting.as_str()
            };
            let lines = paragraph(text, 0, width, Style::new());
            frame.render_widget(Paragraph::new(lines), inset(area));
            return;
        };
        match self.open.clone() {
            Some(id) => match report.findings.iter().find(|f| f.id == id) {
                Some(f) => self.draw_one(frame, area, f, report, data, numbers, theme),
                None => self.open = None,
            },
            None => self.draw_list(frame, area, report, data, numbers, theme),
        }
    }

    fn draw_list(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        report: &Report,
        data: &Data,
        numbers: &Numbers,
        theme: Theme,
    ) {
        let width = usize::from(area.width.saturating_sub(3)).max(20);
        let foot = self.summary(report, data, theme, width);
        let [rest, below] = Layout::vertical([
            Constraint::Min(0),
            Constraint::Length(u16::try_from(foot.len()).unwrap_or(u16::MAX)),
        ])
        .areas(inset(area));
        frame.render_widget(Paragraph::new(foot), below);

        let list = visible(report, self.filter);
        self.picked = self.at(&list);
        self.picked_id = list.get(self.picked).map(|f| f.id.clone());
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut focus = None;
        let mut before = None;
        // A list of addresses alone must not read as a list of flaws.
        if self.filter == Filter::All
            && !list.is_empty()
            && list.iter().all(|f| group(f) != Group::Open)
        {
            let text = theme.t(
                "No flaw to look at. This only covers what was looked at.",
                "Nenhuma falha para ver. Isto só vale para o que foi visto.",
            );
            lines.extend(paragraph(text, 0, width, Style::new()));
            lines.push(Line::raw(""));
        }
        for (at, f) in list.iter().enumerate() {
            let here = at == self.picked;
            let heading = heading(f, theme);
            if before != Some(heading) {
                if before.is_some() {
                    lines.push(Line::raw(""));
                }
                before = Some(heading);
                lines.push(Line::styled(heading.to_owned(), theme.dim()));
            }
            let first = lines.len();
            lines.extend(row(report, f, numbers, theme, width, here));
            if here {
                // The line above goes along, so that a heading stays in sight.
                focus = Some(first.saturating_sub(1)..lines.len());
            }
        }
        if list.is_empty() {
            let text = if self.filter == Filter::All {
                theme.t(
                    "Nothing is reported. This only covers what was looked at.",
                    "Nada foi reportado. Isto só vale para o que foi visto.",
                )
            } else {
                theme.t(
                    "Nothing of this kind. Press f for the next.",
                    "Nada deste tipo. Carrega em f para o seguinte.",
                )
            };
            lines.extend(paragraph(text, 0, width, Style::new()));
        }
        let gaps = unseen(report, theme, width);
        if !gaps.is_empty() {
            lines.push(Line::raw(""));
            lines.extend(gaps);
        }
        if self.picked + 1 >= list.len() {
            // What is said after the last one is reached with it.
            focus = focus.map(|f| f.start..lines.len());
        }
        if self.picked == 0 {
            focus = focus.map(|f| 0..f.end);
        }
        scrolled(frame, rest, lines, focus, &mut self.from);
    }

    /// The counts under the list, and how much of the project an AI read.
    fn summary(
        &self,
        report: &Report,
        data: &Data,
        theme: Theme,
        width: usize,
    ) -> Vec<Line<'static>> {
        let causes: Vec<&Listed> = report.findings.iter().filter(|f| f.id == f.cause).collect();
        let count = |wanted: Group| causes.iter().filter(|f| group(f) == wanted).count();
        let (now, before) = counts(report);
        let false_alarms = causes
            .iter()
            .filter(|f| group(f) == Group::Open)
            .filter(|f| {
                f.opinion
                    .as_ref()
                    .is_some_and(|o| o.reading == Reading::DoesNotHold)
            })
            .count();
        let mut parts = vec![format!("{now} {}", theme.t("to look at", "para ver"))];
        if before > 0 {
            parts.push(format!(
                "{before} {}",
                theme.t("to be confirmed", "por confirmar")
            ));
        }
        if false_alarms > 0 {
            parts.push(format!(
                "{false_alarms} {}",
                theme.t(
                    "the AI takes for false alarms",
                    "que a IA acha falso alarme"
                )
            ));
        }
        if count(Group::Information) > 0 {
            parts.push(format!(
                "{} {}",
                count(Group::Information),
                theme.t("information", "informação")
            ));
        }
        parts.push(format!(
            "{} {}",
            count(Group::Rejected),
            theme.t("rejected", "rejeitadas")
        ));
        let mut text = parts.join(" · ");
        if self.filter != Filter::All {
            text = format!(
                "{}: {} · {text}",
                theme.t("showing", "a mostrar"),
                self.filter.name(theme)
            );
        }
        let mut lines = vec![Line::raw("")];
        lines.extend(paragraph(&text, 0, width, theme.title()));
        if let Some(status) = data.status.as_ref().filter(|s| s.routes > 0) {
            let read = format!(
                "{} {} {} {} {}",
                theme.t("The AI read", "A IA leu"),
                status.routes.saturating_sub(status.unread),
                theme.t("of", "de"),
                status.routes,
                theme.t(
                    "files that answer requests.",
                    "ficheiros que respondem a pedidos."
                )
            );
            lines.extend(paragraph(&read, 0, width, theme.dim()));
        }
        lines
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_one(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        f: &Listed,
        report: &Report,
        data: &Data,
        numbers: &Numbers,
        theme: Theme,
    ) {
        let text = inset(area);
        let width = usize::from(text.width.saturating_sub(1)).max(20);
        let mut lines: Vec<Line<'static>> = Vec::new();
        let title = format!(
            "{}  {}",
            numbers.of(&f.id),
            sanitize_short(&theme.headline(&f.finding), 600)
        );
        lines.extend(paragraph(&title, 0, width, theme.title()));
        let severity = match f.finding.severity {
            Severity::High => theme.t("High", "Alta"),
            Severity::Medium => theme.t("Medium", "Média"),
            Severity::Low => theme.t("Low", "Baixa"),
            Severity::Info => theme.t("Information", "Informação"),
        };
        let by = if f.finding.module == AI_MODULE {
            theme
                .t("AI suspicion, not proven", "suspeita da IA, por provar")
                .to_owned()
        } else {
            format!(
                "{} {}: {}",
                theme.t("found by", "encontrado por"),
                sanitize(&f.finding.module),
                sanitize_short(&f.finding.rule, 100)
            )
        };
        let under = format!("{severity} · {by} · {}", place(f, width.saturating_sub(8)));
        lines.extend(paragraph(&under, 0, width, theme.dim()));
        if let Some(opinion) = &f.opinion {
            let said = format!(
                "{} ({}): {}",
                theme.t(
                    "What the AI makes of it, not verified",
                    "O que a IA acha, por confirmar"
                ),
                reading_of(theme, f, opinion.reading),
                sanitize(&opinion.why)
            );
            lines.extend(paragraph(&said, 0, width, Style::new()));
        }
        if f.stale {
            let why = theme.t(
                "From before, to be confirmed: it does not count as current.",
                "É de antes e está por confirmar: não conta como atual.",
            );
            lines.extend(paragraph(why, 0, width, theme.colours.yellow()));
        }
        if let Some(rejected) = &f.rejected {
            let text = format!(
                "{} {}",
                theme.t("You rejected it:", "Rejeitaste:"),
                rejected.reason
            );
            lines.extend(paragraph(&text, 0, width, theme.colours.yellow()));
        }
        if let Some(note) = &f.note {
            lines.extend(paragraph(
                &theme.reason(note),
                0,
                width,
                theme.colours.yellow(),
            ));
        }
        lines.push(Line::raw(""));

        let detail = data.detail.as_ref().filter(|d| d.id == f.id);
        match detail {
            None => lines.push(Line::styled(
                theme.t("Reading…", "A ler…").to_owned(),
                theme.dim(),
            )),
            Some(detail) => match detail.excerpt.as_ref().filter(|e| !e.lines.is_empty()) {
                Some(excerpt) => {
                    let bar = if theme.ascii { '|' } else { '│' };
                    for source in &excerpt.lines {
                        let here = Some(source.number) == f.finding.line;
                        let (number, code, row) = if here {
                            (theme.strong(), theme.title(), theme.colours.row())
                        } else {
                            (theme.dim(), theme.dim(), Style::new())
                        };
                        let room = width.saturating_sub(10);
                        let text = source
                            .text
                            .replace(HIDDEN, theme.known(HIDDEN))
                            .replace(HIDDEN_CHANGED, theme.known(HIDDEN_CHANGED));
                        for (n, part) in wrap(&text, room).into_iter().enumerate() {
                            let head = if n == 0 {
                                format!("{:>6} {bar} ", source.number)
                            } else {
                                format!("       {bar} ")
                            };
                            lines.push(
                                Line::from(vec![
                                    Span::styled(head, number),
                                    Span::styled(part, code),
                                ])
                                .style(row),
                            );
                        }
                    }
                }
                None => {
                    let text = theme.t(
                        "The lines cannot be shown: there is no line number, or the file is gone, too big or not text.",
                        "Não dá para mostrar as linhas: não há número de linha, ou o ficheiro desapareceu, é grande demais ou não é texto.",
                    );
                    lines.extend(paragraph(text, 0, width, theme.dim()));
                }
            },
        }
        if let Some(said) = rustcry_engine::said(&f.finding) {
            let sure = match said.confidence {
                "high" => theme.t("high", "alta"),
                "medium" => theme.t("medium", "média"),
                _ => theme.t("low", "baixa"),
            };
            for (title, text) in [
                (
                    theme.t("What someone could do", "O que se pode fazer com isto"),
                    said.impact,
                ),
                (theme.t("How to confirm", "Como confirmar"), said.confirm),
                (theme.t("What to change", "O que mudar"), said.change),
                (theme.t("Certainty of the AI", "Certeza da IA"), sure),
            ] {
                lines.push(Line::raw(""));
                lines.push(Line::styled(title.to_owned(), theme.title()));
                lines.extend(paragraph(&sanitize(text), 2, width, Style::new()));
            }
        } else if let Some(message) = f
            .finding
            .message
            .as_ref()
            // A tool that gives its message as the title is not repeated.
            .filter(|m| **m != f.finding.title)
        {
            lines.push(Line::raw(""));
            let said = theme.said(message);
            let mut shown: String = said.chars().take(800).collect();
            if shown.len() < said.len() {
                shown.push('…');
            }
            lines.extend(paragraph(&shown, 0, width, Style::new()));
        }
        if let Some(explanation) = detail.and_then(|d| d.explanation.as_ref()) {
            let parts = [
                (theme.t("What it is", "O que é"), &explanation.what),
                (
                    theme.t("Why it matters", "Porque importa"),
                    &explanation.why,
                ),
                (theme.t("How to fix it", "Como corrigir"), &explanation.fix),
                (
                    theme.t("How to confirm", "Como confirmar"),
                    &explanation.confirm,
                ),
            ];
            for (title, text) in parts {
                lines.push(Line::raw(""));
                lines.push(Line::styled(title.to_owned(), theme.title()));
                lines.extend(paragraph(theme.known(text), 2, width, Style::new()));
            }
        }
        let same: Vec<&Listed> = report
            .findings
            .iter()
            .filter(|o| o.cause == f.cause && o.id != f.id)
            .collect();
        if !same.is_empty() {
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                theme
                    .t("Reported also at", "Reportado também em")
                    .to_owned(),
                theme.title(),
            ));
            for o in same {
                let text = format!(
                    "{}   {}",
                    place(o, width.saturating_sub(16)),
                    o.finding.module
                );
                lines.extend(paragraph(&text, 2, width, theme.dim()));
            }
        }
        scrolled(frame, text, lines, None, &mut self.scroll);
    }
}

fn ask_about(f: &Listed) -> Effect {
    Effect::AskAbout {
        id: f.id.clone(),
        place: place(f, usize::from(u16::MAX)),
        suspicion: f.finding.module == AI_MODULE,
    }
}

fn reject(f: &Listed) -> Effect {
    if f.rejected.is_some() {
        Effect::Start(
            Job::Reject {
                id: f.id.clone(),
                why: None,
            },
            "reopen".to_owned(),
        )
    } else {
        Effect::Type(Purpose::Reject(f.id.clone()))
    }
}

fn inset(area: Rect) -> Rect {
    Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    }
}
