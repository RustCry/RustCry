//! The screens before the first use: nothing is sent, run or downloaded until
//! the person has chosen here.

use crate::console::{
    draw::{Theme, scrolled, wrap},
    settings::{Lang, Settings},
};
use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::Rect,
    style::Style,
    text::{Line, Span},
};
use rustcry_agent::Model;

/// What was found on this computer.
#[derive(Clone, Debug, Default)]
pub struct Found {
    /// Each program of an AI, and whether it says it is logged in.
    pub accounts: Vec<(String, Option<bool>)>,
    /// The models of the chosen one, and which one that is.
    pub models: Vec<Model>,
    pub of: String,
    /// Whether the rooms of the tools can be made. Not looked at before the
    /// screen about them.
    pub rooms: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Language,
    Ai,
    Model,
    Tools,
    Summary,
}

#[derive(Debug)]
pub struct Setup {
    pub step: Step,
    row: usize,
    pub found: Option<Found>,
    /// Opened before the first use: it cannot be passed over.
    pub first: bool,
    /// Still to be looked at: whether the rooms too. Taken when nothing else
    /// runs.
    pub wanted: Option<bool>,
    /// What was chosen when the screens were opened, to go back to.
    before: Settings,
}

/// What a key asks of the console.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Stay,
    /// Everything was chosen.
    Finish,
    /// Closed without going on. Only when not the first time.
    Close,
}

/// Memory of a room, in MiB. Zero is what each tool asks for.
pub const MEMORY: [u32; 5] = [0, 1024, 2048, 3072, 4096];

/// The value after or before `now` among `all`, going round.
fn turned<T: PartialEq + Clone>(all: &[T], now: &T, forward: bool) -> Option<T> {
    let at = all.iter().position(|v| v == now);
    let step = if forward {
        1
    } else {
        all.len().checked_sub(1)?
    };
    let next = at.map_or(0, |at| (at + step) % all.len());
    all.get(next).cloned()
}

impl Setup {
    pub fn new(first: bool, step: Step, settings: &Settings) -> Self {
        let row = usize::from(step == Step::Language && settings.language == Lang::Pt);
        let wanted = match step {
            Step::Ai | Step::Model => Some(false),
            Step::Tools => Some(true),
            Step::Language | Step::Summary => None,
        };
        Self {
            step,
            row,
            found: None,
            first,
            wanted,
            before: settings.clone(),
        }
    }

    /// What was looked at arrived.
    pub fn looked(&mut self, mut found: Found, settings: &Settings) {
        // The list asked for one program is not offered for another.
        if found.of != settings.ai_program {
            found.models.clear();
            found.of.clone_from(&settings.ai_program);
            if self.step == Step::Model {
                self.wanted = Some(false);
                return;
            }
        }
        let first_time = self.found.is_none();
        found.rooms = found.rooms.or(self.found.as_ref().and_then(|f| f.rooms));
        self.found = Some(found);
        // The one in use stays picked, so that Enter keeps it.
        if first_time && self.step == Step::Ai {
            self.row = self.account_row(settings);
        }
    }

    fn account_row(&self, settings: &Settings) -> usize {
        let accounts = self.accounts();
        if settings.ai_program.is_empty() && !self.first {
            return accounts.len();
        }
        accounts
            .iter()
            .position(|(name, _)| *name == settings.ai_program)
            .unwrap_or(0)
    }

    fn accounts(&self) -> &[(String, Option<bool>)] {
        self.found.as_ref().map_or(&[], |f| &f.accounts)
    }

    fn models(&self) -> &[Model] {
        self.found.as_ref().map_or(&[], |f| &f.models)
    }

    /// The efforts of the chosen model, or else of any of them.
    fn efforts(&self, model: &str) -> Vec<String> {
        let mut all = vec![String::new()];
        let chosen = self.models().iter().find(|m| m.id == model);
        for one in chosen.into_iter().chain(self.models()) {
            for effort in &one.efforts {
                if !all.contains(effort) {
                    all.push(effort.clone());
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        all
    }

    fn go(&mut self, step: Step, settings: &Settings) -> Next {
        self.step = step;
        self.row = match step {
            Step::Language => usize::from(settings.language == Lang::Pt),
            Step::Ai => self.account_row(settings),
            _ => 0,
        };
        match step {
            Step::Ai | Step::Model => {
                let other = |f: &Found| f.of != settings.ai_program;
                if step == Step::Model && self.found.as_ref().is_some_and(other) {
                    self.found = None;
                }
                self.wanted = Some(false);
            }
            Step::Tools => self.wanted = Some(true),
            Step::Language | Step::Summary => self.wanted = None,
        }
        Next::Stay
    }

    /// Takes a key. What is chosen goes into `settings` as it is chosen.
    pub fn key(&mut self, key: KeyCode, settings: &mut Settings) -> Next {
        let rows = match self.step {
            Step::Language | Step::Model | Step::Tools => 2,
            // The accounts, then none.
            Step::Ai => self.accounts().len() + 1,
            Step::Summary => 1,
        };
        match key {
            KeyCode::Up => self.row = self.row.saturating_sub(1),
            KeyCode::Down => self.row = (self.row + 1).min(rows - 1),
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') => {
                self.change(key != KeyCode::Left, settings);
            }
            KeyCode::Enter => {
                return match self.step {
                    Step::Language => {
                        self.change(true, settings);
                        self.go(Step::Ai, settings)
                    }
                    // Nothing is taken before the accounts are known.
                    Step::Ai if self.found.is_none() => Next::Stay,
                    Step::Ai => {
                        let name = self.accounts().get(self.row).map(|a| a.0.clone());
                        settings.choose_program(name.as_deref().unwrap_or_default());
                        let next = if settings.ai_program.is_empty() {
                            Step::Tools
                        } else {
                            Step::Model
                        };
                        self.go(next, settings)
                    }
                    Step::Model => self.go(Step::Tools, settings),
                    Step::Tools => self.go(Step::Summary, settings),
                    Step::Summary => Next::Finish,
                };
            }
            KeyCode::Esc => {
                let back = match self.step {
                    Step::Language if self.first => return Next::Stay,
                    Step::Language => return self.close(settings),
                    Step::Ai => Step::Language,
                    Step::Model => Step::Ai,
                    Step::Tools if settings.ai_program.is_empty() => Step::Ai,
                    Step::Tools => Step::Model,
                    Step::Summary => Step::Tools,
                };
                return self.go(back, settings);
            }
            _ => {}
        }
        Next::Stay
    }

    /// Leaves the screens opened again, with everything as it was.
    pub fn close(&self, settings: &mut Settings) -> Next {
        settings.clone_from(&self.before);
        Next::Close
    }

    fn change(&mut self, forward: bool, settings: &mut Settings) {
        match (self.step, self.row) {
            (Step::Language, row) => {
                settings.language = if row == 0 { Lang::En } else { Lang::Pt };
            }
            // With no list, what was chosen is not to be lost to an arrow.
            (Step::Model, _) if self.models().is_empty() => {}
            (Step::Model, 0) => {
                let mut all = vec![String::new()];
                all.extend(self.models().iter().map(|m| m.id.clone()));
                if let Some(model) = turned(&all, &settings.ai_model, forward) {
                    settings.ai_model = model;
                    // Another model may not have the effort that was chosen.
                    if !self
                        .efforts(&settings.ai_model)
                        .contains(&settings.ai_effort)
                    {
                        settings.ai_effort.clear();
                    }
                }
            }
            (Step::Model, _) => {
                let all = self.efforts(&settings.ai_model);
                if let Some(effort) = turned(&all, &settings.ai_effort, forward) {
                    settings.ai_effort = effort;
                }
            }
            (Step::Tools, 0) => settings.ai_may_check = !settings.ai_may_check,
            (Step::Tools, _) => {
                if let Some(memory) = turned(&MEMORY, &settings.tool_memory_mib, forward) {
                    settings.tool_memory_mib = memory;
                }
            }
            (Step::Ai | Step::Summary, _) => {}
        }
    }
}

pub fn memory_words(mib: u32, theme: Theme) -> String {
    if mib == 0 {
        theme
            .t("what each one asks for", "a que cada uma pede")
            .to_owned()
    } else {
        format!("{mib} MB")
    }
}

pub fn or_of_account(value: &str, theme: Theme) -> &str {
    match value {
        "" => theme.t("that of the account", "o da conta"),
        chosen => chosen,
    }
}

/// What each tool that comes with RustCry is for.
const TOOLS: [(&str, &str); 5] = [
    (
        "Passwords and keys written in files (gitleaks)",
        "Palavras-passe e chaves escritas em ficheiros (gitleaks)",
    ),
    (
        "Libraries with known flaws (osv-scanner)",
        "Bibliotecas com falhas conhecidas (osv-scanner)",
    ),
    (
        "Risky ways of writing code (opengrep)",
        "Formas arriscadas de escrever código (opengrep)",
    ),
    (
        "Web addresses (routes) your program serves (noir)",
        "Endereços web (rotas) que o teu programa serve (noir)",
    ),
    (
        "Which functions there are (opengrep)",
        "Que funções existem (opengrep)",
    ),
];

pub fn draw(frame: &mut Frame<'_>, area: Rect, setup: &Setup, settings: &Settings, theme: Theme) {
    let width = usize::from(area.width.saturating_sub(2)).max(20);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let number = match setup.step {
        Step::Language => 1,
        Step::Ai => 2,
        Step::Model => 3,
        Step::Tools => 4,
        Step::Summary => 5,
    };
    let title = match setup.step {
        Step::Language => theme.t("Language", "Idioma"),
        Step::Ai => theme.t("Which AI helps you?", "Que IA te ajuda?"),
        Step::Model => theme.t("Model and effort", "Modelo e esforço"),
        Step::Tools => theme.t("The tools that check", "As ferramentas que verificam"),
        Step::Summary => theme.t("This is what you chose", "Foi isto que escolheste"),
    };
    lines.push(Line::styled(
        format!(
            "{} {number} {} 5 · {title}",
            theme.t("Step", "Passo"),
            theme.t("of", "de")
        ),
        theme.title(),
    ));
    lines.push(Line::raw(""));
    let mut focus = 0;
    let say = |lines: &mut Vec<Line<'static>>, text: &str, style: Style| {
        lines.extend(
            wrap(text, width)
                .into_iter()
                .map(|part| Line::styled(part, style)),
        );
    };
    let mut row = |lines: &mut Vec<Line<'static>>, at: usize, text: String| {
        let here = at == setup.row;
        if here {
            focus = lines.len();
        }
        let mark = if here { theme.signs().picked } else { " " };
        lines.push(
            Line::from(vec![
                Span::styled(format!("{mark} "), theme.strong()),
                Span::styled(text, if here { theme.strong() } else { Style::new() }),
            ])
            .style(if here {
                theme.colours.row()
            } else {
                Style::new()
            }),
        );
    };
    match setup.step {
        Step::Language => {
            row(&mut lines, 0, "English".to_owned());
            row(&mut lines, 1, "Português (Portugal)".to_owned());
        }
        Step::Ai => {
            say(
                &mut lines,
                theme.t(
                    "What the AI reads leaves this computer for its company, with your account. In each project, you are asked before the first question.",
                    "O que a IA ler sai deste computador para a empresa dela, com a tua conta. Em cada projeto, peço-te autorização antes da primeira pergunta.",
                ),
                Style::new(),
            );
            lines.push(Line::raw(""));
            if setup.found.is_none() {
                say(
                    &mut lines,
                    theme.t("Looking for AI programs…", "A procurar programas de IA…"),
                    theme.dim(),
                );
            } else {
                for (at, (program, logged)) in setup.accounts().iter().enumerate() {
                    let (name, company) = crate::console::who(program);
                    let state = match logged {
                        Some(true) => theme.t("logged in", "sessão iniciada"),
                        Some(false) => theme.t("not logged in", "sem sessão iniciada"),
                        None => theme.t(
                            "could not check the login",
                            "não consegui verificar a sessão",
                        ),
                    };
                    let text = format!("{program:<10} {name} ({company}) · {state}");
                    row(&mut lines, at, text);
                }
                let none = theme.t(
                    "No AI: only the tools, nothing leaves the computer",
                    "Sem IA: só as ferramentas, nada sai do computador",
                );
                row(&mut lines, setup.accounts().len(), none.to_owned());
                if setup.accounts().iter().any(|a| a.1 == Some(false)) {
                    lines.push(Line::raw(""));
                    say(
                        &mut lines,
                        theme.t(
                            "Without a login: run `codex login` or `claude auth login` in another terminal.",
                            "Sem sessão: corre `codex login` ou `claude auth login` noutro terminal.",
                        ),
                        theme.dim(),
                    );
                }
                if setup.accounts().is_empty() {
                    lines.push(Line::raw(""));
                    say(
                        &mut lines,
                        theme.t(
                            "Neither Claude Code nor Codex was found. Install one and log in to use an AI.",
                            "Não encontrei o Claude Code nem o Codex. Para usar uma IA, instala um e inicia sessão.",
                        ),
                        theme.colours.yellow(),
                    );
                }
            }
        }
        Step::Model => {
            let model = or_of_account(&settings.ai_model, theme);
            let effort = or_of_account(&settings.ai_effort, theme);
            row(
                &mut lines,
                0,
                format!("{:<10} < {model} >", theme.t("Model", "Modelo")),
            );
            row(
                &mut lines,
                1,
                format!("{:<10} < {effort} >", theme.t("Effort", "Esforço")),
            );
            let waiting = match &setup.found {
                None => Some(theme.t(
                    "Asking for the list of models…",
                    "A pedir a lista de modelos…",
                )),
                Some(found) if found.models.is_empty() => Some(theme.t(
                    "The program gave no list of models. That of the account is used.",
                    "O programa não deu a lista de modelos. Usa-se o da conta.",
                )),
                Some(_) => None,
            };
            if let Some(text) = waiting {
                say(&mut lines, text, theme.colours.yellow());
            }
            lines.push(Line::raw(""));
            say(
                &mut lines,
                theme.t(
                    "More effort: the AI thinks longer, answers later and uses more of your limit.",
                    "Mais esforço: a IA pensa mais tempo, responde mais tarde e gasta mais do teu limite.",
                ),
                theme.dim(),
            );
        }
        Step::Tools => {
            say(
                &mut lines,
                theme.t(
                    "Each one runs in a closed container (Podman), without network, over a copy. Your code is never run or changed.",
                    "Cada uma corre num contentor isolado (Podman), sem rede, sobre uma cópia. O teu código nunca é executado nem alterado.",
                ),
                Style::new(),
            );
            for (en, pt) in TOOLS {
                say(
                    &mut lines,
                    &format!("  - {}", theme.t(en, pt)),
                    Style::new(),
                );
            }
            let (text, style) = match setup.found.as_ref().and_then(|f| f.rooms) {
                Some(true) => (
                    theme.t("Podman: ready.", "Podman: pronto."),
                    theme.colours.green(),
                ),
                Some(false) => (
                    theme.t(
                        "Podman (which isolates the tools) is missing or needs administrator rights: the tools cannot run yet. /doctor says what is missing.",
                        "O Podman (que isola as ferramentas) falta ou só funciona como administrador: as ferramentas ainda não podem correr. /doctor diz o que falta.",
                    ),
                    theme.colours.yellow(),
                ),
                None => (theme.t("Looking for Podman…", "A procurar o Podman…"), theme.dim()),
            };
            say(&mut lines, text, style);
            lines.push(Line::raw(""));
            let may = if settings.ai_may_check {
                theme.t("without asking", "sem perguntar")
            } else {
                theme.t("only after asking me", "só depois de me perguntar")
            };
            row(
                &mut lines,
                0,
                format!(
                    "{:<28} < {may} >",
                    theme.t("The AI runs these tools", "A IA corre estas ferramentas")
                ),
            );
            let memory = memory_words(settings.tool_memory_mib, theme);
            row(
                &mut lines,
                1,
                format!(
                    "{:<28} < {memory} >",
                    theme.t("Memory for each one", "Memória para cada uma")
                ),
            );
            say(
                &mut lines,
                theme.t(
                    "Tools you added yourself always ask first. Too little memory can make a tool fail: if unsure, leave it as it is.",
                    "As ferramentas que acrescentaste pedem sempre autorização. Com pouca memória uma ferramenta pode falhar: na dúvida, deixa como está.",
                ),
                theme.dim(),
            );
            lines.push(Line::raw(""));
            say(
                &mut lines,
                theme.t(
                    "Nothing is downloaded now. Each tool is downloaded when you install it, in the Coverage tab (key i).",
                    "Nada é descarregado agora. Cada ferramenta é descarregada quando a instalares, no separador Cobertura (tecla i).",
                ),
                theme.dim(),
            );
        }
        Step::Summary => {
            let ai = if settings.ai_program.is_empty() {
                theme.t("none", "nenhuma").to_owned()
            } else {
                format!(
                    "{} · {} {} · {} {}",
                    settings.ai_program,
                    theme.t("model:", "modelo:"),
                    or_of_account(&settings.ai_model, theme),
                    theme.t("effort:", "esforço:"),
                    or_of_account(&settings.ai_effort, theme),
                )
            };
            let label = theme.t("AI", "IA");
            say(&mut lines, &format!("{label:<14} {ai}"), Style::new());
            let may = if settings.ai_may_check {
                theme.t("without asking", "sem perguntar")
            } else {
                theme.t("only after asking you", "só depois de te perguntar")
            };
            let tools = format!(
                "{} {may} · {}: {}",
                theme.t("the AI runs them", "a IA corre-as"),
                theme.t("memory", "memória"),
                memory_words(settings.tool_memory_mib, theme)
            );
            say(
                &mut lines,
                &format!("{:<14} {tools}", theme.t("Tools", "Ferramentas")),
                Style::new(),
            );
            lines.push(Line::raw(""));
            say(
                &mut lines,
                theme.t(
                    "To change any of this later: /setup, or /model and /effort.",
                    "Para mudar isto depois: /setup, ou /model e /effort.",
                ),
                theme.dim(),
            );
            row(&mut lines, 0, theme.t("Start", "Começar").to_owned());
        }
    }
    lines.push(Line::raw(""));
    let keys = if setup.first {
        theme.t(
            "Up/Down choose · Left/Right change · Enter next · Esc back · Ctrl-C leave",
            "Cima/baixo escolher · esquerda/direita mudar · Enter avançar · Esc voltar · Ctrl-C sair",
        )
    } else {
        theme.t(
            "Up/Down choose · Left/Right change · Enter next · Esc back · Ctrl-C close without changing",
            "Cima/baixo escolher · esquerda/direita mudar · Enter avançar · Esc voltar · Ctrl-C fechar sem mudar",
        )
    };
    say(&mut lines, keys, theme.dim());
    let mut from = 0;
    let end = lines.len().min(focus + 4);
    scrolled(frame, area, lines, Some(focus..end), &mut from);
}
