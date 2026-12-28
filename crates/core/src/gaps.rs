//! What a reading of a folder could not look at.
//!
//! Not seeing something proves nothing, so whoever compares readings asks here
//! before saying that a file is gone.

use crate::{
    inventory::{Entry, Status},
    path::RelPath,
    report::Limit,
};
use std::collections::BTreeSet;

/// The holes of one reading.
#[derive(Debug, Default)]
pub struct Gaps {
    /// Folders that were listed but not looked into.
    closed: BTreeSet<Vec<u8>>,
    /// The listing stopped early.
    stopped: bool,
    /// The holes, in words.
    notes: Vec<String>,
}

impl Gaps {
    /// Reads the holes from the entries and the limits reached.
    pub fn new(entries: &[Entry], limits: &[Limit]) -> Self {
        let mut closed = BTreeSet::new();
        let (mut unreadable, mut too_large, mut not_entered) = (0_u64, 0_u64, 0_u64);
        for entry in entries {
            match entry.status {
                Status::Unreadable => unreadable += 1,
                Status::TooLarge => too_large += 1,
                Status::NotEntered => {
                    not_entered += 1;
                    closed.insert(entry.path.as_bytes().to_vec());
                }
                _ => {}
            }
        }
        let mut notes: Vec<String> = [
            (not_entered, "folder(s) could not be looked into"),
            (unreadable, "file(s) could not be read"),
            (too_large, "file(s) are too large to read"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
        notes.extend(limits.iter().map(|l| l.detail.clone()));
        let stopped = limits
            .iter()
            .any(|l| l.what == "max_entries" || l.what == "unreadable_root");
        Self {
            closed,
            stopped,
            notes,
        }
    }

    /// Whether something at `path` could exist without having been listed.
    pub fn could_hide(&self, path: &[u8]) -> bool {
        self.stopped
            || path.iter().enumerate().any(|(at, b)| {
                *b == b'/' && path.get(..at).is_some_and(|p| self.closed.contains(p))
            })
    }

    /// What was not looked at. Empty when the whole folder was.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Whether a file that was once at `path` is known to be gone. `entries`
    /// must be in path order.
    pub fn confirms_gone(&self, entries: &[Entry], path: &RelPath) -> bool {
        !self.could_hide(path.as_bytes()) && entries.binary_search_by(|e| e.path.cmp(path)).is_err()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::EntryKind;

    fn entry(path: &str, status: Status) -> Entry {
        Entry {
            path: RelPath::from_bytes(path),
            kind: EntryKind::File,
            size: 0,
            sha256: None,
            status,
            language: None,
            zone: None,
            binary: false,
            executable: false,
            link_target: None,
        }
    }

    #[test]
    fn a_closed_folder_hides_what_is_under_it_and_nothing_else() {
        let entries = [
            entry("closed", Status::NotEntered),
            entry("open/a", Status::Read),
        ];
        let gaps = Gaps::new(&entries, &[]);
        let gone = |p: &str| gaps.confirms_gone(&entries, &RelPath::from_bytes(p));
        assert!(!gone("closed/x") && !gone("closed/deep/x") && !gone("open/a"));
        assert!(gone("open/b") && gone("closedx/a") && gone("other"));
        assert_eq!(gaps.notes(), ["1 folder(s) could not be looked into"]);

        let stopped = Limit {
            what: "max_entries".into(),
            detail: "stopped".into(),
        };
        assert!(
            !Gaps::new(&entries, &[stopped]).confirms_gone(&entries, &RelPath::from_bytes("other"))
        );
    }
}
