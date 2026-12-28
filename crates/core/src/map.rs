//! What is in a project, and how much of it the engine has looked at.
//!
//! The map never claims more than was done: every capability carries a state
//! and a reason, and a capability nobody provides is listed as unavailable.

use crate::{
    inventory::{Entry, EntryKind, Status},
    path::RelPath,
    report::OpenReport,
};
use serde::Serialize;
use std::collections::BTreeMap;

/// How far a capability got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Done for everything it applies to.
    Complete,
    /// Done for part of it, or only approximately.
    Partial,
    /// Nothing installed can do it.
    Unavailable,
    /// It could be done and was not.
    NotRun,
}

/// One thing the engine can know about a project.
#[derive(Clone, Debug, Serialize)]
pub struct Coverage {
    /// Stable identifier.
    pub capability: String,
    /// Name for people.
    pub label: String,
    /// How far it got.
    pub state: State,
    /// Why, in one sentence.
    pub reason: String,
}

impl Coverage {
    /// Builds one line of coverage.
    pub fn new(capability: &str, label: &str, state: State, reason: impl Into<String>) -> Self {
        Self {
            capability: capability.into(),
            label: label.into(),
            state,
            reason: reason.into(),
        }
    }
}

/// A file that says what a part of the project is, such as a package manifest.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Part {
    /// Broad kind, defined by the rule packs.
    pub kind: String,
    /// What it is, for people.
    pub label: String,
    /// The file that shows it.
    pub path: RelPath,
}

/// A top folder of the project, or its root.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Area {
    /// Folder name. Empty for files at the root.
    pub path: RelPath,
    /// Files of the project itself.
    pub files: u64,
    /// Their total size.
    pub bytes: u64,
    /// Files per language, guessed from names.
    pub languages: BTreeMap<String, u64>,
}

/// The map of a project.
#[derive(Clone, Debug, Serialize)]
pub struct Map {
    /// Top folders, largest first. Third-party and generated zones are not
    /// part of any area.
    pub areas: Vec<Area>,
    /// Parts recognised by the rule packs.
    pub parts: Vec<Part>,
    /// What the settings files declare.
    pub declared: Vec<Declared>,
    /// Settings files that declare things and could not be read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub undeclared: Vec<RelPath>,
    /// Text files the packs do not recognise, by extension.
    pub unknown_types: BTreeMap<String, u64>,
    /// Files that are not text.
    pub binary_files: u64,
    /// What was and was not looked at.
    pub coverage: Vec<Coverage>,
}

/// Builds the map from one reading of a folder. `modules` holds the coverage
/// lines that depend on external tools.
pub fn build(
    entries: &[Entry],
    report: &OpenReport,
    mut parts: Vec<Part>,
    modules: Vec<Coverage>,
) -> Map {
    let mut areas: BTreeMap<RelPath, Area> = BTreeMap::new();
    let mut unknown_types = BTreeMap::new();
    let mut binary_files = 0;
    let mut own_files = 0_u64;
    let mut named = 0_u64;

    for entry in entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && e.zone.is_none())
    {
        own_files += 1;
        let bytes = entry.path.as_bytes();
        let top = bytes
            .iter()
            .position(|b| *b == b'/')
            .and_then(|at| bytes.get(..at))
            .unwrap_or_default();
        let top = RelPath::from_bytes(top);
        let area = areas.entry(top.clone()).or_insert_with(|| Area {
            path: top,
            ..Area::default()
        });
        area.files += 1;
        area.bytes = area.bytes.saturating_add(entry.size);
        if let Some(language) = &entry.language {
            named += 1;
            *area.languages.entry(language.clone()).or_default() += 1;
        }
        if entry.binary {
            binary_files += 1;
        } else if entry.language.is_none() && entry.status == Status::Read {
            *unknown_types
                .entry(extension(entry.path.name()))
                .or_default() += 1;
        }
    }
    let mut areas: Vec<Area> = areas.into_values().collect();
    areas.sort_by(|a, b| b.files.cmp(&a.files).then(a.path.cmp(&b.path)));
    parts.sort();

    let mut coverage = vec![inventory_coverage(report), autorun_coverage(report)];
    // Without the whole listing, seeing none does not say there are none.
    let listed =
        report.limits.is_empty() && !report.totals.by_status.contains_key(&Status::NotEntered);
    coverage.push(match (own_files, named) {
        (0, _) if listed => Coverage::new(
            "languages",
            "Languages",
            State::Complete,
            "no files of its own",
        ),
        (0, _) => Coverage::new(
            "languages",
            "Languages",
            State::Partial,
            "the folder was not listed in full",
        ),
        (total, n) => Coverage::new(
            "languages",
            "Languages",
            State::Partial,
            format!("guessed from names: {n} of {total} files recognised"),
        ),
    });
    coverage.extend(modules);
    for (capability, label) in [
        ("structure", "Functions and classes"),
        ("behaviour", "Data and how parts connect"),
        ("permissions", "Who is allowed to do what"),
    ] {
        if coverage.iter().any(|line| line.capability == capability) {
            continue; // A module offers it.
        }
        coverage.push(Coverage::new(
            capability,
            label,
            State::Unavailable,
            "nothing installed reads this yet",
        ));
    }
    Map {
        declared: Vec::new(),
        undeclared: Vec::new(),
        areas,
        parts,
        unknown_types,
        binary_files,
        coverage,
    }
}

fn inventory_coverage(report: &OpenReport) -> Coverage {
    let count = |status| report.totals.by_status.get(&status).copied().unwrap_or(0);
    let mut gaps = Vec::new();
    for (status, what) in [
        (Status::TooLarge, "too large"),
        (Status::Unreadable, "unreadable"),
        (Status::NotEntered, "folders not entered"),
    ] {
        if count(status) > 0 {
            gaps.push(format!("{} {what}", count(status)));
        }
    }
    let zoned: u64 = report.zones.values().sum();
    if zoned > 0 {
        gaps.push(format!(
            "{zoned} entries in third-party, generated or version control folders"
        ));
    }
    gaps.extend(report.limits.iter().map(|l| l.detail.clone()));
    if gaps.is_empty() {
        Coverage::new("inventory", "Files", State::Complete, "every file was read")
    } else {
        Coverage::new("inventory", "Files", State::Partial, gaps.join("; "))
    }
}

fn autorun_coverage(report: &OpenReport) -> Coverage {
    let unparsed = report.autorun.iter().filter(|a| a.unparsed).count();
    let label = "What starts by itself";
    let count = |status| report.totals.by_status.get(&status).copied().unwrap_or(0);
    let mut gaps = Vec::new();
    if unparsed > 0 {
        gaps.push(format!("{unparsed} file(s) need a person to read them"));
    }
    if count(Status::Unreadable) + count(Status::NotEntered) > 0 {
        gaps.push("what could not be read was not looked at".to_owned());
    }
    if !report.limits.is_empty() {
        gaps.push("the folder was not listed in full".to_owned());
    }
    // There only the few settings that act from anywhere are looked for.
    if ["third_party", "build_output"]
        .iter()
        .any(|zone| report.zones.contains_key(*zone))
    {
        gaps.push("folders of libraries and built files are looked at only in part".to_owned());
    }
    if !gaps.is_empty() {
        Coverage::new("autorun", label, State::Partial, gaps.join("; "))
    } else {
        Coverage::new(
            "autorun",
            label,
            State::Complete,
            "for the known kinds of setting only",
        )
    }
}

fn extension(name: &[u8]) -> String {
    let name = String::from_utf8_lossy(name);
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!(".{}", extension.to_lowercase()),
        _ => "(no extension)".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, language: Option<&str>) -> Entry {
        Entry {
            path: RelPath::from_bytes(path.as_bytes()),
            kind: EntryKind::File,
            size: 3,
            sha256: None,
            status: Status::Read,
            language: language.map(str::to_owned),
            zone: None,
            binary: false,
            executable: false,
            link_target: None,
        }
    }

    #[test]
    fn unknown_files_are_named_and_nothing_is_overclaimed() {
        let entries = [
            file("a/x.zzz", None),
            file("a/y.q", Some("Q")),
            file("top", None),
        ];
        let map = build(&entries, &OpenReport::default(), Vec::new(), Vec::new());
        assert_eq!(map.unknown_types.get(".zzz"), Some(&1));
        assert_eq!(map.unknown_types.get("(no extension)"), Some(&1));
        assert_eq!(map.areas.len(), 2);
        let state = |id: &str| {
            map.coverage
                .iter()
                .find(|c| c.capability == id)
                .map(|c| c.state)
        };
        assert_eq!(state("structure"), Some(State::Unavailable));
        assert_eq!(state("languages"), Some(State::Partial));
    }

    #[test]
    fn what_was_not_looked_into_is_not_called_whole() {
        let mut report = OpenReport::default();
        let state = |report: &OpenReport, id: &str| {
            build(&[], report, Vec::new(), Vec::new())
                .coverage
                .iter()
                .find(|c| c.capability == id)
                .map(|c| c.state)
        };
        assert_eq!(state(&report, "languages"), Some(State::Complete));
        assert_eq!(state(&report, "autorun"), Some(State::Complete));
        report.totals.by_status.insert(Status::NotEntered, 1);
        assert_eq!(state(&report, "languages"), Some(State::Partial));
        let mut report = OpenReport::default();
        report.zones.insert("third_party".into(), 3);
        assert_eq!(state(&report, "autorun"), Some(State::Partial));
    }
}

/// What a settings file of the project declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredKind {
    /// Something the project runs as a part of its own.
    Service,
    /// Where it starts.
    Entry,
    /// Something from outside it uses.
    Dependency,
    /// A leading name its code is known by, and the folder it stands for.
    Name,
}

/// One declaration. It is what the file says, not what happens when it runs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Declared {
    /// What kind of thing.
    pub kind: DeclaredKind,
    /// The file that says it.
    pub path: RelPath,
    /// Its name. Text of the project, with credentials filtered out.
    pub name: String,
    /// What goes with the name, such as a command or a version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The line, when the way of reading gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}
