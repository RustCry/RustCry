//! The name of the project on the welcome screen, and the colours.

use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

const WORDMARK: &str = include_str!("../../assets/wordmark.txt");

/// The two reds of the name: the letters and the lighter grain on them.
const LETTERS: (u8, u8, u8) = (170, 0, 0);
const GRAIN: (u8, u8, u8) = (198, 28, 28);

/// The colours of the project, or their nearest ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colours {
    Full,
    Basic,
    None,
}

impl Colours {
    /// What the terminal says it can show. `NO_COLOR` wins.
    pub fn from_environment() -> Self {
        let set = |name| std::env::var(name).unwrap_or_default();
        if !set("NO_COLOR").is_empty() {
            Self::None
        } else if matches!(set("COLORTERM").as_str(), "truecolor" | "24bit") {
            Self::Full
        } else {
            Self::Basic
        }
    }

    fn pick(self, full: (u8, u8, u8), basic: Color) -> Style {
        match self {
            Self::Full => Style::new().fg(Color::Rgb(full.0, full.1, full.2)),
            Self::Basic => Style::new().fg(basic),
            Self::None => Style::new(),
        }
    }

    pub fn red(self) -> Style {
        self.pick((190, 20, 20), Color::Red)
    }

    pub fn bright(self) -> Style {
        self.pick((255, 85, 85), Color::LightRed)
    }

    pub fn yellow(self) -> Style {
        self.pick((229, 192, 80), Color::Yellow)
    }

    pub fn green(self) -> Style {
        self.pick((120, 200, 120), Color::Green)
    }

    /// The line of a list that is picked.
    pub fn row(self) -> Style {
        match self {
            // Both colours: the terminal's own text may be dark.
            Self::Full => Style::new()
                .bg(Color::Rgb(48, 40, 42))
                .fg(Color::Rgb(238, 232, 232)),
            Self::Basic => Style::new().bg(Color::DarkGray).fg(Color::White),
            Self::None => Style::new(),
        }
    }

    /// White on the red of the project, for the tab in front.
    pub fn block(self) -> Style {
        match self {
            Self::Full => Style::new()
                .bg(Color::Rgb(LETTERS.0, LETTERS.1, LETTERS.2))
                .fg(Color::Rgb(255, 255, 255)),
            Self::Basic => Style::new().bg(Color::Red).fg(Color::White),
            Self::None => Style::new(),
        }
    }

    pub fn blue(self) -> Style {
        self.pick((52, 163, 218), Color::Cyan)
    }

    pub fn dim(self) -> Style {
        self.pick((140, 140, 140), Color::DarkGray)
    }

    fn letters(self) -> Style {
        self.pick(LETTERS, Color::Red)
    }

    /// The grain is drawn over the colour of the letters, not over the screen.
    fn grain(self) -> Style {
        let (r, g, b) = LETTERS;
        match self {
            Self::Full => self.pick(GRAIN, Color::LightRed).bg(Color::Rgb(r, g, b)),
            Self::Basic => self.pick(GRAIN, Color::LightRed).bg(Color::Red),
            Self::None => Style::new(),
        }
    }
}

fn is_grain(c: char) -> bool {
    matches!(c, '░' | '▒' | '▓')
}

/// The columns the drawn name takes.
pub fn width() -> usize {
    WORDMARK
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0)
}

/// The name drawn as far as `upto` columns, the last two of them lit, or whole.
pub fn wordmark(colours: Colours, upto: Option<usize>) -> Vec<Line<'static>> {
    let upto = upto.unwrap_or(usize::MAX);
    WORDMARK
        .lines()
        .map(|line| {
            let mut spans: Vec<Span<'static>> = Vec::new();
            let drawn: String = line.chars().take(upto.saturating_sub(2)).collect();
            let lit: String = line
                .chars()
                .skip(upto.saturating_sub(2))
                .take(upto.min(2))
                .collect();
            let mut rest = drawn.as_str();
            while let Some(first) = rest.chars().next() {
                let grain = is_grain(first);
                let end = rest.find(|c| is_grain(c) != grain).unwrap_or(rest.len());
                let (run, tail) = rest.split_at(end);
                let style = if grain {
                    colours.grain()
                } else {
                    colours.letters()
                };
                spans.push(Span::styled(run.to_owned(), style));
                rest = tail;
            }
            spans.push(Span::styled(lit, colours.bright()));
            Line::from(spans)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_keeps_its_shape_in_every_set_of_colours() {
        for colours in [Colours::Full, Colours::Basic, Colours::None] {
            let name = wordmark(colours, None);
            assert_eq!(name.len(), 10, "{colours:?}");
            assert!(name.iter().all(|l| l.width() <= 59));
            let text: Vec<_> = name.iter().map(ToString::to_string).collect();
            assert_eq!(text, WORDMARK.lines().collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_name_comes_in_from_the_left_and_ends_whole() {
        let text = |upto| -> Vec<String> {
            wordmark(Colours::None, upto)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect()
        };
        let whole = text(None);
        assert_eq!(text(Some(width())), whole);
        for upto in [0, 1, 7, width() / 2] {
            for (part, full) in text(Some(upto)).iter().zip(&whole) {
                assert!(part.chars().count() <= upto, "{upto}: {part}");
                assert!(full.starts_with(part.as_str()), "{upto}");
            }
        }
    }

    #[test]
    fn the_picked_line_can_be_read_on_a_light_terminal_too() {
        for colours in [Colours::Full, Colours::Basic] {
            let row = colours.row();
            assert!(row.fg.is_some() && row.bg.is_some());
        }
    }
}
