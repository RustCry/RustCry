//! Drawing the console: the tabs, the page in front, the box and the line at
//! the foot.

use super::{
    app::{App, TABS, Tab},
    art::Colours,
    draw::{Theme, wrap},
    keys,
    pages::{self, Purpose, Question, overlay, setup},
    session::{self, Tone},
    settings::{Bar, ColourChoice},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};
use rustcry_core::text::sanitize_short;
use rustcry_engine::Kind;
use std::path::{Path, PathBuf};

/// Most rows of the box and of the menu under it.
const BOX_ROWS: u16 = 6;
const MENU_ROWS: u16 = 8;
/// Below this height nothing is spent on empty lines.
const SHORT: u16 = 18;

fn rows(count: usize) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

pub fn theme(app: &App, terminal: Colours) -> Theme {
    let colours = match app.settings.colours {
        _ if terminal == Colours::None => Colours::None,
        ColourChoice::Auto => terminal,
        ColourChoice::Basic => Colours::Basic,
        ColourChoice::None => Colours::None,
    };
    Theme {
        colours,
        lang: app.settings.language,
        ascii: app.settings.ascii,
    }
}

pub fn draw(frame: &mut Frame<'_>, app: &mut App, terminal: Colours) {
    let theme = theme(app, terminal);
    let area = frame.area();
    let tall = area.height >= SHORT;
    let bar = app.settings.tabs;
    let top = match bar {
        Bar::Line => 1 + u16::from(tall),
        Bar::Underline => 2,
        Bar::Bottom => 0,
    };
    let bottom = u16::from(bar == Bar::Bottom);

    // The box under the page: what is typed, or a question.
    let in_session = app.tab == Tab::Session;
    let typed = app.typing.as_ref().map(|t| &t.editor);
    let width = usize::from(area.width.saturating_sub(4)).max(1);
    let laid = match typed {
        Some(editor) => Some(editor.laid(width)),
        None if in_session => Some(app.session.lay(area.width)),
        None => None,
    };
    let box_rows = if app.ask.is_some() {
        5
    } else {
        laid.as_ref()
            .map_or(0, |l| rows(l.rows.len()).min(BOX_ROWS) + 2)
    };
    let menu_rows = if in_session && app.ask.is_none() && app.typing.is_none() {
        rows(app.session.menu().len()).min(MENU_ROWS)
    } else {
        0
    };
    let [head, body, input, menu, foot, status] = Layout::vertical([
        Constraint::Length(top),
        Constraint::Min(1),
        Constraint::Length(box_rows),
        Constraint::Length(menu_rows),
        Constraint::Length(bottom),
        Constraint::Length(1),
    ])
    .areas(area);

    match bar {
        Bar::Bottom => tabs(frame, foot, app, theme),
        _ => tabs(frame, head, app, theme),
    }
    match app.tab {
        Tab::Session => {
            let found = app.data.report.as_ref().map_or((0, 0), pages::counts);
            let reveal = app.reveal();
            app.session
                .draw(frame, body, found, app.settings.logo, reveal, theme);
        }
        Tab::Findings => app
            .findings
            .draw(frame, body, &app.data, &app.numbers, theme),
        Tab::Coverage => app.coverage.draw(frame, body, &app.data, theme),
        Tab::Notebook => app.notebook.draw(frame, body, &app.data, theme),
    }

    if app.ask.is_some() {
        question(frame, input, app, theme);
    } else if let Some(laid) = &laid {
        match &app.typing {
            Some(typing) => {
                let title = match &typing.purpose {
                    Purpose::Reject(id) => &format!(
                        "{} {}: {}",
                        theme.t("Number", "Número"),
                        app.numbers.of(id),
                        theme.t(
                            "why is it not a problem? Enter keeps, Esc cancels",
                            "porque não é um problema? Enter guarda, Esc cancela",
                        )
                    ),
                    Purpose::Refuse(_) => theme.t(
                        "Why is the decision rejected? Enter keeps, Esc cancels",
                        "Porque se rejeita a decisão? Enter guarda, Esc cancela",
                    ),
                    Purpose::Note(Kind::Goal) => theme.t(
                        "What is the work for? Enter keeps, Esc cancels",
                        "Para que é o trabalho? Enter guarda, Esc cancela",
                    ),
                    Purpose::Note(Kind::Todo) => theme.t(
                        "What is left to do? Enter keeps, Esc cancels",
                        "O que falta fazer? Enter guarda, Esc cancela",
                    ),
                    Purpose::Note(Kind::Question) => theme.t(
                        "Your question. Enter keeps, Esc cancels",
                        "A tua pergunta. Enter guarda, Esc cancela",
                    ),
                    Purpose::Note(_) => theme.t(
                        "Your note. Enter keeps, Esc cancels",
                        "A tua nota. Enter guarda, Esc cancela",
                    ),
                };
                session::boxed(frame, input, title, laid, app.overlay.is_none(), theme);
            }
            None => app
                .session
                .prompt(frame, input, laid, app.overlay.is_none(), theme),
        }
    }
    if menu_rows > 0 {
        app.session.offered(frame, menu, theme);
    }
    state_line(frame, status, app, theme);

    // Over the page, so that closing it leaves everything as it was.
    if app.overlay.is_some() {
        let page = Rect {
            x: body.x + 1,
            y: body.y,
            width: body.width.saturating_sub(1),
            height: area.height.saturating_sub(body.y + 1 + bottom),
        };
        frame.render_widget(
            Clear,
            Rect {
                x: 0,
                width: area.width,
                ..page
            },
        );
        let keys = page_keys(app.tab);
        match &mut app.overlay {
            Some(overlay::Overlay::Help { scroll }) => {
                overlay::draw_help(frame, page, keys, scroll, theme);
            }
            Some(overlay::Overlay::Settings { picked }) => {
                overlay::draw_settings(frame, page, &app.settings, *picked, theme);
            }
            Some(overlay::Overlay::Setup(state)) => {
                setup::draw(frame, page, state, &app.settings, theme);
            }
            None => {}
        }
    }
}

fn page_keys(tab: Tab) -> &'static [(&'static str, &'static str, &'static str)] {
    match tab {
        Tab::Session => keys::SESSION,
        Tab::Findings => keys::FINDINGS,
        Tab::Coverage => keys::COVERAGE,
        Tab::Notebook => keys::NOTEBOOK,
    }
}

/// The four pages, with the one in front marked and how many flaws are open.
fn tabs(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let (open, before) = app.data.report.as_ref().map_or((0, 0), pages::counts);
    let open = open + before;
    let names: Vec<(Tab, String)> = TABS
        .iter()
        .map(|(tab, en, pt)| {
            let name = theme.t(en, pt);
            let name = if *tab == Tab::Findings && open > 0 {
                format!("{name} {open}")
            } else {
                name.to_owned()
            };
            (*tab, name)
        })
        .collect();
    let wide: usize = names.iter().map(|(_, n)| n.chars().count() + 3).sum();
    let gap = usize::from(wide < usize::from(area.width));
    let plain = theme.colours == Colours::None;
    let mut spans = vec![Span::raw(" ")];
    let mut under = vec![Span::raw(" ")];
    for (tab, name) in &names {
        let front = *tab == app.tab;
        let (text, style) = if front && plain {
            (format!("[{name}]"), theme.title())
        } else if front && app.settings.tabs == Bar::Underline {
            (format!(" {name} "), theme.strong())
        } else if front {
            (
                format!(" {name} "),
                theme.title().patch(theme.colours.block()),
            )
        } else {
            // On a narrow screen only the tab in front keeps both margins.
            let after = if gap == 0 { "" } else { " " };
            (format!(" {name}{after}"), theme.dim())
        };
        let wide = text.chars().count();
        under.push(if front {
            let line = if theme.ascii { "=" } else { "━" };
            Span::styled(line.repeat(wide), theme.colours.red())
        } else {
            Span::raw(" ".repeat(wide))
        });
        under.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(text, style));
        spans.push(Span::raw(" ".repeat(gap)));
    }
    let mut lines = vec![Line::from(spans)];
    if area.height > 1 {
        lines.push(match app.settings.tabs {
            Bar::Underline => Line::from(under),
            _ => Line::styled(
                theme.signs().rule.repeat(usize::from(area.width)),
                theme.dim(),
            ),
        });
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// The keys of the page in front, briefly.
fn footer(app: &App, theme: Theme, narrow: bool) -> String {
    let short = |en: &str, pt: &str| theme.t(en, pt).to_owned();
    if app.ask.is_some() {
        return short(
            "↑↓ choose · Enter confirm · Esc no",
            "↑↓ escolher · Enter confirmar · Esc não",
        );
    }
    if app.overlay.is_some() {
        return match app.overlay {
            Some(overlay::Overlay::Settings { .. }) => short(
                "↑↓ choose · ←→ change · Esc close",
                "↑↓ escolher · ←→ mudar · Esc fechar",
            ),
            // The screen says its own keys.
            Some(overlay::Overlay::Setup(_)) => String::new(),
            _ => short("↑↓ scroll · Esc close", "↑↓ deslocar · Esc fechar"),
        };
    }
    if app.typing.is_some() {
        return short("Enter keep · Esc cancel", "Enter guardar · Esc cancelar");
    }
    if app.tab == Tab::Session {
        let count = app.session.menu().len();
        if count > 0 {
            let at = app.session.picked.min(count - 1) + 1;
            return format!(
                "↑↓ {at}/{count} · Enter {} · Tab {} · Esc {}",
                theme.t("take", "aceitar"),
                theme.t("complete", "completar"),
                theme.t("close", "fechar")
            );
        }
        if app.session.below {
            return short("↓ more below · wheel scrolls", "↓ há mais abaixo · roda");
        }
        if app.busy.as_ref().is_some_and(|b| b.stops) {
            return short("Esc stop", "Esc parar");
        }
        if app.session.above {
            return short("↑ more above · wheel scrolls", "↑ há mais acima · roda");
        }
        return if narrow {
            short("←→ tabs · / · ? help", "←→ abas · / · ? ajuda")
        } else {
            short(
                "←→ tabs · / commands · ? help",
                "←→ abas · / comandos · ? ajuda",
            )
        };
    }
    let text = match app.tab {
        Tab::Findings if app.findings.uses.is_some() => short(
            "↑↓ · Enter open · Esc back",
            "↑↓ · Enter abrir · Esc voltar",
        ),
        Tab::Findings if app.findings.open.is_some() => short(
            "Esc back · a ask AI · r reject · u uses",
            "Esc voltar · a perguntar · r rejeitar · u usos",
        ),
        Tab::Findings => short(
            "Enter open · a ask AI · r reject · f filter",
            "Enter abrir · a perguntar · r rejeitar · f filtro",
        ),
        Tab::Coverage => short(
            "↑↓ · Enter details · i install · c check",
            "↑↓ · Enter detalhes · i instalar · c verificar",
        ),
        _ => short(
            "↑↓ · n note · t task · Enter close",
            "↑↓ · n nota · t tarefa · Enter fechar",
        ),
    };
    if narrow {
        text
    } else {
        format!("{text} · ? {}", theme.t("help", "ajuda"))
    }
}

/// Where the console is and what it is doing, with the keys at the far end.
fn state_line(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let hint = app.hint();
    let keys = match hint {
        Some((_, text)) => text.clone(),
        None if app.settings.hints => fitting(footer(app, theme, area.width < 70), area.width),
        None => String::new(),
    };
    let style = match hint {
        Some((Tone::Good, _)) => theme.colours.green(),
        Some((Tone::Warning, _)) => theme.colours.yellow(),
        Some((Tone::Error, _)) => theme.colours.bright(),
        _ => theme.dim(),
    };
    let busy = app.busy.as_ref().map(|busy| {
        format!(
            "  {} {} {}s",
            theme.working(busy.since.elapsed(), app.settings.animations),
            sanitize_short(&busy.what, 60),
            busy.since.elapsed().as_secs()
        )
    });
    let taken = busy.as_ref().map_or(0, |b| b.chars().count());
    // What is doing and the keys come first; the folder takes what is left.
    let width = rows(keys.chars().count() + 1).min(area.width);
    let [left, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(width)]).areas(area);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let room = usize::from(left.width).saturating_sub(taken + 4);
    let folder = if room < 8 {
        String::new()
    } else {
        short_folder(&app.folder, home.as_deref(), room)
    };
    let mut spans = vec![Span::raw(format!(" {folder}"))];
    spans.extend(busy.map(|b| Span::styled(b, theme.colours.blue())));
    frame.render_widget(Paragraph::new(Line::from(spans)), left);
    frame.render_widget(Paragraph::new(keys).style(style), right);
}

/// The keys that fit, whole: the last ones go first, and `?` lists them all.
fn fitting(mut keys: String, width: u16) -> String {
    while keys.chars().count() >= usize::from(width) {
        let Some(at) = keys.rfind(" · ") else {
            break;
        };
        keys.truncate(at);
    }
    keys
}

/// The folder with the home directory as `~`, keeping its end when it is long.
fn short_folder(folder: &Path, home: Option<&Path>, room: usize) -> String {
    let inside_home = home.and_then(|home| folder.strip_prefix(home).ok());
    let whole = match inside_home {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => folder.display().to_string(),
    };
    let chars: Vec<char> = sanitize_short(&whole, 4_096).chars().collect();
    if chars.len() <= room {
        return chars.into_iter().collect();
    }
    let kept = chars.len() - room.saturating_sub(1).min(chars.len());
    std::iter::once('…')
        .chain(chars.into_iter().skip(kept))
        .collect()
}

/// A yes or no question, in place of the box. "No" comes first.
fn question(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let Some(ask) = &app.ask else {
        return;
    };
    let (text, no, yes) = match &ask.question {
        Question::Install(name) => (
            format!(
                "{} {}? {}",
                theme.t("Download", "Descarregar"),
                sanitize_short(name, 40),
                theme.t("It uses the network.", "Usa a rede.")
            ),
            theme.t("No, not now", "Não, agora não"),
            theme.t("Yes, download it", "Sim, descarregar"),
        ),
        Question::Close { text, .. } => (
            format!(
                "{}: {}",
                theme.t("Close", "Fechar"),
                sanitize_short(&text.replace('\n', " "), 200)
            ),
            theme.t("No, keep it open", "Não, deixar aberto"),
            theme.t("Yes, it is dealt with", "Sim, está tratado"),
        ),
        Question::Forget { number, first, .. } => (
            format!(
                "{} {number}: {}",
                theme.t("Delete conversation", "Apagar a conversa"),
                sanitize_short(&first.replace('\n', " "), 200)
            ),
            theme.t("No, keep it", "Não, manter"),
            theme.t("Yes, delete it", "Sim, apagar"),
        ),
        Question::Send(_) => (
            {
                let (name, company) = super::who(&app.ai_program());
                format!(
                    "{} {name} ({company})?",
                    theme.t("Send it to", "Enviar para o")
                )
            },
            theme.t("No, send nothing", "Não, não enviar nada"),
            theme.t("Yes, send", "Sim, enviar"),
        ),
        Question::Check(_) => (
            theme
                .t(
                    "Run the check the AI asks for?",
                    "Correr a verificação que a IA pede?",
                )
                .to_owned(),
            theme.t("No, do not run", "Não, não correr"),
            theme.t("Yes, run it", "Sim, correr"),
        ),
    };
    let option = |chosen: bool, text: &str| {
        let style = if chosen { theme.strong() } else { theme.dim() };
        Line::styled(format!("{} {text}", if chosen { ">" } else { " " }), style)
    };
    let width = usize::from(area.width.saturating_sub(2));
    let mut lines: Vec<Line<'_>> = wrap(&text, width)
        .into_iter()
        .take(1)
        .map(Line::raw)
        .collect();
    lines.push(option(!ask.yes, no));
    lines.push(option(ask.yes, yes));
    let block = Block::bordered()
        .border_style(theme.colours.red())
        .border_type(if theme.ascii {
            ratatui::widgets::BorderType::Plain
        } else {
            ratatui::widgets::BorderType::Rounded
        });
    let inside = Rect {
        height: area.height.min(5),
        ..area
    };
    frame.render_widget(Paragraph::new(lines).block(block), inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_folder_keeps_its_end() {
        let home = Path::new("/home/user");
        let folder = home.join("work/shop");
        assert_eq!(short_folder(&folder, Some(home), 40), "~/work/shop");
        assert_eq!(short_folder(&folder, Some(home), 6), "…/shop");
        assert_eq!(short_folder(home, Some(home), 40), "~");
        assert_eq!(short_folder(&folder, None, 0), "…");
    }
}
