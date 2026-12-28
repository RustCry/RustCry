//! What changed since the folder was last opened.

use crate::{path::RelPath, report::AutoRun};
use serde::Serialize;

/// Differences between this reading of a folder and the previous one.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Changes {
    /// Another session read the folder after this one began and remembered it
    /// first. Nothing of this reading was kept or compared.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
    /// There was no previous reading, so nothing is compared.
    pub first_time: bool,
    /// The rule packs differ, so some differences may come from new knowledge
    /// and not from the project.
    pub rules_changed: bool,
    /// Entries that were not there before.
    pub added: Vec<RelPath>,
    /// Entries whose type, content or link target differ. Files that were not
    /// read are compared by size only.
    pub changed: Vec<RelPath>,
    /// Entries that are gone.
    pub removed: Vec<RelPath>,
    /// Entries known from before that could not be looked for this time. They
    /// are not reported as removed.
    pub not_seen: u64,
    /// Files not read whose size is as before: whether their content changed
    /// is not known.
    pub not_compared: u64,
    /// Auto-start settings that are new or name a different command.
    pub new_autorun: Vec<AutoRun>,
    /// Auto-start settings that look the same but whose file changed.
    pub changed_autorun: Vec<AutoRun>,
    /// Auto-start settings that are gone.
    pub removed_autorun: u64,
}

/// A remembered folder that is no longer where it was and seems to be the one
/// being read.
#[derive(Clone, Debug, Serialize)]
pub struct Elsewhere {
    /// Where it was.
    pub root: String,
    /// Times it was read.
    pub readings: u64,
    /// It is the same folder of the disk, under another path.
    pub same_folder: bool,
    /// Files it had that are here, with the same path and content.
    pub same_files: u64,
}
