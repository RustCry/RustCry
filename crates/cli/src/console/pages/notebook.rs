//! The Notebook page: what the person keeps about the project.

use super::{Data, Effect, Purpose, Question, coverage::ago};
use crate::console::{
    draw::{Theme, paragraph, scrolled, wrap},
    worker::Job,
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
use rustcry_engine::{Channel, DecisionState, Kind, Note, Resume};

#[derive(Default)]
pub struct NotebookPage {
    picked: usize,
    /// The id of the picked record, which stays when the list changes.
    picked_id: Option<String>,
    from: usize,
}

/// The records that can be picked, in the order they are shown.
fn records(resume: &Resume) -> Vec<&Note> {
    resume
        .goal
        .iter()
        .chain(&resume.todo)
        .chain(resume.decisions.iter().map(|d| &d.note))
        .chain(&resume.questions)
        .chain(&resume.notes)
        .chain(&resume.profile)
        .chain(&resume.profile_draft)
        .collect()
}

impl NotebookPage {
    pub fn step(&mut self, up: bool, by: usize, data: &Data) {
        let Some(resume) = &data.notebook else {
            return;
        };
        let list = records(resume);
        let at = self.at(&list);
        self.picked = if up {
            at.saturating_sub(by)
        } else {
            at.saturating_add(by)
        }
        .min(list.len().saturating_sub(1));
        self.picked_id = list.get(self.picked).map(|n| n.id.clone());
    }

    /// Where the picked record is now.
    fn at(&self, list: &[&Note]) -> usize {
        self.picked_id
            .as_ref()
            .and_then(|id| list.iter().position(|n| n.id == *id))
            .unwrap_or(self.picked)
            .min(list.len().saturating_sub(1))
    }

    pub fn key(&mut self, key: KeyEvent, data: &Data) -> Effect {
        match key.code {
            KeyCode::Up => self.step(true, 1, data),
            KeyCode::Down => self.step(false, 1, data),
            KeyCode::PageUp => self.step(true, 5, data),
            KeyCode::PageDown => self.step(false, 5, data),
            KeyCode::Char('n') => return Effect::Type(Purpose::Note(Kind::Note)),
            KeyCode::Char('t') => return Effect::Type(Purpose::Note(Kind::Todo)),
            KeyCode::Char('q') => return Effect::Type(Purpose::Note(Kind::Question)),
            KeyCode::Char('g') => return Effect::Type(Purpose::Note(Kind::Goal)),
            KeyCode::Esc => return Effect::Leave,
            _ => {}
        }
        let Some(resume) = &data.notebook else {
            return Effect::None;
        };
        let list = records(resume);
        let Some(record) = list.get(self.at(&list)).copied() else {
            return Effect::None;
        };
        let decision = record.decision;
        match key.code {
            KeyCode::Char('a') if decision == Some(DecisionState::Proposed) => Effect::Start(
                Job::Rule {
                    id: record.id.clone(),
                    approve: true,
                    why: None,
                },
                "approve".to_owned(),
            ),
            KeyCode::Char('x')
                if matches!(
                    decision,
                    Some(DecisionState::Proposed | DecisionState::Approved)
                ) =>
            {
                Effect::Type(Purpose::Refuse(record.id.clone()))
            }
            // A decision is not closed: it is approved, rejected or replaced.
            KeyCode::Enter | KeyCode::Char('x') if decision.is_none() => {
                Effect::Ask(Question::Close {
                    id: record.id.clone(),
                    text: record.text.clone(),
                })
            }
            _ => Effect::None,
        }
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, data: &Data, theme: Theme) {
        let area = Rect {
            x: area.x + 1,
            width: area.width.saturating_sub(1),
            ..area
        };
        let width = usize::from(area.width.saturating_sub(2)).max(20);
        let Some(resume) = &data.notebook else {
            let lines = paragraph(&data.waiting(theme), 0, width, theme.dim());
            frame.render_widget(Paragraph::new(lines), area);
            return;
        };
        let list = records(resume);
        let last = list.len().saturating_sub(1);
        self.picked = self.at(&list);
        self.picked_id = list.get(self.picked).map(|n| n.id.clone());
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut focus = None;
        let mut at = 0;
        let decisions: Vec<&Note> = resume.decisions.iter().map(|d| &d.note).collect();
        // Where the work was left comes first; what is empty and only extra is
        // not listed.
        let sections: [(&str, Vec<&Note>, Option<&str>); 6] = [
            (
                theme.t("What the work is for", "Para que é o trabalho"),
                resume.goal.iter().collect(),
                Some(theme.t("Not said yet. g writes it.", "Ainda não dito. g escreve.")),
            ),
            (
                theme.t("To do", "Por fazer"),
                resume.todo.iter().collect(),
                Some(theme.t("Nothing. t adds.", "Nada. t acrescenta.")),
            ),
            (
                theme.t("Decisions", "Decisões"),
                decisions,
                Some(theme.t("None.", "Nenhuma.")),
            ),
            (
                theme.t("Questions", "Perguntas"),
                resume.questions.iter().collect(),
                None,
            ),
            (
                theme.t("Notes", "Notas"),
                resume.notes.iter().collect(),
                None,
            ),
            (
                theme.t("What the project is", "O que é o projeto"),
                resume.profile.iter().chain(&resume.profile_draft).collect(),
                None,
            ),
        ];
        let mut head: Vec<Line<'static>> = Vec::new();
        let since = &resume.since;
        let changed = format!(
            "{} {} {}, {} {}, {} {}.",
            theme.t("Since last time:", "Desde a última vez:"),
            since.added.len(),
            theme.t("new files", "ficheiros novos"),
            since.changed.len(),
            theme.t("changed", "alterados"),
            since.removed.len(),
            theme.t("gone", "apagados"),
        );
        if since.compared_with == "nothing" {
            let text = theme.t(
                "Nothing to compare with yet.",
                "Ainda não há com que comparar.",
            );
            head.extend(paragraph(text, 0, width, theme.dim()));
        } else {
            head.extend(paragraph(&changed, 0, width, theme.dim()));
        }
        let unknown = since.not_seen + since.not_compared;
        if unknown > 0 {
            let text = format!(
                "{unknown} {}",
                theme.t(
                    "file(s) not looked at or not compared: whether they changed is not known.",
                    "ficheiro(s) por ver ou por comparar: não se sabe se mudaram.",
                )
            );
            head.extend(paragraph(&text, 0, width, theme.colours.yellow()));
        }
        head.push(Line::raw(""));
        for (title, list, empty) in sections {
            if list.is_empty() && empty.is_none() {
                continue;
            }
            lines.push(Line::styled(title.to_owned(), theme.title()));
            if let Some(empty) = empty.filter(|_| list.is_empty()) {
                lines.push(Line::styled(format!("  {empty}"), theme.dim()));
            }
            for record in list {
                let here = at == self.picked;
                at += 1;
                let first = lines.len();
                let row = if here {
                    theme.colours.row()
                } else {
                    Style::new()
                };
                let mut text = sanitize_short(&record.text.replace('\n', " "), 2_000);
                // What the AI wrote is never taken for the person's words.
                if record.channel == Channel::Ai {
                    text = format!("({}) {text}", theme.t("AI", "IA"));
                }
                if let Some(state) = record.decision {
                    let word = match state {
                        DecisionState::Proposed => theme.t("proposed", "proposta"),
                        DecisionState::Approved => theme.t("approved", "aprovada"),
                        DecisionState::Rejected => theme.t("rejected", "rejeitada"),
                        DecisionState::Superseded => theme.t("replaced", "substituída"),
                    };
                    text = format!("({word}) {text}");
                }
                if record.to_review {
                    text.push_str(theme.t(
                        "  [what it is about changed]",
                        "  [aquilo de que fala mudou]",
                    ));
                }
                for (n, part) in wrap(&text, width.saturating_sub(4)).into_iter().enumerate() {
                    let mark = if here && n == 0 {
                        format!("{} ", theme.signs().picked)
                    } else {
                        "  ".to_owned()
                    };
                    lines.push(
                        Line::from(vec![Span::styled(mark, theme.strong()), Span::raw(part)])
                            .style(row),
                    );
                }
                lines.push(
                    Line::styled(
                        format!("    {}  {}", sanitize(&record.id), ago(record.at, theme)),
                        theme.dim(),
                    )
                    .style(row),
                );
                if here {
                    focus = Some(first.saturating_sub(1)..lines.len());
                }
            }
            lines.push(Line::raw(""));
            // Under the goal: what changed since the work was left.
            lines.append(&mut head);
        }
        let text = theme.t(
            "n note · q question · /profile <text> says what the project is",
            "n nota · q pergunta · /profile <texto> diz o que é o projeto",
        );
        lines.extend(paragraph(text, 0, width, theme.dim()));
        if self.picked >= last {
            focus = focus.map(|f| f.start..lines.len());
        }
        if self.picked == 0 {
            focus = focus.map(|f| 0..f.end);
        }
        scrolled(frame, area, lines, focus, &mut self.from);
    }
}
