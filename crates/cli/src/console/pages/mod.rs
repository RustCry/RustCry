//! The pages other than the session, and what they ask the console to do.

pub mod coverage;
pub mod findings;
pub mod notebook;
pub mod overlay;
pub mod setup;
pub mod uses;

use super::{
    draw::Theme,
    worker::{Detail, Job, Tools},
};
use rustcry_core::{finding::Severity, path::RelPath};
use rustcry_engine::{Impact, Kind, MapView, Report, Resume, Status};
use std::sync::mpsc;

/// What the pages have to show. Each part is read once and kept until
/// something changes it.
#[derive(Default)]
pub struct Data {
    pub report: Option<Report>,
    /// Nothing was ever checked in this folder.
    pub unchecked: bool,
    pub map: Option<MapView>,
    pub tools: Option<Tools>,
    pub notebook: Option<Resume>,
    pub detail: Option<Detail>,
    pub impact: Option<(RelPath, Impact)>,
    /// Where the work stands: here, how much an AI read.
    pub status: Option<Status>,
    /// Why what a page needs could not be read.
    pub error: Option<String>,
}

impl Data {
    /// What a page says while it has nothing to show.
    pub fn waiting(&self, theme: Theme) -> String {
        self.error
            .clone()
            .unwrap_or_else(|| theme.t("Reading…", "A ler…").to_owned())
    }
}

/// How many flaws are to look at now, and how many are from before and to be
/// confirmed. One count, used everywhere.
pub fn counts(report: &Report) -> (usize, usize) {
    let flaws = report
        .things()
        .filter(|f| f.rejected.is_none() && f.finding.severity != Severity::Info);
    let (before, now): (Vec<_>, Vec<_>) = flaws.partition(|f| f.stale);
    (now.len(), before.len())
}

/// The number each finding is called by. It does not change while the console
/// is on the folder.
#[derive(Default)]
pub struct Numbers {
    ids: Vec<String>,
    by_id: std::collections::HashMap<String, usize>,
}

impl Numbers {
    pub fn add(&mut self, id: &str) {
        if !self.by_id.contains_key(id) {
            self.ids.push(id.to_owned());
            self.by_id.insert(id.to_owned(), self.ids.len());
        }
    }

    pub fn of(&self, id: &str) -> usize {
        self.by_id.get(id).copied().unwrap_or(0)
    }

    pub fn id(&self, number: usize) -> Option<&str> {
        number
            .checked_sub(1)
            .and_then(|at| self.ids.get(at))
            .map(String::as_str)
    }
}

/// What a line typed in a page is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Why a finding is not a problem.
    Reject(String),
    /// A new record of this kind.
    Note(Kind),
    /// Why a decision is turned down.
    Refuse(String),
}

/// A yes or no question.
#[derive(Debug)]
pub enum Question {
    Install(String),
    /// Close this record.
    Close {
        id: String,
        text: String,
    },
    /// Delete this conversation with the AI.
    Forget {
        id: String,
        number: u64,
        first: String,
    },
    /// Send this question to the AI, the first about the folder.
    Send(String),
    /// Run the check the AI asks for; the answer goes back to it.
    Check(mpsc::Sender<bool>),
}

/// What a key on a page asks for.
#[derive(Debug)]
pub enum Effect {
    None,
    /// An engine job, and how to call it while it runs.
    Start(Job, String),
    Type(Purpose),
    Ask(Question),
    /// Show this finding on the Findings page.
    Finding(String),
    /// Ask the AI about a finding: its id, where it is, and whether it is
    /// one the AI suspected itself.
    AskAbout {
        id: String,
        place: String,
        suspicion: bool,
    },
    /// Show which files use this one.
    WhoUses(RelPath),
    /// Back to the session.
    Leave,
}
