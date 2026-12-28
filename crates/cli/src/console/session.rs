//! The Session page: what was asked and answered, and the box to type in.

use super::{
    art,
    command::{self, Spec},
    draw::{Theme, wrap},
    editor::{Editor, Laid},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};
use rustcry_core::{finding::Severity, text::sanitize};

/// Most lines kept on the screen's history.
const KEPT: usize = 5_000;
/// How far one page key scrolls, and one step of the mouse wheel.
const PAGE: usize = 10;
const WHEEL: usize = 3;

/// What a line of the history is, which gives it its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// What the person typed, which begins a turn.
    Typed,
    /// Where the answer of the AI begins.
    Answer,
    /// Which tools ran in this turn, one mark each, changed in place.
    Tools,
    /// How much the AI read in this turn, changed in place.
    Reading,
    /// Something the AI suspects, ending in two spaces and where it is.
    Found(Severity),
    /// One step of the work, shown only when asked for.
    Detail,
    Plain,
    /// What the AI wrote. Every row of it is marked.
    Ai,
    /// What is happening.
    Quiet,
    Good,
    Warning,
    Error,
}

pub struct Session {
    pub log: Vec<(Tone, String)>,
    /// How many lines the person has sent.
    pub typed: usize,
    /// Whether every step of the work is shown.
    pub detail: bool,
    /// Lines added since the screen was last drawn, so that it can stay where
    /// the person scrolled to.
    appended: usize,
    pub editor: Editor,
    history: Vec<String>,
    recalled: Option<usize>,
    /// What was being typed before going through earlier commands.
    draft: String,
    /// The answer of the AI while it is being written: its finished lines and
    /// the one still coming. They give way to the whole answer at the end.
    pub live: Vec<String>,
    pub writing: String,
    /// Lines scrolled up from the end.
    pub scroll: usize,
    /// Lines at the end of the history that are one reply, to be read from its
    /// first line when it does not fit.
    pub reply: Option<usize>,
    /// How wide the box was when last drawn.
    width: usize,
    /// The command picked in the menu.
    pub picked: usize,
    pub menu_closed: bool,
    /// What is out of sight above and below, as last drawn.
    pub above: bool,
    pub below: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            log: Vec::new(),
            typed: 0,
            detail: false,
            appended: 0,
            editor: Editor::default(),
            history: Vec::new(),
            recalled: None,
            draft: String::new(),
            live: Vec::new(),
            writing: String::new(),
            scroll: 0,
            reply: None,
            width: 80,
            picked: 0,
            menu_closed: false,
            above: false,
            below: false,
        }
    }
}

impl Session {
    /// Adds text to the history. Each line is made safe to print, so that
    /// nothing read from a project or a tool can command the terminal.
    pub fn say(&mut self, tone: Tone, text: &str) {
        let before = self.log.len();
        self.log.extend(
            text.trim_end()
                .lines()
                .map(|line| (tone, sanitize(&line.replace('\t', "    ")))),
        );
        self.appended += self.log.len() - before;
        let extra = self.log.len().saturating_sub(KEPT);
        self.log.drain(..extra);
        self.appended = self.appended.min(self.log.len());
    }

    /// The line of this kind in the turn that runs, if there is one.
    pub fn of_turn(&self, tone: Tone) -> Option<usize> {
        self.log
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, (t, _))| *t != Tone::Typed)
            .find(|(_, (t, _))| *t == tone)
            .map(|(at, _)| at)
    }

    /// Writes the only line of this kind of the turn that runs.
    pub fn keep(&mut self, tone: Tone, text: &str) {
        match self.of_turn(tone) {
            Some(at) => self.replace(at, tone, text),
            None => self.say(tone, text),
        }
    }

    /// Writes over a line said before.
    pub fn replace(&mut self, at: usize, tone: Tone, text: &str) {
        if let Some(line) = self.log.get_mut(at) {
            *line = (tone, sanitize(text));
        }
    }

    pub fn clear(&mut self) {
        self.log.clear();
        self.appended = 0;
        self.scroll = 0;
    }

    /// The commands offered under the box.
    pub fn menu(&self) -> Vec<&'static Spec> {
        if self.menu_closed {
            return Vec::new();
        }
        command::matching(&self.editor.text())
    }

    pub fn wheel(&mut self, up: bool) {
        self.scroll = if up {
            self.scroll.saturating_add(WHEEL)
        } else {
            self.scroll.saturating_sub(WHEEL)
        };
    }

    /// The text is no longer what was offered or recalled.
    pub fn changed(&mut self) {
        self.picked = 0;
        self.menu_closed = false;
        // Changing an earlier command must not cost what was being typed.
        if self.recalled.take().is_some() {
            let draft = std::mem::take(&mut self.draft);
            self.remember(&draft);
        }
    }

    /// The keys that write, move and go through earlier commands.
    pub fn key(&mut self, key: KeyEvent) {
        let before = self.editor.text();
        match key.code {
            KeyCode::Home if self.editor.is_empty() => self.scroll = usize::MAX,
            KeyCode::End if self.editor.at_end() => self.scroll = 0,
            KeyCode::PageUp => self.scroll = self.scroll.saturating_add(PAGE),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(PAGE),
            KeyCode::Up => {
                if !self.editor.key(key, self.width) {
                    self.older();
                }
            }
            KeyCode::Down => {
                if !self.editor.key(key, self.width) {
                    self.newer();
                }
            }
            _ => {
                self.editor.key(key, self.width);
            }
        }
        // Going through earlier commands changes the text and is not typing.
        if !matches!(key.code, KeyCode::Up | KeyCode::Down) && self.editor.text() != before {
            self.changed();
        }
    }

    fn older(&mut self) {
        let at = match self.recalled {
            None => {
                let Some(last) = self.history.len().checked_sub(1) else {
                    return;
                };
                self.draft = self.editor.text();
                last
            }
            Some(at) => at.saturating_sub(1),
        };
        self.recall(Some(at));
    }

    fn newer(&mut self) {
        if let Some(at) = self.recalled {
            self.recall((at + 1 < self.history.len()).then_some(at + 1));
        }
    }

    /// Shows an earlier command, or what was being typed when past the last one.
    fn recall(&mut self, at: Option<usize>) {
        let line = match at {
            Some(at) => self.history.get(at).cloned().unwrap_or_default(),
            None => std::mem::take(&mut self.draft),
        };
        self.editor.set(&line);
        self.recalled = at;
        // The arrows keep going through the history, not through the menu.
        self.menu_closed = at.is_some();
        self.picked = 0;
    }

    /// Empties the box, keeping the text within reach of the Up key.
    pub fn discard(&mut self) {
        let text = self.editor.text();
        self.remember(&text);
        self.editor.clear();
        self.changed();
    }

    pub(super) fn remember(&mut self, line: &str) {
        if !line.trim().is_empty() && self.history.last().map(String::as_str) != Some(line) {
            self.history.push(line.to_owned());
        }
    }

    /// Takes the line out of the box and writes it above, as done.
    pub fn submit(&mut self, line: &str) {
        self.remember(line);
        self.editor.clear();
        self.changed();
        self.typed += 1;
        self.say(Tone::Typed, line);
        self.scroll = 0;
    }

    /// The box as it will be drawn in this width.
    pub fn lay(&mut self, width: u16) -> Laid {
        self.width = usize::from(width.saturating_sub(4)).max(1);
        self.editor.laid(self.width)
    }

    /// The history above the box, or the first screen.
    pub fn draw(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        found: (usize, usize),
        logo: bool,
        reveal: Option<usize>,
        theme: Theme,
    ) {
        if self.log.is_empty() {
            (self.above, self.below) = (false, false);
            welcome(frame, area, found, logo, reveal, theme);
        } else {
            self.history(frame, area, theme);
        }
    }

    fn history(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let area = inset(area);
        let height = usize::from(area.height);
        let width = usize::from(area.width);
        // What follows the first thing the person typed hangs from a line.
        let first = self.log.iter().position(|(t, _)| *t == Tone::Typed);
        let detail = self.detail;
        let split = |at: usize, tone: Tone, text: &str| {
            let under = first.is_some_and(|first| at > first);
            let mut rows = turn(tone, text, under, at > 0, detail, width, theme);
            // What was suspected stands apart from the steps and from what follows.
            let found = |t: &Tone| matches!(t, Tone::Found(_));
            let before = at.checked_sub(1).and_then(|at| self.log.get(at));
            if before.is_some_and(|(before, _)| found(before) != found(&tone))
                && !matches!(tone, Tone::Typed | Tone::Answer | Tone::Detail)
            {
                let faint = theme.dim().add_modifier(Modifier::DIM);
                let bar = if theme.ascii { "  |" } else { "  │" };
                rows.insert(0, Line::from(Span::styled(bar, faint)));
            }
            rows
        };
        let tall = |lines: &[(Tone, String)], last: usize| -> usize {
            lines
                .iter()
                .enumerate()
                .rev()
                .take(last)
                .map(|(at, (tone, text))| split(at, *tone, text).len())
                .sum()
        };
        // Someone reading further up stays there when more arrives.
        if self.scroll > 0 {
            self.scroll = self.scroll.saturating_add(tall(&self.log, self.appended));
        }
        self.appended = 0;
        // A reply that does not fit is read from its first line.
        if let Some(reply) = self.reply.take().filter(|_| self.scroll == 0) {
            self.scroll = tall(&self.log, reply).saturating_sub(height);
        }
        // One line more than is shown says whether there is more above.
        let wanted = height.saturating_add(self.scroll).saturating_add(1);
        let mut lines: Vec<Line<'static>> = Vec::new();
        // What is being written sits under the history. Someone reading
        // further up is not moved by it.
        if self.scroll == 0 {
            let coming = self.live.iter().chain(Some(&self.writing));
            for text in coming.rev().filter(|t| !t.is_empty()) {
                lines.extend(
                    turn(Tone::Ai, text, true, true, detail, width, theme)
                        .into_iter()
                        .rev(),
                );
                if lines.len() >= wanted {
                    break;
                }
            }
        }
        // Only the end is wrapped, so a long history costs nothing.
        for (at, (tone, text)) in self.log.iter().enumerate().rev() {
            lines.extend(split(at, *tone, text).into_iter().rev());
            if lines.len() >= wanted {
                break;
            }
        }
        self.scroll = self.scroll.min(lines.len().saturating_sub(height));
        self.above = lines.len() > height.saturating_add(self.scroll);
        self.below = self.scroll > 0;
        let mut shown: Vec<_> = lines.into_iter().skip(self.scroll).take(height).collect();
        shown.reverse();
        let top = area.height
            - u16::try_from(shown.len())
                .unwrap_or(u16::MAX)
                .min(area.height);
        frame.render_widget(
            Paragraph::new(shown),
            Rect {
                y: area.y + top,
                height: area.height - top,
                ..area
            },
        );
    }

    /// The box, between two rules, with the cursor in it.
    pub fn prompt(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        laid: &Laid,
        cursor: bool,
        theme: Theme,
    ) {
        boxed(frame, area, "", laid, cursor, theme);
        if self.editor.is_empty() {
            let inside = Rect {
                x: area.x + 4,
                y: area.y + 1,
                width: area.width.saturating_sub(5),
                height: 1.min(area.height.saturating_sub(1)),
            };
            frame.render_widget(
                Paragraph::new(theme.t(
                    "ask the AI, or / to see the commands",
                    "pergunta à IA, ou / para os comandos",
                ))
                .style(theme.dim()),
                inside,
            );
        }
    }

    /// The commands that fit what is typed, with the picked one marked.
    pub fn offered(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let menu = self.menu();
        let height = usize::from(area.height);
        let picked = self.picked.min(menu.len().saturating_sub(1));
        let from = (picked + 1).saturating_sub(height);
        let lines: Vec<Line<'static>> = menu
            .iter()
            .enumerate()
            .skip(from)
            .take(height)
            .map(|(at, c)| {
                let here = at == picked;
                let (name, help, row) = if here {
                    (theme.strong(), Style::new(), theme.colours.row())
                } else {
                    (Style::new(), theme.dim(), Style::new())
                };
                Line::from(vec![
                    Span::styled(if here { " > " } else { "   " }, name),
                    Span::styled(format!("/{:<10}", c.name), name),
                    Span::styled(c.help(theme.lang).to_owned(), help),
                ])
                .style(row)
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), area);
    }
}

/// Longest row of text in the history: a longer one is hard to read.
const WIDEST: usize = 100;
/// The column where what was suspected says its file.
const WHERE: usize = 56;

/// The rows of one line of the history. `under` hangs them from the line of
/// their turn, and `spaced` leaves a gap before a new turn.
fn turn(
    tone: Tone,
    text: &str,
    under: bool,
    spaced: bool,
    detail: bool,
    width: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let ascii = theme.ascii;
    let width = width.min(WIDEST);
    let faint = theme.dim().add_modifier(Modifier::DIM);
    let gutter = || Span::styled(if ascii { "  |  " } else { "  │  " }, faint);
    let node = |sign: &'static str, style: Style| vec![Span::raw("  "), Span::styled(sign, style)];
    match tone {
        Tone::Detail if !detail => Vec::new(),
        Tone::Typed => {
            let mut rows = Vec::new();
            if spaced {
                rows.push(Line::raw(""));
            }
            let sign = if ascii { "* " } else { "● " };
            for (n, part) in text
                .split('\n')
                .flat_map(|l| wrap(l, width.saturating_sub(4)))
                .enumerate()
            {
                let mut spans = if n == 0 {
                    node(sign, theme.strong())
                } else {
                    vec![Span::raw("    ")]
                };
                spans.push(Span::styled(part, theme.strong()));
                rows.push(Line::from(spans));
            }
            rows
        }
        Tone::Answer => {
            let mut spans = node(if ascii { "# " } else { "■ " }, theme.colours.red());
            spans.push(Span::styled(text.to_owned(), theme.dim()));
            vec![Line::from(vec![gutter()]), Line::from(spans)]
        }
        Tone::Tools => {
            let mut spans = vec![gutter()];
            for word in text.split("   ") {
                let mark = word.chars().last().unwrap_or(' ');
                let style = match mark {
                    '✓' | '+' => theme.colours.green(),
                    '~' => theme.colours.yellow(),
                    '✗' | 'x' => theme.colours.bright(),
                    _ => theme.dim(),
                };
                spans.push(Span::styled(format!("{word}   "), style));
            }
            vec![Line::from(spans)]
        }
        Tone::Found(severity) => {
            let (sign, style) = match severity {
                Severity::High => (if ascii { "! " } else { "▲ " }, theme.strong()),
                Severity::Medium => (if ascii { "- " } else { "△ " }, theme.colours.red()),
                _ => (if ascii { ". " } else { "· " }, theme.colours.yellow()),
            };
            let (title, place) = text.rsplit_once("  ").unwrap_or((text, ""));
            let column = WHERE.min(width.saturating_sub(7 + place.chars().count()));
            let mut rows: Vec<Line<'static>> = Vec::new();
            for (n, part) in wrap(title, column.saturating_sub(2))
                .into_iter()
                .enumerate()
            {
                let taken = part.chars().count();
                let lead = if n == 0 { sign } else { "  " };
                let mut spans = vec![gutter(), Span::styled(lead, style), Span::raw(part)];
                if n == 0 {
                    spans.push(Span::raw(" ".repeat(column.saturating_sub(taken))));
                    spans.push(Span::styled(place.to_owned(), theme.dim()));
                }
                rows.push(Line::from(spans));
            }
            rows
        }
        // Every row the AI wrote is marked, wherever it is shown.
        Tone::Ai => formatted(text, width.saturating_sub(5), theme)
            .into_iter()
            .map(|mut spans| {
                spans.insert(0, gutter());
                Line::from(spans)
            })
            .collect(),
        _ => {
            let style = match tone {
                Tone::Plain => severity_style(text, theme),
                Tone::Good => theme.colours.green(),
                Tone::Warning => theme.colours.yellow(),
                Tone::Error => theme.colours.bright(),
                _ => theme.dim(),
            };
            let room = width.saturating_sub(if under { 5 } else { 0 });
            wrap(text, room)
                .into_iter()
                .map(|row| {
                    let row = Span::styled(row, style);
                    Line::from(if under {
                        vec![gutter(), row]
                    } else {
                        vec![row]
                    })
                })
                .collect()
        }
    }
}

/// A line of an answer with the marks of Markdown turned into what they mean:
/// headings, list items that hang from their mark, strong words and names of
/// code. Only the look changes; the text is what the AI wrote.
fn formatted(line: &str, width: usize, theme: Theme) -> Vec<Vec<Span<'static>>> {
    let text = line.trim_start();
    let depth = (line.len() - text.len()).min(8);
    if text.starts_with("```") {
        return Vec::new();
    }
    let heading = text.trim_start_matches('#');
    if heading.len() < text.len() && heading.starts_with(' ') {
        return wrap(&heading.trim().replace("**", "").replace('`', ""), width)
            .into_iter()
            .map(|row| vec![Span::styled(row, theme.strong())])
            .collect();
    }
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let (mark, rest) =
        if let Some(rest) = text.strip_prefix("- ").or_else(|| text.strip_prefix("* ")) {
            (if theme.ascii { "- " } else { "• " }.to_owned(), rest)
        } else if let Some(rest) = text
            .get(digits..)
            .and_then(|r| r.strip_prefix(". "))
            .filter(|_| digits > 0)
        {
            (
                format!("{}. ", text.get(..digits).unwrap_or_default()),
                rest,
            )
        } else {
            (String::new(), text)
        };

    // Words with the look each of their parts has.
    let mut words: Vec<Vec<(String, Style)>> = vec![Vec::new()];
    let (mut strong, mut code) = (false, false);
    let mut rest = rest;
    while let Some(c) = rest.chars().next() {
        if !code && rest.starts_with("**") && (strong || rest.matches("**").count() > 1) {
            strong = !strong;
            rest = rest.get(2..).unwrap_or_default();
            continue;
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
        if c == '`' && (code || rest.contains('`')) {
            code = !code;
            continue;
        }
        if c == ' ' {
            words.push(Vec::new());
            continue;
        }
        let style = if code {
            theme.colours.yellow()
        } else if strong {
            theme.title()
        } else {
            Style::new()
        };
        if let Some(word) = words.last_mut() {
            match word.last_mut().filter(|(_, s)| *s == style) {
                Some((part, _)) => part.push(c),
                None => word.push((c.to_string(), style)),
            }
        }
    }

    let hang = depth + mark.chars().count();
    let room = width.saturating_sub(hang).max(8);
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    let mut row = vec![
        Span::raw(" ".repeat(depth)),
        Span::styled(mark, theme.colours.red()),
    ];
    let mut used = 0;
    for word in words {
        let long: usize = word.iter().map(|(part, _)| part.chars().count()).sum();
        if used > 0 && used + 1 + long > room {
            rows.push(std::mem::replace(
                &mut row,
                vec![Span::raw(" ".repeat(hang))],
            ));
            used = 0;
        }
        if used > 0 {
            row.push(Span::raw(" "));
            used += 1;
        }
        for (part, style) in word {
            // A word longer than a row is cut where the row ends.
            let mut part: Vec<char> = part.chars().collect();
            while used + part.len() > room {
                let after = part.split_off(room.saturating_sub(used).min(part.len()));
                row.push(Span::styled(part.iter().collect::<String>(), style));
                rows.push(std::mem::replace(
                    &mut row,
                    vec![Span::raw(" ".repeat(hang))],
                ));
                (part, used) = (after, 0);
            }
            used += part.len();
            row.push(Span::styled(part.into_iter().collect::<String>(), style));
        }
    }
    rows.push(row);
    rows
}

/// A box between two rules, with what is typed and the cursor.
pub fn boxed(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    laid: &Laid,
    cursor: bool,
    theme: Theme,
) {
    let block = Block::new()
        .borders(Borders::TOP | Borders::BOTTOM)
        .border_style(theme.colours.red())
        .border_type(if theme.ascii {
            ratatui::widgets::BorderType::Plain
        } else {
            ratatui::widgets::BorderType::Rounded
        })
        .title(Span::styled(title.to_owned(), theme.strong()));
    let inside = block.inner(area);
    frame.render_widget(block, area);
    if theme.ascii {
        for x in area.x..area.x + area.width {
            for y in [area.y, area.y + area.height.saturating_sub(1)] {
                if let Some(cell) = frame.buffer_mut().cell_mut((x, y))
                    && cell.symbol() == "─"
                {
                    cell.set_symbol("-");
                }
            }
        }
    }
    let height = usize::from(inside.height);
    let (row, column) = laid.cursor;
    // The row with the cursor stays in sight.
    let from = (row + 1).saturating_sub(height);
    let mark = if theme.ascii { "> " } else { "› " };
    let lines: Vec<Line<'_>> = laid
        .rows
        .iter()
        .enumerate()
        .skip(from)
        .take(height)
        .map(|(at, text)| {
            Line::from(vec![
                Span::styled(
                    if at == 0 { mark } else { "  " },
                    theme.colours.bright().add_modifier(Modifier::BOLD),
                ),
                Span::raw(text.as_str()),
            ])
        })
        .collect();
    let inside = inset(inside);
    frame.render_widget(Paragraph::new(lines), inside);
    if cursor {
        let at = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
        frame.set_cursor_position(Position::new(
            inside.x.saturating_add(2).saturating_add(at(column)),
            inside.y.saturating_add(at(row.saturating_sub(from))),
        ));
    }
}

fn inset(area: Rect) -> Rect {
    Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    }
}

fn welcome(
    frame: &mut Frame<'_>,
    area: Rect,
    found: (usize, usize),
    logo: bool,
    reveal: Option<usize>,
    theme: Theme,
) {
    let mut lines = vec![Line::raw("")];
    if logo && !theme.ascii && area.height >= 14 && area.width >= 60 {
        lines.extend(art::wordmark(theme.colours, reveal));
    } else {
        lines.push(Line::styled(
            "RustCry",
            theme.colours.red().add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::raw(""));
    let start = [
        (
            "/check",
            theme.t(
                "looks for flaws with the tools",
                "procura falhas com as ferramentas",
            ),
        ),
        (
            "/audit",
            theme.t("investigates with an AI", "investiga com a IA"),
        ),
        (
            theme.t("or ask", "ou pergunta"),
            theme.t("write and press Enter", "escreve e carrega em Enter"),
        ),
        ("/help", theme.t("commands and keys", "comandos e teclas")),
    ];
    lines.extend(start.iter().map(|(command, what)| {
        Line::from(vec![
            Span::styled(format!("{command:<13}"), theme.title()),
            Span::styled((*what).to_owned(), theme.dim()),
        ])
    }));
    lines.push(Line::raw(""));
    let said = theme.t(
        "Nothing in the folder is run. With the AI, filtered parts of it leave this computer: it asks first.",
        "Nada da pasta é executado. Com a IA, partes filtradas dela saem deste computador: pergunta antes.",
    );
    lines.extend(
        wrap(said, usize::from(area.width.saturating_sub(1)))
            .into_iter()
            .map(|l| Line::styled(l, theme.dim())),
    );
    let (now, before) = found;
    if now + before > 0 {
        lines.push(Line::raw(""));
        let mut text = format!(
            "{} {now} {}",
            theme.t("Found here before:", "Já encontrado aqui:"),
            theme.t("to look at", "para ver")
        );
        if before > 0 {
            text.push_str(&format!(
                ", {before} {}",
                theme.t("to be confirmed", "por confirmar")
            ));
        }
        text.push_str(theme.t(
            ". Press Tab to see them.",
            ". Carrega em Tab para as abrir.",
        ));
        lines.extend(
            wrap(&text, usize::from(area.width.saturating_sub(1)))
                .into_iter()
                .map(|l| Line::styled(l, theme.colours.bright())),
        );
    }
    frame.render_widget(Paragraph::new(lines), inset(area));
}

fn severity_style(text: &str, theme: Theme) -> Style {
    let word = text
        .split_whitespace()
        .find(|w| !w.bytes().all(|b| b.is_ascii_digit()));
    match word {
        Some("HIGH" | "ALTA") => theme.strong(),
        Some("MEDIUM" | "MÉDIA") => theme.colours.red(),
        _ => Style::new(),
    }
}
