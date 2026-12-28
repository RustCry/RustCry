//! What opens over the pages: the help and the settings.

use crate::console::{
    command,
    draw::{Theme, scrolled, wrap},
    keys,
    pages::setup::{self, Setup},
    settings::{Bar, ColourChoice, Lang, Settings, ai_programs},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
};

/// How many settings there are.
pub const SETTINGS: usize = 11;

pub enum Overlay {
    Help { scroll: usize },
    Settings { picked: usize },
    Setup(Box<Setup>),
}

/// Moves to the next or the previous choice of one setting.
pub fn change(settings: &mut Settings, which: usize, forward: bool) {
    match which {
        0 => {
            settings.language = match settings.language {
                Lang::En => Lang::Pt,
                Lang::Pt => Lang::En,
            }
        }
        1 => {
            use ColourChoice::{Auto, Basic, None};
            settings.colours = match (settings.colours, forward) {
                (Auto, true) | (None, false) => Basic,
                (Basic, true) | (Auto, false) => None,
                (None, true) | (Basic, false) => Auto,
            }
        }
        2 => {
            use Bar::{Bottom, Line, Underline};
            settings.tabs = match (settings.tabs, forward) {
                (Line, true) | (Bottom, false) => Underline,
                (Underline, true) | (Line, false) => Bottom,
                (Bottom, true) | (Underline, false) => Line,
            }
        }
        3 => settings.logo = !settings.logo,
        4 => settings.ascii = !settings.ascii,
        5 => settings.mouse = !settings.mouse,
        6 => settings.animations = !settings.animations,
        7 => settings.hints = !settings.hints,
        9 => settings.ai_may_check = !settings.ai_may_check,
        10 => {
            let at = setup::MEMORY
                .iter()
                .position(|m| *m == settings.tool_memory_mib)
                .unwrap_or(0);
            let step = if forward { 1 } else { setup::MEMORY.len() - 1 };
            let next = setup::MEMORY.get((at + step) % setup::MEMORY.len());
            settings.tool_memory_mib = next.copied().unwrap_or(0);
        }
        _ => {
            // None at all is one of the choices.
            let mut all = vec![String::new()];
            all.extend(ai_programs(std::env::var_os("PATH")));
            let count = all.len();
            // A name that is no longer there starts again from the first.
            let at = all.iter().position(|name| *name == settings.ai_program);
            let step = if forward { 1 } else { count.saturating_sub(1) };
            let next = at.map_or(0, |at| (at + step) % count.max(1));
            if let Some(name) = all.get(next) {
                settings.choose_program(name);
            }
        }
    }
}

pub fn draw_settings(
    frame: &mut Frame<'_>,
    area: Rect,
    settings: &Settings,
    picked: usize,
    theme: Theme,
) {
    let yes = |on: bool| {
        if on {
            theme.t("yes", "sim")
        } else {
            theme.t("no", "não")
        }
    };
    let memory = setup::memory_words(settings.tool_memory_mib, theme);
    let rows: [(&str, &str); SETTINGS] = [
        (
            theme.t("Language", "Idioma"),
            match settings.language {
                Lang::En => "English",
                Lang::Pt => "Português",
            },
        ),
        (
            theme.t("Colours", "Cores"),
            match settings.colours {
                ColourChoice::Auto => theme.t("those of the terminal", "as do terminal"),
                ColourChoice::Basic => theme.t("sixteen", "dezasseis"),
                ColourChoice::None => theme.t("none", "nenhumas"),
            },
        ),
        (
            theme.t("Tabs", "Abas"),
            match settings.tabs {
                Bar::Line => theme.t("one line at the top", "uma linha em cima"),
                Bar::Underline => theme.t("underlined, at the top", "sublinhadas, em cima"),
                Bar::Bottom => theme.t("at the bottom", "em baixo"),
            },
        ),
        (theme.t("Drawn name", "Nome desenhado"), yes(settings.logo)),
        (
            theme.t("Plain characters only", "Só caracteres simples"),
            yes(settings.ascii),
        ),
        (
            theme.t("Mouse wheel scrolls", "A roda do rato desloca"),
            yes(settings.mouse),
        ),
        (theme.t("Animations", "Animações"), yes(settings.animations)),
        (
            theme.t("Keys in the last line", "Teclas na última linha"),
            yes(settings.hints),
        ),
        (
            theme.t("Account of the AI", "Conta da IA"),
            if settings.ai_program.is_empty() {
                theme.t("none", "nenhuma")
            } else {
                settings.ai_program.as_str()
            },
        ),
        (
            theme.t("The AI runs the tools", "A IA corre as ferramentas"),
            if settings.ai_may_check {
                theme.t("without asking", "sem perguntar")
            } else {
                theme.t("after asking", "depois de perguntar")
            },
        ),
        (
            theme.t("Memory for each tool", "Memória por ferramenta"),
            memory.as_str(),
        ),
    ];
    let mut lines = vec![
        Line::styled(theme.t("Settings", "Definições").to_owned(), theme.title()),
        Line::raw(""),
    ];
    for (at, (name, value)) in rows.iter().enumerate() {
        let here = at == picked;
        lines.push(
            Line::from(vec![
                Span::styled(
                    if here {
                        format!("{} ", theme.signs().picked)
                    } else {
                        "  ".to_owned()
                    },
                    theme.strong(),
                ),
                Span::raw(format!("{name:<26}")),
                Span::styled(
                    (*value).to_owned(),
                    if here { theme.strong() } else { Style::new() },
                ),
            ])
            .style(if here {
                theme.colours.row()
            } else {
                Style::new()
            }),
        );
    }
    lines.push(Line::raw(""));
    let note = theme.t(
        "Model and effort of the AI: /model and /effort. All the first screens again: /setup. With the wheel scrolling, hold Shift to select text.",
        "Modelo e esforço da IA: /model e /effort. Todos os ecrãs iniciais outra vez: /setup. Com a roda a deslocar, segura Shift para selecionar texto.",
    );
    lines.extend(
        wrap(note, usize::from(area.width.saturating_sub(2)))
            .into_iter()
            .map(|l| Line::styled(l, theme.dim())),
    );
    let mut from = 0;
    scrolled(frame, area, lines, Some(0..picked + 3), &mut from);
}

/// The keys of the page in front, then those that work everywhere, then the
/// commands.
pub fn draw_help(
    frame: &mut Frame<'_>,
    area: Rect,
    page: &[(&str, &str, &str)],
    scroll: &mut usize,
    theme: Theme,
) {
    let width = usize::from(area.width.saturating_sub(2)).max(20);
    let column = if width < 70 { 18 } else { 30 };
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut section = |title: &str, rows: Vec<(String, String)>| {
        if rows.is_empty() {
            return;
        }
        lines.push(Line::styled(title.to_owned(), theme.title()));
        for (left, right) in rows {
            let mut parts = wrap(&right, width.saturating_sub(column + 3)).into_iter();
            // A key longer than its column takes a line of its own.
            if Span::raw(left.as_str()).width() > column {
                lines.push(Line::styled(format!("  {left}"), theme.colours.bright()));
                lines.extend(parts.map(|p| Line::raw(format!("{}{p}", " ".repeat(column + 3)))));
                continue;
            }
            lines.push(Line::from(vec![
                Span::styled(format!("  {left:<column$} "), theme.colours.bright()),
                Span::raw(parts.next().unwrap_or_default()),
            ]));
            lines.extend(parts.map(|p| Line::raw(format!("{}{p}", " ".repeat(column + 3)))));
        }
        lines.push(Line::raw(""));
    };
    let pick = |(key, en, pt): &(&str, &str, &str)| {
        (theme.known(key).to_owned(), theme.t(en, pt).to_owned())
    };
    section(
        theme.t("This tab", "Nesta aba"),
        page.iter().map(pick).collect(),
    );
    section(
        theme.t("Everywhere", "Em todo o lado"),
        keys::KEYS.iter().map(pick).collect(),
    );
    section(
        theme.t(
            "Commands (in the Session tab)",
            "Comandos (na aba Conversa)",
        ),
        command::COMMANDS
            .iter()
            .map(|c| {
                (
                    format!("/{} {}", c.name, c.after(theme.lang)),
                    c.help(theme.lang).to_owned(),
                )
            })
            .collect(),
    );
    scrolled(frame, area, lines, None, scroll);
}
