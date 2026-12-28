//! The Map page: the same findings drawn four ways. Each view says what it
//! answers and what it does not show.

use super::{Data, Effect, Numbers, findings};
use crate::console::{
    draw::{Theme, middle, paragraph, scrolled, wrap},
    settings::Lang,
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
    path::RelPath,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{Certainty, Listed, Report};
use std::collections::BTreeMap;

/// The first words of a title that is an address the program answers.
const VERBS: [&str; 8] = [
    "GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS", "ANY",
];
const JUMP: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Routes,
    Folders,
    Uses,
    Coverage,
}

const VIEWS: [(View, &str, &str); 4] = [
    (View::Routes, "1 Routes", "1 Rotas"),
    (View::Folders, "2 Folders", "2 Pastas"),
    (View::Uses, "3 Who uses", "3 Quem usa"),
    (View::Coverage, "4 What was seen", "4 O que foi visto"),
];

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
pub struct MapPage {
    pub view: View,
    picked: usize,
    from: usize,
}

impl MapPage {
    pub fn go(&mut self, view: View) {
        self.view = view;
        (self.picked, self.from) = (0, 0);
    }

    pub fn step(&mut self, up: bool, by: usize, data: &Data) {
        // What cannot be picked is scrolled through.
        if self
            .build(data, &Numbers::default(), plain(), 100)
            .rows
            .is_empty()
        {
            self.from = if up {
                self.from.saturating_sub(by)
            } else {
                self.from.saturating_add(by)
            };
            return;
        }
        self.picked = if up {
            self.picked.saturating_sub(by)
        } else {
            self.picked.saturating_add(by)
        };
    }

    /// Returns the effect of a key; `impact` is dropped with Esc.
    pub fn key(&mut self, key: KeyEvent, data: &mut Data) -> Effect {
        match key.code {
            KeyCode::Up => self.step(true, 1, data),
            KeyCode::Down => self.step(false, 1, data),
            KeyCode::PageUp => self.step(true, JUMP, data),
            KeyCode::PageDown => self.step(false, JUMP, data),
            KeyCode::Home => (self.picked, self.from) = (0, 0),
            KeyCode::Char('1') => self.go(View::Routes),
            KeyCode::Char('2') => self.go(View::Folders),
            KeyCode::Char('3') => self.go(View::Uses),
            KeyCode::Char('4') => self.go(View::Coverage),
            KeyCode::Char('c') if data.report.is_none() => {
                return Effect::Start(Job::Check(None), "check".to_owned());
            }
            KeyCode::Esc | KeyCode::Backspace
                if self.view == View::Uses && data.impact.is_some() =>
            {
                data.impact = None;
                (self.picked, self.from) = (0, 0);
            }
            KeyCode::Esc => return Effect::Leave,
            KeyCode::Enter => {
                let drawing = self.build(data, &Numbers::default(), plain(), 100);
                let at = self.picked.min(drawing.rows.len().saturating_sub(1));
                return match drawing.rows.get(at) {
                    Some((_, Target::Finding(id))) => Effect::Finding(id.clone()),
                    Some((_, Target::File(path))) => Effect::WhoUses(path.clone()),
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
        let [top, rest] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(area);
        let mut tabs = Vec::new();
        for (view, en, pt) in VIEWS {
            let name = theme.t(en, pt);
            let (text, style) = if view == self.view {
                (format!("[{name}]"), theme.strong())
            } else {
                (format!(" {name} "), theme.dim())
            };
            tabs.push(Span::styled(text, style));
            tabs.push(Span::raw(" "));
        }
        // On a narrow screen only the numbers and the chosen name fit.
        if tabs.iter().map(Span::width).sum::<usize>() > usize::from(top.width) {
            tabs = VIEWS
                .iter()
                .flat_map(|(view, en, pt)| {
                    let name = theme.t(en, pt);
                    let span = if *view == self.view {
                        Span::styled(format!("[{name}]"), theme.strong())
                    } else {
                        let number = name.split(' ').next().unwrap_or_default();
                        Span::styled(format!(" {number} "), theme.dim())
                    };
                    [span, Span::raw(" ")]
                })
                .collect();
        }
        frame.render_widget(Paragraph::new(Line::from(tabs)), top);

        let width = usize::from(rest.width.saturating_sub(3)).max(20);
        let mut drawing = self.build(data, numbers, theme, width);
        self.picked = self.picked.min(drawing.rows.len().saturating_sub(1));
        let focus = drawing.rows.get(self.picked).map(|(line, _)| *line);
        for (at, line) in drawing.lines.iter_mut().enumerate() {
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
        let last = self.picked + 1 >= drawing.rows.len();
        let length = drawing.lines.len();
        let focus = focus.map(|line| {
            let start = if self.picked == 0 {
                0
            } else {
                line.saturating_sub(1)
            };
            start..if last { length } else { line + 2 }
        });
        scrolled(frame, rest, drawing.lines, focus, &mut self.from);
    }

    fn build(&self, data: &Data, numbers: &Numbers, theme: Theme, width: usize) -> Drawing {
        let mut d = Drawing::default();
        if self.view == View::Coverage {
            coverage(&mut d, data, theme, width);
            return d;
        }
        let waiting = data.waiting(theme);
        let Some(report) = &data.report else {
            let text = if data.unchecked {
                theme.t(
                    "Nothing was checked in this folder yet. Press c to look for flaws.",
                    "Ainda nada foi verificado nesta pasta. Carrega em c para procurar falhas.",
                )
            } else {
                &waiting
            };
            d.text(text, width, Style::new());
            return d;
        };
        match self.view {
            View::Routes => routes(&mut d, report, numbers, theme, width),
            View::Folders => folders(&mut d, report, data, theme, width),
            View::Uses => uses(&mut d, report, data, numbers, theme, width),
            View::Coverage => {}
        }
        if self.view != View::Coverage {
            d.gap();
            let before = report.findings.iter().filter(|f| f.stale).count();
            if before > 0 {
                let text = format!(
                    "{before} {}",
                    theme.t(
                        "from before, to be confirmed, are not drawn here: see Findings.",
                        "de antes, por confirmar, não aparecem aqui: vê as Falhas.",
                    )
                );
                d.text(&text, width, theme.colours.yellow());
            }
            d.lines.extend(findings::unseen(report, theme, width));
        }
        d
    }
}

/// A theme for when only which lines can be picked matters.
fn plain() -> Theme {
    Theme {
        colours: crate::console::art::Colours::None,
        lang: Lang::En,
        ascii: true,
    }
}

/// The findings that are flaws to deal with now.
fn open(report: &Report) -> impl Iterator<Item = &Listed> {
    findings::visible(report, findings::Filter::All)
        .into_iter()
        .filter(|f| f.rejected.is_none() && !f.stale && f.finding.severity != Severity::Info)
}

/// What can be said of an empty list of flaws.
fn nothing(report: &Report, theme: Theme) -> &'static str {
    if report.coverage.iter().all(|c| c.state == State::Complete) {
        theme.t("No flaw is left to deal with.", "Nenhuma falha por tratar.")
    } else {
        theme.t(
            "No flaw is listed, and not everything was looked at.",
            "Não há falhas na lista, e nem tudo foi visto.",
        )
    }
}

/// Method and address, when the finding is an address the program answers.
fn route(f: &Listed) -> Option<(&str, &str)> {
    if f.finding.severity != Severity::Info {
        return None;
    }
    let title = f.finding.title.as_str();
    let (verb, rest) = title.split_once(' ')?;
    VERBS.contains(&verb).then_some((verb, rest))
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

/// What can be asked of the program, and what was reported in the files that
/// answer.
fn routes(d: &mut Drawing, report: &Report, numbers: &Numbers, theme: Theme, width: usize) {
    d.text(
        theme.t(
            "What can be asked of the program, and the flaws in the files that answer",
            "O que se pode pedir ao programa, e as falhas nos ficheiros que respondem",
        ),
        width,
        theme.title(),
    );
    d.gap();
    let routes: Vec<&Listed> = report
        .findings
        .iter()
        .filter(|f| route(f).is_some())
        .collect();
    let flaws: Vec<&Listed> = open(report).collect();
    // Grouped by file: a flaw under one address would say that the request
    // reaches it, which is not known, and would be drawn once for each.
    let mut answering: BTreeMap<&RelPath, Vec<&Listed>> = BTreeMap::new();
    for f in &routes {
        answering.entry(&f.finding.path).or_default().push(f);
    }
    for (path, addresses) in &answering {
        for f in addresses {
            let Some((verb, rest)) = route(f) else {
                continue;
            };
            let spans = vec![
                Span::styled(format!("{verb} "), theme.strong()),
                Span::styled(format!("{}  ", sanitize_short(rest, 200)), theme.title()),
            ];
            let place = findings::place(f, width.saturating_sub(8));
            d.row(Target::Finding(f.id.clone()), spans, &place, width);
        }
        let here: Vec<&&Listed> = flaws.iter().filter(|x| x.finding.path == **path).collect();
        let said = if here.is_empty() {
            theme.t(
                "nothing reported in this file",
                "nada reportado neste ficheiro",
            )
        } else {
            theme.t("reported in the same file:", "reportado no mesmo ficheiro:")
        };
        d.lines.push(Line::styled(format!("  {said}"), theme.dim()));
        for (at, x) in here.iter().enumerate() {
            let sign = if at + 1 == here.len() {
                theme.signs().last
            } else {
                theme.signs().branch
            };
            flaw(d, x, &format!("  {sign} "), numbers, theme, width);
        }
        d.gap();
    }
    if routes.is_empty() {
        d.text(
            theme.t(
                "No address is listed. That does not show the program answers none.",
                "Não há endereços na lista. Isso não mostra que o programa não responde a nenhum.",
            ),
            width,
            Style::new(),
        );
        d.gap();
    }
    // The rest, by file, so that nothing is left out of the picture.
    let mut others: BTreeMap<&RelPath, Vec<&Listed>> = BTreeMap::new();
    for f in &flaws {
        if !answering.contains_key(&f.finding.path) {
            others.entry(&f.finding.path).or_default().push(f);
        }
    }
    if !others.is_empty() {
        d.lines.push(Line::styled(
            theme
                .t(
                    "Files with no known address",
                    "Ficheiros sem endereço conhecido",
                )
                .to_owned(),
            theme.title(),
        ));
        for (path, list) in others {
            d.lines
                .push(Line::raw(middle(&sanitize(&path.display()), width)));
            for (at, f) in list.iter().enumerate() {
                let sign = if at + 1 == list.len() {
                    theme.signs().last
                } else {
                    theme.signs().branch
                };
                flaw(d, f, &format!("  {sign} "), numbers, theme, width);
            }
        }
        d.gap();
    }
    d.text(
        theme.t(
            "Only the addresses the tool recognises. Being in the same file does not prove a request reaches the flaw.",
            "Só os endereços que a ferramenta reconhece. Estar no mesmo ficheiro não prova que um pedido chega à falha.",
        ),
        width,
        theme.colours.yellow(),
    );
}

#[derive(Default)]
struct Node {
    children: BTreeMap<Vec<u8>, Node>,
    /// Flaws in this file or under this folder, and the worst of them.
    flaws: usize,
    /// How many of them are high, medium and low.
    by_weight: [usize; 3],
    /// The first of them.
    first: Option<String>,
    files: u64,
    is_file: bool,
}

impl Node {
    fn count(&mut self, f: &Listed) {
        self.flaws += 1;
        let [high, medium, low] = &mut self.by_weight;
        match f.finding.severity {
            Severity::High => *high += 1,
            Severity::Medium => *medium += 1,
            _ => *low += 1,
        }
        self.first.get_or_insert_with(|| f.id.clone());
    }
}

fn folders(d: &mut Drawing, report: &Report, data: &Data, theme: Theme, width: usize) {
    d.text(
        theme.t(
            "Where the flaws are, folder by folder",
            "Onde estão as falhas, pasta a pasta",
        ),
        width,
        theme.title(),
    );
    d.gap();
    let mut root = Node::default();
    // The folders at the top, also those with nothing reported.
    for area in data.map.iter().flat_map(|m| &m.map.areas) {
        if !area.path.as_bytes().is_empty() {
            let node = root
                .children
                .entry(area.path.as_bytes().to_vec())
                .or_default();
            node.files = area.files;
        }
    }
    for f in open(report) {
        root.count(f);
        let mut node = &mut root;
        let mut parts = f.finding.path.as_bytes().split(|b| *b == b'/').peekable();
        while let Some(part) = parts.next() {
            node = node.children.entry(part.to_vec()).or_default();
            node.count(f);
            node.is_file = parts.peek().is_none();
        }
    }
    let name_width = (width / 2).clamp(16, 44);
    tree(d, &root, "", name_width, theme);
    if root.flaws == 0 {
        d.text(nothing(report, theme), width, Style::new());
    }
    d.gap();
    d.text(
        theme.t(
            "A dot means no tool reported anything there, not that it is safe. Third-party and generated folders are not listed.",
            "Um ponto quer dizer que nenhuma ferramenta avisou ali, não que é seguro. Pastas de terceiros e geradas não aparecem.",
        ),
        width,
        theme.colours.yellow(),
    );
}

fn tree(d: &mut Drawing, node: &Node, indent: &str, name_width: usize, theme: Theme) {
    let count = node.children.len();
    for (at, (name, child)) in node.children.iter().enumerate() {
        let last = at + 1 == count;
        let sign = if last {
            theme.signs().last
        } else {
            theme.signs().branch
        };
        let mut shown = sanitize(&String::from_utf8_lossy(name));
        // Folders that only hold a folder are one row: their counts are the same.
        let mut child = child;
        while !child.is_file && child.children.len() == 1 {
            let Some((name, under)) = child.children.iter().next() else {
                break;
            };
            if under.is_file {
                break;
            }
            shown.push('/');
            shown.push_str(&sanitize(&String::from_utf8_lossy(name)));
            child = under;
        }
        if !child.is_file {
            shown.push('/');
        }
        let lead = format!("{indent}{sign} ");
        let room = name_width.saturating_sub(lead.chars().count()).max(8);
        let shown = middle(&shown, room);
        let pad = " ".repeat(room.saturating_sub(shown.chars().count()) + 1);
        let mut spans = vec![
            Span::styled(lead, theme.dim()),
            Span::raw(shown),
            Span::raw(pad),
        ];
        if child.flaws == 0 {
            spans.push(Span::styled(
                if theme.ascii { "." } else { "·" },
                theme.dim(),
            ));
        }
        for (count, weight) in
            child
                .by_weight
                .iter()
                .zip([Severity::High, Severity::Medium, Severity::Low])
        {
            if *count > 0 {
                let label = theme.severity(weight);
                spans.push(Span::styled(
                    format!("{count} {}  ", label.content.trim_end()),
                    label.style,
                ));
            }
        }
        if let Some(id) = child.first.clone().filter(|_| child.is_file) {
            d.rows.push((d.lines.len(), Target::Finding(id)));
        }
        d.lines.push(Line::from(spans));
        let next = format!(
            "{indent}{}",
            if last {
                "    "
            } else if theme.ascii {
                "|   "
            } else {
                "│   "
            }
        );
        tree(d, child, &next, name_width, theme);
    }
}

/// Which files use a file that has a flaw.
fn uses(
    d: &mut Drawing,
    report: &Report,
    data: &Data,
    numbers: &Numbers,
    theme: Theme,
    width: usize,
) {
    let Some((asked, impact)) = &data.impact else {
        d.text(
            theme.t(
                "Pick a file with a flaw to see which files use it",
                "Escolhe um ficheiro com falhas para ver que ficheiros o usam",
            ),
            width,
            theme.title(),
        );
        d.gap();
        let mut files: BTreeMap<&RelPath, usize> = BTreeMap::new();
        for f in open(report) {
            *files.entry(&f.finding.path).or_default() += 1;
        }
        if files.is_empty() {
            d.text(nothing(report, theme), width, Style::new());
        }
        for (path, count) in files {
            let spans = vec![Span::styled(format!("{count:>3}  "), theme.strong())];
            let name = middle(&sanitize(&path.display()), width.saturating_sub(8));
            d.row(Target::File(path.clone()), spans, &name, width);
        }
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

fn coverage(d: &mut Drawing, data: &Data, theme: Theme, width: usize) {
    d.text(
        theme.t(
            "What was looked at and what was not",
            "O que foi visto e o que não foi",
        ),
        width,
        theme.title(),
    );
    d.gap();
    let Some(map) = &data.map else {
        d.text(&data.waiting(theme), width, theme.dim());
        return;
    };
    for c in &map.map.coverage {
        let (sign, word, style) = match c.state {
            State::Complete => (
                theme.signs().done,
                theme.t("done", "feito"),
                theme.colours.green(),
            ),
            State::Partial => ("~", theme.t("in part", "em parte"), theme.colours.yellow()),
            State::NotRun => ("-", theme.t("not done", "por fazer"), theme.colours.red()),
            State::Unavailable => ("-", theme.t("not possible", "sem como"), theme.dim()),
        };
        d.lines.push(Line::from(vec![
            Span::styled(format!("{sign} {word:<13}"), style),
            Span::styled(sanitize(theme.known(&c.label)), theme.title()),
        ]));
        d.lines
            .extend(paragraph(&theme.reason(&c.reason), 4, width, theme.dim()));
    }
    d.gap();
    let files: u64 = map.map.areas.iter().map(|a| a.files).sum();
    let text = format!(
        "{} {files} {} {} {}.",
        theme.t("The project has", "O projeto tem"),
        theme.t("files of its own in", "ficheiros seus em"),
        map.map.areas.len(),
        theme.t("places", "sítios")
    );
    d.text(&text, width, Style::new());
}
