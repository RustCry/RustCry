//! The Tools page: what there is to check with, and what this machine has.

use super::{Data, Effect, Question};
use crate::console::{
    draw::{Theme, paragraph, scrolled, wrap},
    settings::Lang,
    worker::{Job, Tools},
};
use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};
use rustcry_core::text::{sanitize, sanitize_short};
use rustcry_engine::{ModuleInfo, ToolState};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct ToolsPage {
    picked: usize,
    from: usize,
    /// One tool in full.
    open: bool,
    scroll: usize,
}

/// How long ago a time was, in words.
pub fn ago(at: i64, theme: Theme) -> String {
    ago_in(at, theme.lang)
}

/// The same for what is not drawn.
pub fn ago_in(at: i64, lang: Lang) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let passed = now.saturating_sub(at).max(0);
    let (number, en, pt) = match passed {
        0..=59 => return lang.pick("just now", "agora mesmo").to_owned(),
        60..=3_599 => (passed / 60, "min", "min"),
        3_600..=86_399 => (passed / 3_600, "h", "h"),
        _ => (passed / 86_400, "d", "d"),
    };
    format!(
        "{} {number} {}{}",
        lang.pick("", "há"),
        lang.pick(en, pt),
        lang.pick(" ago", "")
    )
    .trim()
    .to_owned()
}

fn state(module: &ModuleInfo, theme: Theme) -> Span<'static> {
    let (text, style) = if module.unknown {
        (
            theme.t("cannot tell", "não se sabe"),
            theme.colours.yellow(),
        )
    } else if module.installed {
        (theme.t("installed", "instalada"), theme.colours.green())
    } else {
        (
            theme.t("not installed", "por instalar"),
            theme.colours.yellow(),
        )
    };
    Span::styled(text.to_owned(), style)
}

impl ToolsPage {
    pub fn step(&mut self, up: bool, by: usize, data: &Data) {
        if self.open {
            self.scroll = if up {
                self.scroll.saturating_sub(by)
            } else {
                self.scroll.saturating_add(by)
            };
            return;
        }
        let count = data.tools.as_ref().map_or(0, |t| t.modules.len());
        self.picked = if up {
            self.picked.saturating_sub(by)
        } else {
            self.picked.saturating_add(by)
        }
        .min(count.saturating_sub(1));
    }

    pub fn key(&mut self, key: KeyEvent, data: &Data) -> Effect {
        match key.code {
            KeyCode::Up => self.step(true, 1, data),
            KeyCode::Down => self.step(false, 1, data),
            KeyCode::PageUp => self.step(true, 5, data),
            KeyCode::PageDown => self.step(false, 5, data),
            KeyCode::Esc | KeyCode::Backspace if self.open => self.open = false,
            KeyCode::Esc => return Effect::Leave,
            _ => {}
        }
        let module = data.tools.as_ref().and_then(|t| {
            t.modules
                .get(self.picked.min(t.modules.len().saturating_sub(1)))
        });
        let Some(module) = module else {
            return Effect::None;
        };
        match key.code {
            KeyCode::Enter => (self.open, self.scroll) = (true, 0),
            KeyCode::Char('i') if !module.installed => {
                return Effect::Ask(Question::Install(module.name.clone()));
            }
            KeyCode::Char('c') if module.installed => {
                // The structure reader does not look for flaws.
                return if module.capability == "structure" {
                    Effect::Start(Job::Index, "index".to_owned())
                } else {
                    let name = module.name.clone();
                    let what = format!("check {name}");
                    Effect::Start(Job::Check(Some(name)), what)
                };
            }
            _ => {}
        }
        Effect::None
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, data: &Data, theme: Theme) {
        let area = Rect {
            x: area.x + 1,
            width: area.width.saturating_sub(1),
            ..area
        };
        let width = usize::from(area.width.saturating_sub(2)).max(20);
        let Some(tools) = &data.tools else {
            let lines = paragraph(&data.waiting(theme), 0, width, theme.dim());
            frame.render_widget(Paragraph::new(lines), area);
            return;
        };
        self.picked = self.picked.min(tools.modules.len().saturating_sub(1));
        if self.open
            && let Some(module) = tools.modules.get(self.picked)
        {
            let lines = one(module, tools, theme, width);
            scrolled(frame, area, lines, None, &mut self.scroll);
            return;
        }
        let longest = tools
            .modules
            .iter()
            .map(|m| Span::raw(sanitize(theme.known(&m.label))).width())
            .max()
            .unwrap_or(0)
            .max(20);
        let column = longest + 2;
        // The mark, the name, the state and the last run take the rest.
        let wide = width >= column + 2 + 12 + 15 + 22;
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut focus = None;
        if wide {
            lines.push(Line::styled(
                format!(
                    "  {:<12}{:<column$}{:<15}{}",
                    theme.t("Tool", "Ferramenta"),
                    theme.t("What it is for", "Serve para"),
                    theme.t("State", "Estado"),
                    theme.t("Last run", "Última vez")
                ),
                theme.dim(),
            ));
            lines.push(Line::raw(""));
        }
        for (at, module) in tools.modules.iter().enumerate() {
            let here = at == self.picked;
            let first = lines.len();
            let row = if here {
                theme.colours.row()
            } else {
                Style::new()
            };
            let mark = Span::styled(
                if here {
                    format!("{} ", theme.signs().picked)
                } else {
                    "  ".to_owned()
                },
                theme.strong(),
            );
            let last = tools
                .runs
                .iter()
                .find(|r| r.module == module.name)
                .map(|r| format!("{}{}", ago(r.at, theme), how(r.ended, theme)))
                .unwrap_or_default();
            let name = sanitize_short(&module.name, 11);
            let label = sanitize(theme.known(&module.label));
            let status = state(module, theme);
            if wide {
                let pad = 15_usize.saturating_sub(status.width());
                lines.push(
                    Line::from(vec![
                        mark,
                        Span::styled(format!("{name:<12}"), theme.title()),
                        Span::raw(format!("{label:<column$}")),
                        status,
                        Span::raw(" ".repeat(pad)),
                        Span::styled(last, theme.dim()),
                    ])
                    .style(row),
                );
            } else {
                lines.push(
                    Line::from(vec![
                        mark,
                        Span::styled(format!("{name:<12}"), theme.title()),
                        status,
                        Span::styled(format!("  {last}"), theme.dim()),
                    ])
                    .style(row),
                );
                lines.extend(
                    wrap(&format!("    {label}"), width)
                        .into_iter()
                        .map(|l| Line::styled(l, theme.dim()).style(row)),
                );
            }
            if here {
                focus = Some(first..lines.len());
            }
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            theme.t("This computer", "Este computador").to_owned(),
            theme.title(),
        ));
        let podman = tools.machine.tools.iter().find(|t| t.name == "podman");
        let (text, style) = match podman.map(|t| t.state) {
            Some(ToolState::Working) => (
                theme.t(
                    "ready: tools run in closed rooms",
                    "pronto: as ferramentas correm em salas fechadas",
                ),
                theme.colours.green(),
            ),
            Some(ToolState::Found) => (
                theme.t("found, not tried", "encontrado, não ensaiado"),
                theme.colours.yellow(),
            ),
            Some(ToolState::NotAnswering) => (
                theme.t("found, but does not answer", "encontrado, mas não responde"),
                theme.colours.red(),
            ),
            _ => (
                theme.t(
                    "missing: no tool can run",
                    "em falta: nenhuma ferramenta corre",
                ),
                theme.colours.red(),
            ),
        };
        lines.push(Line::from(vec![
            Span::raw("  Podman  "),
            Span::styled(text.to_owned(), style),
        ]));
        if let Some(free) = tools.machine.memory_available_mib {
            lines.push(Line::raw(format!(
                "  {}  {free} MB",
                theme.t("Free memory", "Memória livre")
            )));
        }
        lines.push(Line::styled(
            format!(
                "  {}",
                theme.t(
                    "More: type /doctor in the Session tab.",
                    "Mais: escreve /doctor na aba Conversa."
                )
            ),
            theme.dim(),
        ));
        scrolled(frame, area, lines, focus, &mut self.from);
    }
}

/// What is said after when a run was, unless all went well.
fn how(ended: &str, theme: Theme) -> &'static str {
    match ended {
        "complete" => "",
        "partial" => theme.t(" (in part)", " (em parte)"),
        "failed" => theme.t(" (no result)", " (sem resultado)"),
        _ => theme.t(" (cut short)", " (interrompida)"),
    }
}

/// Everything about one tool.
fn one(module: &ModuleInfo, tools: &Tools, theme: Theme, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from(vec![
            Span::styled(format!("{}  ", sanitize(&module.name)), theme.title()),
            state(module, theme),
        ]),
        Line::raw(""),
    ];
    let mut field = |name: &str, text: &str| {
        lines.push(Line::styled(name.to_owned(), theme.title()));
        lines.extend(paragraph(text, 2, width, Style::new()));
    };
    field(
        theme.t("What it lets you know", "O que permite saber"),
        theme.known(&module.label),
    );
    field(
        theme.t(
            "What a finished run covers",
            "O que uma execução completa cobre",
        ),
        theme.known(&module.scope),
    );
    if let Some(p) = &module.passport {
        field(
            theme.t("Who makes it", "Quem a faz"),
            &format!(
                "{}, {} {}, {}",
                p.publisher,
                theme.t("version", "versão"),
                p.tool_version,
                p.license
            ),
        );
        field(
            theme.t("What it reads while it runs", "O que lê enquanto corre"),
            theme.known(&p.reads),
        );
        let from = if p.downloads_from.is_empty() {
            theme
                .t("nothing to download", "nada a descarregar")
                .to_owned()
        } else {
            p.downloads_from.join(", ")
        };
        field(
            theme.t("Where installing connects to", "Onde a instalação se liga"),
            &from,
        );
    }
    field(theme.t("Image", "Imagem"), &module.image);
    if let Some(date) = module.data_date {
        field(
            theme.t("Its data was fetched", "Dados descarregados"),
            &ago(date, theme),
        );
    }
    if let Some(run) = tools.runs.iter().find(|r| r.module == module.name) {
        field(
            theme.t("Last run here", "Última vez aqui"),
            &format!("{}{}", ago(run.at, theme), how(run.ended, theme)),
        );
    }
    lines.push(Line::raw(""));
    let action = if module.installed {
        theme.t(
            "c  Check this folder with it",
            "c  Verificar a pasta com ela",
        )
    } else {
        theme.t("i  Install it (asks first)", "i  Instalar (pergunta antes)")
    };
    lines.push(Line::styled(action.to_owned(), theme.strong()));
    lines
}
