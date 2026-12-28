//! The Coverage page: what was looked at and what was not, with the tool
//! that looks at each thing and what this machine has.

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
use rustcry_core::{
    map::State,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{ModuleInfo, ToolState};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct CoveragePage {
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

/// One line of the list: something to look at, and the tool that does.
struct Row<'a> {
    label: &'a str,
    state: Option<State>,
    reason: &'a str,
    module: Option<&'a ModuleInfo>,
}

/// What can be looked at, in the order the map gives it; a tool the map does
/// not speak of yet is still listed.
fn rows(data: &Data) -> Vec<Row<'_>> {
    let modules = data.tools.as_ref().map_or(&[][..], |t| &t.modules[..]);
    let coverage = data.map.as_ref().map_or(&[][..], |m| &m.map.coverage[..]);
    let mut used = vec![false; modules.len()];
    let mut rows: Vec<Row<'_>> = coverage
        .iter()
        .map(|c| {
            let at = (0..modules.len()).find(|&at| {
                used.get(at) == Some(&false)
                    && modules
                        .get(at)
                        .is_some_and(|m| m.capability == c.capability)
            });
            if let Some(used) = at.and_then(|at| used.get_mut(at)) {
                *used = true;
            }
            Row {
                label: &c.label,
                state: Some(c.state),
                reason: &c.reason,
                module: at.and_then(|at| modules.get(at)),
            }
        })
        .collect();
    rows.extend(
        modules
            .iter()
            .zip(used)
            .filter(|(_, used)| !used)
            .map(|(m, _)| Row {
                label: &m.label,
                state: None,
                reason: "",
                module: Some(m),
            }),
    );
    rows
}

impl CoveragePage {
    pub fn step(&mut self, up: bool, by: usize, data: &Data) {
        if self.open {
            self.scroll = if up {
                self.scroll.saturating_sub(by)
            } else {
                self.scroll.saturating_add(by)
            };
            return;
        }
        let count = rows(data).len();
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
            KeyCode::Home => self.step(true, usize::MAX, data),
            KeyCode::End => self.step(false, usize::MAX, data),
            KeyCode::Esc | KeyCode::Backspace if self.open => self.open = false,
            KeyCode::Esc => return Effect::Leave,
            _ => {}
        }
        let listed = rows(data);
        let module = listed
            .get(self.picked.min(listed.len().saturating_sub(1)))
            .and_then(|row| row.module);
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
        let listed = rows(data);
        self.picked = self.picked.min(listed.len().saturating_sub(1));
        if self.open
            && let Some(module) = listed.get(self.picked).and_then(|row| row.module)
        {
            let lines = one(module, tools, theme, width);
            scrolled(frame, area, lines, None, &mut self.scroll);
            return;
        }
        let longest = listed
            .iter()
            .map(|r| Span::raw(sanitize(theme.known(r.label))).width())
            .max()
            .unwrap_or(0)
            .max(20);
        let column = longest + 2;
        // The mark, the state, the tool, when and how many take the rest.
        let wide = width >= 2 + 13 + column + 12 + 14 + 7;
        let mut lines: Vec<Line<'static>> = vec![Line::styled(
            theme.t("WHAT WAS LOOKED AT", "O QUE FOI VISTO").to_owned(),
            theme.title(),
        )];
        let mut focus = None;
        for (at, row) in listed.iter().enumerate() {
            let here = at == self.picked;
            let first = lines.len();
            let style = if here {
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
            let (word, colour) = match row.state {
                Some(State::Complete) => (theme.t("done", "feito"), theme.colours.green()),
                Some(State::Partial) => (theme.t("in part", "em parte"), theme.colours.yellow()),
                Some(State::NotRun) => (theme.t("not done", "por fazer"), theme.colours.red()),
                Some(State::Unavailable) => (theme.t("not possible", "sem como"), theme.dim()),
                None => ("", theme.dim()),
            };
            let label = sanitize(theme.known(row.label));
            let name = row
                .module
                .map_or_else(String::new, |m| sanitize_short(&m.name, 11));
            let (when, found) = row.module.map_or_else(Default::default, |m| {
                let last = tools.runs.iter().find(|r| r.module == m.name);
                let when = if !m.installed {
                    state(m, theme).content.into_owned()
                } else {
                    last.map(|r| format!("{}{}", ago(r.at, theme), how(r.ended, theme)))
                        .unwrap_or_default()
                };
                // The structure reader does not look for flaws.
                let found = last
                    // A run that failed or was cut short found nothing out.
                    .filter(|r| matches!(r.ended, "complete" | "partial"))
                    .filter(|_| m.capability != "structure")
                    .and(data.report.as_ref())
                    .map(|report| {
                        report
                            .findings
                            .iter()
                            .filter(|f| f.finding.module == m.name && f.id == f.cause)
                            .filter(|f| f.rejected.is_none())
                            .count()
                            .to_string()
                    })
                    .unwrap_or_default();
                (when, found)
            });
            let state_word = Span::styled(format!("{word:<13}"), colour);
            if wide {
                let pad = column.saturating_sub(Span::raw(label.as_str()).width());
                lines.push(
                    Line::from(vec![
                        mark,
                        state_word,
                        Span::styled(label, theme.title()),
                        Span::raw(" ".repeat(pad)),
                        Span::raw(format!("{name:<12}")),
                        Span::styled(format!("{when:<14}{found:>5}"), theme.dim()),
                    ])
                    .style(style),
                );
            } else {
                // The label goes on under itself when it does not fit.
                let room = width.saturating_sub(15).max(8);
                let mut parts = wrap(&label, room).into_iter();
                let first_part = Span::styled(parts.next().unwrap_or_default(), theme.title());
                lines.push(Line::from(vec![mark, state_word, first_part]).style(style));
                lines.extend(parts.map(|p| {
                    Line::styled(format!("{}{p}", " ".repeat(15)), theme.title()).style(style)
                }));
                let under = [name, when, found]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ");
                if !under.is_empty() {
                    lines.extend(
                        paragraph(&under, 4, width, theme.dim())
                            .into_iter()
                            .map(|l| l.style(style)),
                    );
                }
            }
            if row.state != Some(State::Complete) && !row.reason.is_empty() {
                lines.extend(
                    paragraph(&theme.reason(row.reason), 4, width, theme.dim())
                        .into_iter()
                        .map(|l| l.style(style)),
                );
            }
            if here {
                focus = Some(if at == 0 { 0 } else { first }..lines.len());
            }
        }
        let start = lines.len();
        lines.push(Line::raw(""));
        if let Some(status) = &data.status {
            let text = if !status.ai_looked {
                theme
                    .t(
                        "AI: has not read this project. Type /audit in the Session tab.",
                        "IA: ainda não leu este projeto. Escreve /audit na aba Conversa.",
                    )
                    .to_owned()
            } else if status.routes == 0 {
                theme
                    .t(
                        "AI: has read part of the project.",
                        "IA: já leu parte do projeto.",
                    )
                    .to_owned()
            } else {
                format!(
                    "{} {} {} {} {}",
                    theme.t("AI: read", "IA: leu"),
                    status.routes.saturating_sub(status.unread),
                    theme.t("of", "de"),
                    status.routes,
                    theme.t(
                        "files that answer requests.",
                        "ficheiros que respondem a pedidos."
                    )
                )
            };
            lines.extend(paragraph(&text, 0, width, Style::new()));
        }
        if let Some(map) = &data.map {
            let files: u64 = map.map.areas.iter().map(|a| a.files).sum();
            let text = format!(
                "{} {files} {} {} {}.",
                theme.t("The project has", "O projeto tem"),
                theme.t("files of its own in", "ficheiros seus em"),
                map.map.areas.len(),
                theme.t("places", "sítios")
            );
            lines.extend(paragraph(&text, 0, width, Style::new()));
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
        if self.picked + 1 >= listed.len() {
            // What is said after the last one is reached with it.
            focus = focus.map(|f| f.start.min(start)..lines.len());
        }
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
