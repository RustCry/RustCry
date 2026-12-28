//! The Findings page: a list moved through with the arrows, and one finding in
//! full.

use super::{Data, Effect, Numbers, Purpose, counts};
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

/// Who found it, so that a suspicion never looks like the result of a tool.
fn found_by_name(theme: Theme, module: &str) -> String {
    if module == rustcry_engine::AI_MODULE {
        theme.t("AI, a suspicion", "IA, suspeita").to_owned()
    } else {
        sanitize(module)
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
        theme.t("Why: the Map tab, view 4.", "Porquê: aba Mapa, vista 4.")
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
}

impl FindingsPage {
    pub fn show(&mut self, id: String) {
        self.open = Some(id);
        self.scroll = 0;
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    /// Scrolls a finding in full, or moves through the list.
    pub fn step(&mut self, up: bool, by: usize, data: &Data) {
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
                KeyCode::Char('1' | 'r') => reject(f),
                KeyCode::Char('2' | 'u') => {
                    // No tool reported what the AI suspects: only it can look again.
                    if f.finding.module == AI_MODULE {
                        return Effect::LookAgain(f.id.clone(), place(f, usize::from(u16::MAX)));
                    }
                    let module = f.finding.module.clone();
                    let what = format!("check {module}");
                    Effect::Start(Job::Check(Some(module)), what)
                }
                KeyCode::Char('3' | 'w') => Effect::WhoUses(f.finding.path.clone()),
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
            None => self.draw_list(frame, area, report, numbers, theme),
        }
    }

    fn draw_list(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        report: &Report,
        numbers: &Numbers,
        theme: Theme,
    ) {
        let width = usize::from(area.width.saturating_sub(3)).max(20);
        let causes: Vec<&Listed> = report.findings.iter().filter(|f| f.id == f.cause).collect();
        let count = |wanted: Group| causes.iter().filter(|f| group(f) == wanted).count();
        let (now, before_now) = counts(report);
        let mut rest = format!(
            "   {} {}   {} {}",
            count(Group::Information),
            theme.t("information", "informação"),
            count(Group::Rejected),
            theme.t("rejected", "rejeitadas"),
        );
        if before_now > 0 {
            rest = format!(
                "   {before_now} {}{rest}",
                theme.t("to be confirmed", "por confirmar")
            );
        }
        let mut head = vec![
            Span::styled(
                format!("{now} {}", theme.t("to look at", "para ver")),
                theme.title(),
            ),
            Span::styled(rest, theme.dim()),
        ];
        if self.filter != Filter::All {
            head.push(Span::styled(
                format!(
                    "   {}: {}",
                    theme.t("showing", "a mostrar"),
                    self.filter.name(theme)
                ),
                theme.colours.yellow(),
            ));
        }
        let [top, rest] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(inset(area));
        frame.render_widget(Paragraph::new(Line::from(head)), top);

        let list = visible(report, self.filter);
        self.picked = self.at(&list);
        self.picked_id = list.get(self.picked).map(|f| f.id.clone());
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut focus = None;
        let mut before = Group::Open;
        for (at, f) in list.iter().enumerate() {
            let here = at == self.picked;
            if group(f) != before {
                before = group(f);
                let title = match before {
                    Group::Information => theme.t("INFORMATION", "INFORMAÇÃO"),
                    _ => theme.t("REJECTED", "REJEITADAS"),
                };
                lines.push(Line::styled(title.to_owned(), theme.dim()));
            }
            let first = lines.len();
            let row = if here {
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
            // Nothing is cut: a long title takes more lines.
            let head = format!("{:>3}  {}", numbers.of(&f.id), " ".repeat(8));
            let title = sanitize_short(&theme.headline(&f.finding), 400);
            for (n, part) in wrap(&title, width.saturating_sub(head.len() + 2))
                .into_iter()
                .enumerate()
            {
                let mut spans = vec![Span::styled(
                    if here && n == 0 {
                        format!("{} ", theme.signs().picked)
                    } else {
                        "  ".to_owned()
                    },
                    theme.strong(),
                )];
                if n == 0 {
                    spans.push(Span::styled(
                        format!("{:>3}  ", numbers.of(&f.id)),
                        theme.dim(),
                    ));
                    spans.push(theme.severity(f.finding.severity));
                    spans.push(Span::raw("  "));
                } else {
                    spans.push(Span::raw(" ".repeat(head.len())));
                }
                spans.push(Span::styled(part, text));
                lines.push(Line::from(spans).style(row));
            }
            let like = report
                .findings
                .iter()
                .filter(|o| o.cause == f.cause)
                .count()
                - 1;
            let mut under = format!(
                "{}{}   {}",
                " ".repeat(head.len() + 2),
                place(f, width.saturating_sub(head.len() + 16)),
                found_by_name(theme, &f.finding.module),
            );
            if like > 0 {
                under.push_str(&format!("   +{like} {}", theme.t("like it", "iguais")));
            }
            if f.stale {
                under.push_str(theme.t("   (to confirm)", "   (por confirmar)"));
            }
            if let Some(opinion) = &f.opinion {
                under.push_str(&format!(
                    "   {}: {}",
                    theme.t("AI", "IA"),
                    reading_of(theme, f, opinion.reading)
                ));
            }
            lines.extend(
                wrap(&under, width + 2)
                    .into_iter()
                    .map(|l| Line::styled(l, theme.dim()).style(row)),
            );
            if here {
                // The line above goes along, so that a heading stays in sight.
                focus = Some(first.saturating_sub(1)..lines.len());
            }
            lines.push(Line::raw(""));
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
            lines.push(Line::raw(""));
        }
        lines.extend(unseen(report, theme, width));
        if self.picked + 1 >= list.len() {
            // What is said after the last one is reached with it.
            focus = focus.map(|f| f.start..lines.len());
        }
        if self.picked == 0 {
            focus = focus.map(|f| 0..f.end);
        }
        scrolled(frame, rest, lines, focus, &mut self.from);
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
        let inner = inset(area);
        let actions = [
            if f.rejected.is_some() {
                theme.t("1  Open it again", "1  Voltar a abrir")
            } else {
                theme.t(
                    "1  Not a problem (asks why)",
                    "1  Não é um problema (pede o motivo)",
                )
            },
            if f.finding.module == AI_MODULE {
                theme.t(
                    "2  Ask the AI to look at it again",
                    "2  Pedir à IA que volte a ver",
                )
            } else {
                theme.t(
                    "2  Check again with this tool",
                    "2  Verificar outra vez com esta ferramenta",
                )
            },
            theme.t("3  Which files use this one", "3  Que ficheiros usam este"),
        ];
        let [text, below] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(4)]).areas(inner);
        frame.render_widget(
            Paragraph::new(
                std::iter::once(Line::raw(""))
                    .chain(
                        actions
                            .iter()
                            .map(|a| Line::styled((*a).to_owned(), theme.title())),
                    )
                    .collect::<Vec<_>>(),
            ),
            below,
        );

        let width = usize::from(text.width.saturating_sub(1)).max(20);
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut title = wrap(
            &sanitize_short(&theme.headline(&f.finding), 600),
            width.saturating_sub(8),
        )
        .into_iter();
        lines.push(Line::from(vec![
            theme.severity(f.finding.severity),
            Span::raw("  "),
            Span::styled(title.next().unwrap_or_default(), theme.title()),
        ]));
        lines.extend(title.map(|t| Line::styled(format!("        {t}"), theme.title())));
        let found_by = format!(
            "{}   {} {}: {}   ({} {})",
            place(f, width.saturating_sub(8)),
            theme.t("found by", "encontrado por"),
            found_by_name(theme, &f.finding.module),
            sanitize_short(&f.finding.rule, 100),
            theme.t("number", "número"),
            numbers.of(&f.id),
        );
        lines.extend(paragraph(&found_by, 8, width, theme.dim()));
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
            lines.extend(paragraph(&said, 8, width, Style::new()));
        }
        if f.stale {
            let why = theme.t(
                "From before, to be confirmed: it does not count as current.",
                "É de antes e está por confirmar: não conta como atual.",
            );
            lines.extend(paragraph(why, 8, width, theme.colours.yellow()));
        }
        if let Some(rejected) = &f.rejected {
            let text = format!(
                "{} {}",
                theme.t("You rejected it:", "Rejeitaste:"),
                rejected.reason
            );
            lines.extend(paragraph(&text, 8, width, theme.colours.yellow()));
        }
        if let Some(note) = &f.note {
            lines.extend(paragraph(
                &theme.reason(note),
                8,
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
