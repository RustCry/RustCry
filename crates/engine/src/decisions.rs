//! Decisions about a project: what was decided, why, what it replaced and
//! whether the files it is about are still as they were.
//!
//! Who decides is never verified. How each step reached the engine is kept and
//! shown.

use crate::{Engine, EngineError, Note, notes, reading::Project};
use rustcry_core::record::{Channel, DecisionState};
use rustcry_store::{DecisionText, Refused, StoredDecision};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Longest text kept in one field.
const TEXT_CHARS: usize = 2000;
/// Most alternatives or consequences kept.
const ITEMS: usize = 20;

/// One step a decision went through.
#[derive(Clone, Debug, Serialize)]
pub struct Step {
    /// Where it stood from then on.
    pub state: DecisionState,
    /// When, in seconds since 1970.
    pub at: i64,
    /// How it reached the engine.
    pub channel: Channel,
    /// Why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A decision as it stands now.
#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    /// Its name, text, what it is about and whether that changed.
    #[serde(flatten)]
    pub note: Note,
    /// Where it stands.
    pub state: DecisionState,
    /// The reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What else was considered.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<String>,
    /// What follows from it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub consequences: Vec<String>,
    /// Who decided, as written. Not verified.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The decision it takes the place of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// The decision that took its place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// Every step, oldest first.
    pub history: Vec<Step>,
}

/// The decisions of a project.
#[derive(Debug, Serialize)]
pub struct Decisions {
    /// Resolved path of the folder.
    pub root: String,
    /// Them, oldest first.
    pub decisions: Vec<Decision>,
}

/// A decision to keep.
#[derive(Debug)]
pub struct NewDecision<'a> {
    /// What was decided.
    pub text: &'a str,
    /// The reason.
    pub why: Option<&'a str>,
    /// What else was considered.
    pub alternatives: &'a [String],
    /// What follows from it.
    pub consequences: &'a [String],
    /// Who decided.
    pub by: Option<&'a str>,
    /// Files or folders it is about.
    pub about: &'a [PathBuf],
    /// The decision it is to take the place of.
    pub replaces: Option<&'a str>,
    /// It is approved already, not only proposed.
    pub approved: bool,
    /// How the client received it.
    pub channel: Channel,
}

fn refused(refused: Refused, id: &str) -> EngineError {
    match refused {
        Refused::Unknown => EngineError::UnknownDecision(id.to_owned()),
        Refused::Over(state) => EngineError::DecisionOver(id.to_owned(), state.as_str()),
        Refused::ReplacedIsOver(old, state) => EngineError::DecisionOver(old, state.as_str()),
    }
}

fn trimmed(text: &str) -> String {
    text.trim().to_owned()
}

impl Engine {
    /// Keeps a decision, tied to what the files it names are like now.
    pub fn record_decision(
        &self,
        path: &Path,
        new: &NewDecision<'_>,
    ) -> Result<Decision, EngineError> {
        let texts = [Some(new.text), new.why, new.by].into_iter().flatten();
        let listed = new.alternatives.iter().chain(new.consequences);
        if texts
            .chain(listed.map(String::as_str))
            .any(|t| t.trim().chars().count() > TEXT_CHARS)
        {
            return Err(EngineError::TooLong("2000 characters for each text"));
        }
        if new.alternatives.len() > ITEMS || new.consequences.len() > ITEMS {
            return Err(EngineError::TooLong("20 alternatives and 20 consequences"));
        }
        let text = new.text.trim().to_owned();
        if text.is_empty() {
            return Err(EngineError::EmptyNote);
        }
        let place = self.place(path)?;
        let project = self.read(path)?;
        // Checked before anything is written.
        let about = notes::about(&project, new.about)?;
        if let Some((memory, ticket)) = place {
            Self::remember(memory, ticket, &project)?;
        }
        let mut memory = self.memory(&project)?;
        let items = |list: &[String]| {
            list.iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let written = DecisionText {
            text,
            why: new.why.map(trimmed).filter(|s| !s.is_empty()),
            alternatives: items(new.alternatives),
            consequences: items(new.consequences),
            by: new.by.map(trimmed).filter(|s| !s.is_empty()),
        };
        let id = memory
            .add_decision(
                &written,
                new.replaces,
                new.approved,
                new.channel,
                notes::now_ms(),
                &about,
            )?
            .map_err(|why| refused(why, new.replaces.unwrap_or_default()))?;
        self.one_decision(&project, &mut memory, &id)
    }

    /// Approves a decision, or confirms it still holds, or rejects it.
    pub fn rule_decision(
        &self,
        path: &Path,
        id: &str,
        approved: bool,
        reason: Option<&str>,
        channel: Channel,
    ) -> Result<Decision, EngineError> {
        if channel == Channel::Ai {
            return Err(EngineError::ByThePerson);
        }
        let place = self.place(path)?;
        let project = self.read(path)?;
        if let Some((memory, ticket)) = place {
            Self::remember(memory, ticket, &project)?;
        }
        let mut memory = self.memory(&project)?;
        let about = memory
            .choices()?
            .into_iter()
            .find(|d| d.record.id == id)
            .ok_or_else(|| EngineError::UnknownDecision(id.to_owned()))?
            .record
            .about;
        // What the files are like now; one that is gone keeps what it was.
        let now = about
            .into_iter()
            .map(|(path, was)| {
                let is = notes::basis(&project.opened.entries, &path).unwrap_or(was);
                (path, is)
            })
            .collect::<Vec<_>>();
        if reason.is_some_and(|r| r.trim().chars().count() > TEXT_CHARS) {
            return Err(EngineError::TooLong("2000 characters for each text"));
        }
        let reason = reason.map(trimmed).filter(|s| !s.is_empty());
        if let Some(why) = memory.rule_decision(
            id,
            approved,
            reason.as_deref(),
            channel,
            notes::now_ms(),
            &now,
        )? {
            return Err(refused(why, id));
        }
        self.one_decision(&project, &mut memory, id)
    }

    /// Every decision of a folder. Nothing is written down.
    pub fn decisions(&self, path: &Path) -> Result<Decisions, EngineError> {
        let project = self.read(path)?;
        let mut memory = self.memory(&project)?;
        let decisions = self.decisions_now(&project, &mut memory)?;
        Ok(Decisions {
            root: project.root,
            decisions,
        })
    }

    pub(crate) fn decisions_now(
        &self,
        project: &Project,
        memory: &mut rustcry_store::Memory,
    ) -> Result<Vec<Decision>, EngineError> {
        let stored = memory.choices()?;
        stored
            .into_iter()
            .map(|d| Self::stand(project, memory, d))
            .collect()
    }

    fn one_decision(
        &self,
        project: &Project,
        memory: &mut rustcry_store::Memory,
        id: &str,
    ) -> Result<Decision, EngineError> {
        self.decisions_now(project, memory)?
            .into_iter()
            .find(|d| d.note.id == id)
            .ok_or_else(|| EngineError::UnknownDecision(id.to_owned()))
    }

    fn stand(
        project: &Project,
        memory: &mut rustcry_store::Memory,
        stored: StoredDecision,
    ) -> Result<Decision, EngineError> {
        let state = stored.state();
        let mut note = notes::seen(project, memory, &stored.record)?;
        // What a decision that no longer counts was about needs no review.
        note.to_review &= !state.is_over();
        Ok(Decision {
            note,
            state,
            why: stored.why,
            alternatives: stored.alternatives,
            consequences: stored.consequences,
            by: stored.by,
            replaces: stored.replaces,
            replaced_by: stored.replaced_by,
            history: stored
                .rulings
                .into_iter()
                .map(|r| Step {
                    state: r.state,
                    at: r.at_ms / 1000,
                    channel: r.channel,
                    reason: r.reason,
                })
                .collect(),
        })
    }
}
