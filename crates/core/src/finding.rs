//! What an external tool reported.

use crate::path::RelPath;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How much a finding matters, as stated by the tool or its module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Act on it first.
    High,
    /// Worth fixing.
    Medium,
    /// Minor.
    Low,
    /// For information.
    Info,
}

impl Severity {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Info => "info",
        }
    }

    /// Reads the stored name.
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::High, Self::Medium, Self::Low, Self::Info]
            .into_iter()
            .find(|s| s.as_str() == name)
    }
}

/// One thing a tool reported. It is a claim of that tool, not a proven fact.
#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    /// Module that reported it.
    pub module: String,
    /// The tool's rule.
    pub rule: String,
    /// What the rule looks for. Untrusted text.
    pub title: String,
    /// How much it matters.
    pub severity: Severity,
    /// File concerned.
    pub path: RelPath,
    /// Line in that file, when the tool gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The tool's explanation. Untrusted text, and never kept for tools whose
    /// messages could repeat a secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Something in the project that asks a tool to ignore part of it. It is shown
/// to the person and not obeyed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Suppression {
    /// Module it was aimed at.
    pub module: String,
    /// File that holds it.
    pub path: RelPath,
    /// What it is.
    pub what: String,
}

/// How a run of a module ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// The tool finished and its report covers what it was given.
    Complete,
    /// Some results are usable, but the tool did not cover everything.
    Partial,
    /// There is no result. This is never the same as nothing found.
    Failed,
}

impl RunStatus {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

/// A finding together with the content of its file as the tool saw it.
#[derive(Clone, Debug)]
pub struct Observation {
    /// What was reported.
    pub finding: Finding,
    /// Fingerprint of the file that was given to the tool.
    pub file_sha256: Option<String>,
    /// Where it is, told by what the line says. Absent when the tool gave no
    /// line, or it has nothing on it.
    pub anchor: Option<Anchor>,
}

impl Observation {
    /// What tells its place from another in the same file: the anchor, else the
    /// line number, else nothing.
    pub fn place(&self) -> i64 {
        match &self.anchor {
            Some(anchor) => anchor.place,
            None => i64::from(self.finding.line.unwrap_or(0)),
        }
    }
}

/// Keyed fingerprints of a line and of the code around it. They hold nothing
/// that can be read back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    /// Which line it is, whatever its number. Always below zero.
    pub place: i64,
    /// The code around it, and how many lines say the same.
    pub around: String,
}

/// What one run looked at. It decides which earlier results, not repeated by
/// the run, can stop being listed. Not repeating a result never proves that it
/// was fixed, and when in doubt the result stays, to be confirmed.
pub struct Examined<'a> {
    /// Fingerprint of the tool, its rules and its data.
    pub fingerprint: &'a str,
    /// The tool admitted no gap of its own: nothing was cut or failed midway.
    pub whole: bool,
    /// Every file of the folder reached the tool.
    pub everything: bool,
    /// The files the tool was given, with their content.
    pub given: &'a BTreeMap<RelPath, String>,
    /// Whether a file is known to be gone from the folder.
    pub gone: &'a dyn Fn(&RelPath) -> bool,
}

impl Examined<'_> {
    /// Whether an earlier result at `path`, last seen with these rules, can
    /// stop being listed. Silence from other rules proves nothing, even when
    /// the file was edited too: the flaw may still be in it and the new rules
    /// not look for it.
    pub fn drops(&self, path: &RelPath, seen_with: &str) -> bool {
        if !self.whole {
            return false;
        }
        let same_rules = seen_with == self.fingerprint;
        if path.as_bytes().is_empty() {
            return same_rules && self.everything;
        }
        if self.given.contains_key(path) {
            same_rules
        } else {
            (self.gone)(path)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_is_dropped_only_when_its_place_was_examined_again() {
        let given: BTreeMap<RelPath, String> =
            [(RelPath::from_bytes("seen"), "new".to_owned())].into();
        let gone = |p: &RelPath| p.as_bytes() == b"deleted";
        let run = |whole, everything| Examined {
            fingerprint: "r",
            whole,
            everything,
            given: &given,
            gone: &gone,
        };
        let at = RelPath::from_bytes;
        let full = run(true, true);
        assert!(full.drops(&at("seen"), "r"));
        assert!(full.drops(&at("deleted"), "old rules"));
        assert!(!full.drops(&at("unread"), "r"), "not given to the tool");
        assert!(
            !full.drops(&at("seen"), "old rules"),
            "other rules, whatever happened to the file"
        );
        assert!(
            !run(false, true).drops(&at("deleted"), "r"),
            "a cut run drops nothing"
        );
        assert!(full.drops(&RelPath::root(), "r"));
        assert!(!run(true, false).drops(&RelPath::root(), "r"));
    }
}
