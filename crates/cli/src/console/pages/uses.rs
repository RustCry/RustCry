//! Which files use one file: opened from a finding, on the Findings page.

use super::{Data, Effect, Numbers, findings};
use crate::console::draw::{Theme, middle, paragraph, scrolled, wrap};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    style::Style,
    text::{Line, Span},
};
use rustcry_core::{
    finding::Severity,
    path::RelPath,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{Certainty, Listed, Report};

const JUMP: usize = 5;

/// What Enter does on a line that can be picked.
#[derive(Clone)]
enum Target {
    Finding(String),
    File(RelPath),
}

/// The lines of a view and, among them, those that can be picked.
#[derive(Default)]
struct Drawing {
    lines: Vec<Line<'static>>,
    rows: Vec<(usize, Target)>,
}

impl Drawing {
    fn text(&mut self, text: &str, width: usize, style: Style) {
        self.lines.extend(paragraph(text, 0, width, style));
    }

    fn gap(&mut self) {
        self.lines.push(Line::raw(""));
    }

    /// A line that can be picked: its lead, then its text, wrapped.
    fn row(&mut self, target: Target, lead: Vec<Span<'static>>, text: &str, width: usize) {
        self.rows.push((self.lines.len(), target));
        let used: usize = lead.iter().map(Span::width).sum();
        let mut parts = wrap(text, width.saturating_sub(used).max(12)).into_iter();
        let mut spans = lead;
        spans.push(Span::raw(parts.next().unwrap_or_default()));
        self.lines.push(Line::from(spans));
        self.lines
            .extend(parts.map(|p| Line::raw(format!("{}{p}", " ".repeat(used)))));
    }
}

#[derive(Default)]
pub struct UsesView {
    picked: usize,
    from: usize,
    /// The lines that can be picked, as last drawn.
    rows: Vec<Target>,
}

impl UsesView {
    pub fn step(&mut self, up: bool, by: usize) {
        // What cannot be picked is scrolled through.
        let at = if self.rows.is_empty() {
            &mut self.from
        } else {
            &mut self.picked
        };
        *at = if up {
            at.saturating_sub(by)
        } else {
            at.saturating_add(by)
        };
    }

    pub fn key(&mut self, key: KeyEvent) -> Effect {
        match key.code {
            KeyCode::Up => self.step(true, 1),
            KeyCode::Down => self.step(false, 1),
            KeyCode::PageUp => self.step(true, JUMP),
            KeyCode::PageDown => self.step(false, JUMP),
            KeyCode::Home => (self.picked, self.from) = (0, 0),
            KeyCode::Enter => {
                let at = self.picked.min(self.rows.len().saturating_sub(1));
                return match self.rows.get(at) {
                    Some(Target::Finding(id)) => Effect::Finding(id.clone()),
                    Some(Target::File(path)) => Effect::WhoUses(path.clone()),
                    None => Effect::None,
                };
            }
            _ => {}
        }
        Effect::None
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        data: &Data,
        numbers: &Numbers,
        theme: Theme,
    ) {
        let area = Rect {
            x: area.x + 1,
            width: area.width.saturating_sub(1),
            ..area
        };
        let width = usize::from(area.width.saturating_sub(3)).max(20);
        let mut d = Drawing::default();
        match &data.report {
            Some(report) => build_lines(&mut d, report, data, numbers, theme, width),
            None => d.text(&data.waiting(theme), width, theme.dim()),
        }
        self.rows = d.rows.iter().map(|(_, target)| target.clone()).collect();
        self.picked = self.picked.min(self.rows.len().saturating_sub(1));
        let focus = d.rows.get(self.picked).map(|(line, _)| *line);
        for (at, line) in d.lines.iter_mut().enumerate() {
            let here = Some(at) == focus;
            let mark = if here {
                format!("{} ", theme.signs().picked)
            } else {
                "  ".to_owned()
            };
            line.spans.insert(0, Span::styled(mark, theme.strong()));
            if here {
                *line = std::mem::take(line).style(theme.colours.row());
            }
        }
        // At either end of the list, the page goes to that end.
        let last = self.picked + 1 >= d.rows.len();
        let length = d.lines.len();
        let focus = focus.map(|line| {
            let start = if self.picked == 0 {
                0
            } else {
                line.saturating_sub(1)
            };
            start..if last { length } else { line + 2 }
        });
        scrolled(frame, area, d.lines, focus, &mut self.from);
    }
}

/// The findings that are flaws to deal with now.
fn open(report: &Report) -> impl Iterator<Item = &Listed> {
    findings::visible(report, findings::Filter::All)
        .into_iter()
        .filter(|f| f.rejected.is_none() && !f.stale && f.finding.severity != Severity::Info)
}

fn flaw(d: &mut Drawing, f: &Listed, lead: &str, numbers: &Numbers, theme: Theme, width: usize) {
    let line = f.finding.line.map(|l| format!(":{l} ")).unwrap_or_default();
    let spans = vec![
        Span::styled(lead.to_owned(), theme.dim()),
        theme.severity(f.finding.severity),
        Span::styled(format!(" {:>2} ", numbers.of(&f.id)), theme.dim()),
        Span::styled(line, theme.dim()),
    ];
    let title = sanitize_short(&theme.headline(&f.finding), 200);
    d.row(Target::Finding(f.id.clone()), spans, &title, width);
}

/// Which files use one file, and the flaws in it.
fn build_lines(
    d: &mut Drawing,
    report: &Report,
    data: &Data,
    numbers: &Numbers,
    theme: Theme,
    width: usize,
) {
    let Some((asked, impact)) = &data.impact else {
        d.text(&data.waiting(theme), width, theme.dim());
        return;
    };
    let name = middle(&sanitize(&asked.display()), width.saturating_sub(12));
    d.lines.push(Line::from(vec![
        Span::styled(format!("{} ", theme.signs().bar), theme.strong()),
        Span::styled(name, theme.title()),
    ]));
    let flaws: Vec<&Listed> = open(report).filter(|f| f.finding.path == *asked).collect();
    for f in &flaws {
        flaw(d, f, "    ", numbers, theme, width);
    }
    for file in &impact.affected {
        let indent = "    ".repeat(
            usize::try_from(file.distance.saturating_sub(1))
                .unwrap_or(0)
                .min(8),
        );
        let how = match (file.certainty, file.distance) {
            (Certainty::Possible, _) => theme.t(
                "  (possible: more than one file fits)",
                "  (possível: há mais do que um ficheiro que serve)",
            ),
            (_, 1) => "",
            _ => theme.t("  (through another file)", "  (através de outro ficheiro)"),
        };
        let spans = vec![Span::styled(
            format!("{indent}{} ", theme.signs().last),
            theme.dim(),
        )];
        let text = format!(
            "{}{how}",
            middle(&sanitize(&file.path.display()), width / 2)
        );
        d.row(Target::File(file.path.clone()), spans, &text, width);
    }
    d.gap();
    let known = &impact.known;
    if !known.read_before {
        d.text(
            theme.t(
                "The links between files were never read. In the Session tab type /check (install structure first: /install structure).",
                "As ligações entre ficheiros nunca foram lidas. Na aba Conversa escreve /check (antes: /install structure).",
            ),
            width,
            theme.colours.yellow(),
        );
    } else {
        if impact.affected.is_empty() {
            d.text(
                theme.t(
                    "No file that uses it was found.",
                    "Não se encontrou nenhum ficheiro que o use.",
                ),
                width,
                Style::new(),
            );
        }
        let gaps = known.never_read
            + known.changed_since
            + known.partly
            + known.without_rules
            + known.unread;
        if gaps > 0 {
            let text = format!(
                "{} {gaps} {}",
                theme.t("Incomplete:", "Incompleto:"),
                theme.t(
                    "file(s) were not read, changed since, or are of a kind that is not read. /check reads again.",
                    "ficheiro(s) não foram lidos, mudaram entretanto ou são de um tipo que não se lê. /check volta a ler.",
                )
            );
            d.text(&text, width, theme.colours.yellow());
        }
    }
    d.text(
        theme.t(
            "These are imports: not calls, and not the path data takes. Esc goes back.",
            "Isto são importações: não são chamadas nem o caminho dos dados. Esc volta.",
        ),
        width,
        theme.colours.yellow(),
    );
}
