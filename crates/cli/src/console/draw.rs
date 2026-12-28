//! What every page uses to put text on the screen.

use super::{art::Colours, settings::Lang, words};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rustcry_core::{
    finding::{Finding, Severity},
    text::sanitize,
};
use std::{ops::Range, time::Duration};

/// The colours, the language and the characters to draw with.
#[derive(Clone, Copy)]
pub struct Theme {
    pub colours: Colours,
    pub lang: Lang,
    pub ascii: bool,
}

/// The few signs the console draws with, and their plain forms.
#[derive(Clone, Copy)]
pub struct Signs {
    pub picked: &'static str,
    pub bullet: &'static str,
    pub branch: &'static str,
    pub last: &'static str,
    pub rule: &'static str,
    pub bar: &'static str,
    pub done: &'static str,
}

impl Theme {
    pub fn t<'a>(&self, en: &'a str, pt: &'a str) -> &'a str {
        self.lang.pick(en, pt)
    }

    /// A fixed text of the engine or of its modules, in the chosen language
    /// when it is one that is known.
    pub fn known<'a>(&self, text: &'a str) -> &'a str {
        match self.lang {
            Lang::Pt => words::portuguese(text).unwrap_or(text),
            Lang::En => text,
        }
    }

    /// The message of a result, with the one sentence of the engine that
    /// names a file in an archive put in the chosen language.
    pub fn said(&self, message: &str) -> String {
        match message.strip_prefix("Inside the archive: ") {
            Some(name) => format!(
                "{} {name}",
                self.t("Inside the archive:", "Dentro do arquivo:")
            ),
            None => self.known(message).to_owned(),
        }
    }

    /// The title of a result, in the chosen language.
    pub fn headline(&self, finding: &Finding) -> String {
        match self.lang {
            Lang::Pt => words::title(finding),
            Lang::En => finding.title.clone(),
        }
    }

    /// The mark beside the work running: a short bar that a square crosses
    /// and comes back on, or a still one.
    pub fn working(&self, since: Duration, moving: bool) -> &'static str {
        if !moving {
            return self.signs().bullet;
        }
        let frames = if self.ascii {
            ["=..", ".=.", "..=", ".=."]
        } else {
            ["▰▱▱", "▱▰▱", "▱▱▰", "▱▰▱"]
        };
        frames
            .get(usize::try_from(since.as_millis() / 200 % 4).unwrap_or(0))
            .copied()
            .unwrap_or("=")
    }

    /// Why something is covered as it is, in the chosen language.
    pub fn reason(&self, text: &str) -> String {
        match self.lang {
            Lang::Pt => words::reason(text),
            Lang::En => text.to_owned(),
        }
    }

    pub fn signs(&self) -> Signs {
        if self.ascii {
            Signs {
                picked: ">",
                bullet: "*",
                branch: "|--",
                last: "`--",
                rule: "-",
                bar: "#",
                done: "+",
            }
        } else {
            Signs {
                picked: ">",
                bullet: "●",
                branch: "├──",
                last: "└──",
                rule: "─",
                bar: "■",
                done: "✓",
            }
        }
    }

    /// A severity as a short word, always the same width.
    pub fn severity(&self, severity: Severity) -> Span<'static> {
        let (en, pt, style) = match severity {
            Severity::High => ("HIGH  ", "ALTA  ", self.strong()),
            Severity::Medium => ("MEDIUM", "MÉDIA ", self.colours.red()),
            Severity::Low => ("LOW   ", "BAIXA ", self.colours.yellow()),
            Severity::Info => ("INFO  ", "INFO  ", self.colours.dim()),
        };
        Span::styled(self.t(en, pt).to_owned(), style)
    }

    pub fn strong(&self) -> Style {
        self.colours.bright().add_modifier(Modifier::BOLD)
    }

    pub fn title(&self) -> Style {
        Style::new().add_modifier(Modifier::BOLD)
    }

    pub fn dim(&self) -> Style {
        self.colours.dim()
    }
}

/// How many columns a character takes.
pub fn columns(c: char) -> usize {
    if c.is_ascii() {
        1
    } else {
        Span::raw(c.to_string()).width()
    }
}

/// Cuts a line to the width in columns, at a space where there is one. What
/// follows keeps the indent of the first line.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let width = width.max(8);
    let indent = chars
        .iter()
        .take_while(|c| **c == ' ')
        .count()
        .min(width / 2);
    let mut lines: Vec<String> = Vec::new();
    let mut rest = chars.as_slice();
    loop {
        let room = width - if lines.is_empty() { 0 } else { indent };
        // How many characters fit, when not all of them do.
        let mut used = 0;
        let fits = rest.iter().position(|c| {
            used += columns(*c);
            used > room
        });
        let Some(fits) = fits else {
            break;
        };
        let cut = rest
            .iter()
            .take(fits + 1)
            .rposition(|c| *c == ' ')
            .filter(|at| *at > fits / 2)
            .unwrap_or(fits.max(1));
        let (head, tail) = rest.split_at(cut);
        lines.push(head.iter().collect::<String>());
        rest = tail.strip_prefix(&[' ']).unwrap_or(tail);
    }
    lines.push(rest.iter().collect());
    for line in lines.iter_mut().skip(1) {
        line.insert_str(0, &" ".repeat(indent));
    }
    lines
}

/// Text from outside, made safe and wrapped under an indent.
pub fn paragraph(text: &str, indent: usize, width: usize, style: Style) -> Vec<Line<'static>> {
    let pad = " ".repeat(indent);
    text.lines()
        .flat_map(|line| wrap(&format!("{pad}{}", sanitize(line)), width))
        .map(|line| Line::styled(line, style))
        .collect()
}

/// A long path without its middle: where it starts and the file both matter.
pub fn middle(path: &str, room: usize) -> String {
    let long = path.chars().count();
    if long <= room || room < 8 {
        return path.to_owned();
    }
    let start = room / 3;
    let head: String = path.chars().take(start).collect();
    let tail: String = path.chars().skip(long - (room - start - 1)).collect();
    format!("{head}…{tail}")
}

/// Draws a page taller than its area, moving only as much as is needed to keep
/// the lines of `focus` in sight. `from` is the first line shown.
pub fn scrolled(
    frame: &mut Frame<'_>,
    area: Rect,
    lines: Vec<Line<'static>>,
    focus: Option<Range<usize>>,
    from: &mut usize,
) {
    let height = usize::from(area.height);
    if let Some(focus) = focus {
        if focus.end > from.saturating_add(height) {
            *from = focus.end.saturating_sub(height);
        }
        // The start of what is in focus matters more than its end.
        if focus.start < *from {
            *from = focus.start;
        }
    }
    let longest = lines.len().saturating_sub(height);
    *from = (*from).min(longest);
    let below = longest - *from;
    let shown: Vec<_> = lines.into_iter().skip(*from).take(height).collect();
    frame.render_widget(Paragraph::new(shown), area);
    // Says that there is more, on the last column so that no text is covered.
    let mark = |y: u16, sign: &'static str, frame: &mut Frame<'_>| {
        if let Some(cell) = frame
            .buffer_mut()
            .cell_mut((area.x + area.width.saturating_sub(1), y))
        {
            cell.set_symbol(sign);
        }
    };
    if height > 1 && area.width > 1 {
        if *from > 0 {
            mark(area.y, "↑", frame);
        }
        if below > 0 {
            mark(area.y + area.height - 1, "↓", frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_is_cut_at_spaces_and_keeps_its_indent() {
        assert_eq!(
            wrap("  one two three four", 12),
            ["  one two", "  three four"]
        );
        assert_eq!(wrap("short", 12), ["short"]);
        assert_eq!(wrap(&"x".repeat(20), 8).concat(), "x".repeat(20));
        // Wide characters take two columns each.
        let wide = wrap(&"漢".repeat(10), 8);
        assert_eq!(wide.len(), 3, "{wide:?}");
        assert!(wide.iter().all(|l| Span::raw(l.as_str()).width() <= 8));
    }

    #[test]
    fn a_long_path_keeps_its_start_and_its_file() {
        assert_eq!(middle("src/main.rs", 40), "src/main.rs");
        let short = middle("first/second/third/fourth/file.rs", 20);
        assert!(short.starts_with("first/") && short.ends_with("file.rs"));
        assert_eq!(short.chars().count(), 20);
    }
}
