//! The result of opening a folder.

use crate::{inventory::Status, path::RelPath};
use serde::Serialize;
use std::collections::BTreeMap;

/// The action of a person or a program that makes something in the folder run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// Opening the folder in an editor.
    Open,
    /// Starting an AI coding agent in the folder.
    Agent,
    /// Running a version control command.
    Git,
    /// Installing dependencies.
    Install,
    /// Building the project.
    Build,
}

impl Trigger {
    /// A short sentence for people.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Open => "when the folder is opened",
            Self::Agent => "when an AI agent starts in the folder",
            Self::Git => "when a version control command runs",
            Self::Install => "when dependencies are installed",
            Self::Build => "when the project is built",
        }
    }
}

/// Something in the folder that can start a program by itself.
#[derive(Clone, Debug, Serialize)]
pub struct AutoRun {
    /// Identifier of the rule that matched.
    pub rule: String,
    /// What sets it off.
    pub trigger: Trigger,
    /// File that holds it.
    pub path: RelPath,
    /// Short explanation.
    pub title: String,
    /// The command or program named, when the file states it. Untrusted text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The file could not be parsed, so it has to be read by a person.
    pub unparsed: bool,
}

/// Counts that must add up: every entry is in exactly one status.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Totals {
    /// Entries of any kind, the root excluded.
    pub entries: u64,
    /// Regular files.
    pub files: u64,
    /// Directories.
    pub directories: u64,
    /// Symbolic links.
    pub symlinks: u64,
    /// Sockets, pipes and devices.
    pub special: u64,
    /// Sum of the sizes of regular files.
    pub bytes: u64,
    /// Entries per status.
    pub by_status: BTreeMap<Status, u64>,
}

/// Why the inventory is not complete.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Limit {
    /// Which limit was reached.
    pub what: String,
    /// Explanation for people.
    pub detail: String,
}

/// Summary of one folder.
#[derive(Clone, Debug, Default, Serialize)]
pub struct OpenReport {
    /// Counts.
    pub totals: Totals,
    /// Files per guessed language, third-party zones excluded.
    pub languages: BTreeMap<String, u64>,
    /// Entries per zone.
    pub zones: BTreeMap<String, u64>,
    /// Things that can start by themselves.
    pub autorun: Vec<AutoRun>,
    /// Limits that were reached. When not empty, absence proves nothing.
    pub limits: Vec<Limit>,
}
