//! What a person keeps about a project, and picking the work up again.

use crate::{AI_MODULE, Decision, Engine, EngineError, reading::Project};
use rustcry_core::{
    finding::Severity,
    gaps::Gaps,
    history::Changes,
    inventory::{Entry, EntryKind, Status},
    map::{Coverage, State},
    path::RelPath,
    record::{Channel, DecisionState, Kind},
    text::hex,
};
use rustcry_store::{Memory, Record};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Longest text kept in one record.
const TEXT_CHARS: usize = 2000;
/// Notes and explanations shown when picking the work up, the latest ones.
const NOTES_SHOWN: usize = 5;

/// How what a record is about compares with what it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum AboutState {
    /// As it was.
    Same,
    /// Different.
    Changed,
    /// Not there.
    Gone,
    /// It could not be looked at, so nothing is said about it.
    Unknown,
    /// Not there, and exactly one new file has the same content.
    Moved {
        /// Where that file is.
        to: RelPath,
    },
}

/// Something a record is about.
#[derive(Clone, Debug, Serialize)]
pub struct About {
    /// File or folder.
    pub path: RelPath,
    /// How it compares with when the record was written.
    #[serde(flatten)]
    pub state: AboutState,
}

/// A record as it stands now.
#[derive(Clone, Debug, Serialize)]
pub struct Note {
    /// Short name, to close it.
    pub id: String,
    /// What it is.
    pub kind: Kind,
    /// What it says.
    pub text: String,
    /// When it was written, in seconds since 1970.
    pub at: i64,
    /// How it reached the engine. Who wrote it is never verified.
    pub channel: Channel,
    /// What it is about.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<About>,
    /// Something it is about is no longer as it was.
    pub to_review: bool,
    /// It was closed.
    pub closed: bool,
    /// Where it stands, when it is a decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<DecisionState>,
}

/// What differs in the folder since the work was last noted.
#[derive(Debug, Serialize)]
pub struct Since {
    /// Compared with the latest note, else with the latest reading.
    pub compared_with: &'static str,
    /// When that was, in seconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// Not there then.
    pub added: Vec<RelPath>,
    /// Different now.
    pub changed: Vec<RelPath>,
    /// Gone.
    pub removed: Vec<RelPath>,
    /// Known before and not looked for this time: not reported as gone.
    pub not_seen: u64,
    /// Files not read, of the same size: whether they changed is not known.
    pub not_compared: u64,
}

/// Counts of the results in memory. Nothing is run to get them.
#[derive(Debug, Default, Serialize)]
pub struct Results {
    /// Current flaws to look at.
    pub open: usize,
    /// Current information, such as addresses the program answers.
    pub information: usize,
    /// From before, to be confirmed.
    pub to_confirm: usize,
    /// Rejected by a person.
    pub rejected: usize,
}

/// The last run of a tool.
#[derive(Debug, Serialize)]
pub struct LastRun {
    /// Module name.
    pub module: String,
    /// When it started, in seconds since 1970.
    pub at: i64,
    /// How it ended: `complete`, `partial`, `failed` or `interrupted`.
    pub ended: &'static str,
}

/// Where the work on a folder was left.
#[derive(Debug, Serialize)]
pub struct Resume {
    /// Resolved path of the folder.
    pub root: String,
    /// The file or folder the answer was narrowed to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<RelPath>,
    /// What the project is, as the person last said or confirmed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<Note>,
    /// A description the AI wrote after that, which the person has not
    /// confirmed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_draft: Option<Note>,
    /// What the work is for, as last said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<Note>,
    /// What changed in the folder.
    pub since: Since,
    /// Decisions in force, and those proposed and not yet approved.
    pub decisions: Vec<Decision>,
    /// Left to do.
    pub todo: Vec<Note>,
    /// Not known yet.
    pub questions: Vec<Note>,
    /// The latest notes and explanations.
    pub notes: Vec<Note>,
    /// Tool results in memory.
    pub results: Results,
    /// The last run of each tool.
    pub runs: Vec<LastRun>,
    /// What has not been looked at, or only in part.
    pub not_covered: Vec<Coverage>,
}

/// What to keep.
#[derive(Debug)]
pub struct NewNote<'a> {
    /// What it is.
    pub kind: Kind,
    /// What it says.
    pub text: &'a str,
    /// Files or folders of the project it is about.
    pub about: &'a [PathBuf],
    /// How the client received it.
    pub channel: Channel,
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn entry<'a>(entries: &'a [Entry], path: &RelPath) -> Option<&'a Entry> {
    let at = entries.binary_search_by(|e| e.path.cmp(path)).ok()?;
    entries.get(at)
}

/// The folder as it is now.
struct Now<'a> {
    entries: &'a [Entry],
    gaps: Gaps,
    /// What differs from the latest reading.
    pending: Changes,
}

/// A file or folder as one string, to be compared later. `size:` marks a file
/// whose content was not read.
pub(crate) fn basis(entries: &[Entry], path: &RelPath) -> Option<String> {
    let found = entry(entries, path)?;
    if found.kind != EntryKind::Directory {
        return Some(match &found.sha256 {
            Some(sha) => sha.clone(),
            None => format!("size:{}", found.size),
        });
    }
    let mut all = Vec::new();
    for e in inside_of(entries, path) {
        all.extend_from_slice(e.path.as_bytes());
        all.push(0);
        all.extend_from_slice(&e.size.to_le_bytes());
        all.extend_from_slice(e.sha256.as_deref().unwrap_or_default().as_bytes());
        // A link sent somewhere else changes what is under the folder.
        if let Some(target) = &e.link_target {
            all.extend_from_slice(target.as_bytes());
        }
        all.push(0);
    }
    Some(hex(&Sha256::digest(&all)))
}

fn inside_of<'a>(entries: &'a [Entry], folder: &RelPath) -> impl Iterator<Item = &'a Entry> {
    let mut prefix = folder.as_bytes().to_vec();
    prefix.push(b'/');
    entries
        .iter()
        .filter(move |e| e.path.as_bytes().starts_with(&prefix))
}

/// How what a record is about compares with what it was. `new` are the paths
/// that were not there when the record was written.
fn state(now: &Now<'_>, path: &RelPath, was: &str, new: &BTreeSet<RelPath>) -> AboutState {
    match basis(now.entries, path) {
        Some(found) if found == was => {
            // The same size, or folder listing, says nothing of what was not read.
            let closed = entry(now.entries, path)
                .is_some_and(|e| matches!(e.status, Status::Unreadable | Status::NotEntered));
            let unread = closed
                || found.starts_with("size:")
                || inside_of(now.entries, path).any(|e| {
                    matches!(
                        e.status,
                        Status::Unreadable | Status::TooLarge | Status::NotEntered | Status::Listed
                    ) && e.sha256.is_none()
                        && e.kind != EntryKind::Symlink
                });
            if unread {
                AboutState::Unknown
            } else {
                AboutState::Same
            }
        }
        // A content and a size cannot be compared with each other.
        Some(found) if found.starts_with("size:") != was.starts_with("size:") => {
            AboutState::Unknown
        }
        Some(_) => AboutState::Changed,
        None if now.gaps.could_hide(path.as_bytes()) => AboutState::Unknown,
        None => {
            // A file that was already there is a copy, not where this one went.
            let mut same = now
                .entries
                .iter()
                .filter(|e| e.size > 0 && e.sha256.as_deref() == Some(was));
            match (same.next(), same.next()) {
                (Some(one), None) if new.contains(&one.path) => AboutState::Moved {
                    to: one.path.clone(),
                },
                _ => AboutState::Gone,
            }
        }
    }
}

/// What the files and folders a person named are like now.
pub(crate) fn about(
    project: &Project,
    given: &[PathBuf],
) -> Result<Vec<(RelPath, String)>, EngineError> {
    let entries = &project.opened.entries;
    given
        .iter()
        .map(|given| {
            inside(&project.opened.root, given)
                .and_then(|p| basis(entries, &p).map(|b| (p, b)))
                .ok_or_else(|| EngineError::NotInProject(given.clone()))
        })
        .collect()
}

/// A record compared with the folder as it is now. Writes nothing.
pub(crate) fn seen(
    project: &Project,
    memory: &mut Memory,
    record: &Record,
) -> Result<Note, EngineError> {
    let now = look(memory, project)?;
    view(record, &now, memory)
}

/// The path, inside the project, that a person named.
fn inside(root: &Path, given: &Path) -> Option<RelPath> {
    let relative = if given.is_absolute() {
        given.strip_prefix(root).ok()?
    } else {
        given
    };
    let mut clean = PathBuf::new();
    for part in relative.components() {
        match part {
            Component::Normal(name) => clean.push(name),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then(|| RelPath::from_bytes(clean.as_os_str().as_bytes()))
}

fn view(record: &Record, now: &Now<'_>, memory: &Memory) -> Result<Note, EngineError> {
    let new: BTreeSet<RelPath> = match record.reading {
        Some(reading) if !record.about.is_empty() => memory
            .differences_since(reading, &now.pending)?
            .added
            .into_iter()
            .collect(),
        _ => BTreeSet::new(),
    };
    let about: Vec<About> = record
        .about
        .iter()
        .map(|(path, was)| About {
            path: path.clone(),
            state: state(now, path, was, &new),
        })
        .collect();
    Ok(Note {
        id: record.id.clone(),
        kind: record.kind,
        text: record.text.clone(),
        at: record.at_ms / 1000,
        channel: record.channel,
        to_review: about.iter().any(|a| a.state != AboutState::Same),
        about,
        closed: record.closed_ms.is_some(),
        decision: None,
    })
}

fn look<'a>(memory: &mut Memory, project: &'a Project) -> Result<Now<'a>, EngineError> {
    let opened = &project.opened;
    Ok(Now {
        entries: &opened.entries,
        gaps: Gaps::new(&opened.entries, &opened.report.limits),
        pending: memory.compare(&opened.entries, &opened.report)?,
    })
}

impl Engine {
    /// Keeps a goal, note or thing to do about a folder, tied to what the files
    /// it names are like now. It also reads the folder, so that what changes
    /// from here on can be told.
    pub fn note(&self, path: &Path, new: &NewNote<'_>) -> Result<Note, EngineError> {
        let text = new.text.trim().to_owned();
        if text.is_empty() {
            return Err(EngineError::EmptyNote);
        }
        if text.chars().count() > TEXT_CHARS {
            return Err(EngineError::TooLong("2000 characters"));
        }
        let place = self.place(path)?;
        let project = self.read(path)?;
        // Checked before anything is written.
        let about = about(&project, new.about)?;
        if let Some((memory, ticket)) = place {
            Self::remember(memory, ticket, &project)?;
        }
        let mut memory = self.memory(&project)?;
        let id = memory.add_record(new.kind, &text, new.channel, now_ms(), &about)?;
        Self::record_of(&mut memory, &project, &id)
    }

    /// Closes a record. Nothing is deleted.
    pub fn close_note(&self, path: &Path, id: &str, channel: Channel) -> Result<Note, EngineError> {
        if channel == Channel::Ai {
            return Err(EngineError::ByThePerson);
        }
        let project = self.read(path)?;
        let mut memory = self.memory(&project)?;
        if !memory.close_record(id, channel, now_ms())? {
            return Err(EngineError::UnknownNote(id.to_owned()));
        }
        Self::record_of(&mut memory, &project, id)
    }

    /// The records that are not closed, as they stand now.
    pub(crate) fn open_records(
        &self,
        project: &Project,
        memory: &mut Memory,
    ) -> Result<Vec<Note>, EngineError> {
        let stand: BTreeMap<String, DecisionState> = memory
            .choices()?
            .into_iter()
            .map(|d| (d.record.id.clone(), d.state()))
            .collect();
        let now = look(memory, project)?;
        let mut records = memory.records()?;
        records.retain(|r| r.closed_ms.is_none() && !stand.get(&r.id).is_some_and(|s| s.is_over()));
        records
            .iter()
            .map(|r| {
                let mut note = view(r, &now, memory)?;
                note.decision = stand.get(&r.id).copied();
                Ok(note)
            })
            .collect()
    }

    fn record_of(memory: &mut Memory, project: &Project, id: &str) -> Result<Note, EngineError> {
        let now = look(memory, project)?;
        let records = memory.records()?;
        let record = records
            .iter()
            .find(|r| r.id == id)
            .ok_or_else(|| EngineError::UnknownNote(id.to_owned()))?;
        view(record, &now, memory)
    }

    /// Where the work was left: the goal, what changed since it was last noted,
    /// what is left to do and what the tools still report. With `about`, only
    /// what concerns that file or folder. Nothing in the folder is run, and
    /// nothing is written down: asking again gives the same answer.
    pub fn resume(&self, path: &Path, about: Option<&Path>) -> Result<Resume, EngineError> {
        let project = self.read(path)?;
        self.resume_with(&project, about, NOTES_SHOWN)
    }

    /// The same about the whole folder, with every open note and not only the
    /// latest.
    pub fn resume_whole(&self, path: &Path) -> Result<Resume, EngineError> {
        let project = self.read(path)?;
        self.resume_whole_for(&project)
    }

    pub(crate) fn resume_whole_for(&self, project: &Project) -> Result<Resume, EngineError> {
        self.resume_with(project, None, usize::MAX)
    }

    fn resume_with(
        &self,
        project: &Project,
        about: Option<&Path>,
        shown: usize,
    ) -> Result<Resume, EngineError> {
        let mut memory = self.memory(project)?;
        let now = look(&mut memory, project)?;
        let narrowed = match about {
            Some(given) => Some(
                inside(&project.opened.root, given)
                    .ok_or_else(|| EngineError::NotInProject(given.to_path_buf()))?,
            ),
            None => None,
        };
        let concerns = |path: &RelPath| match &narrowed {
            Some(only) => {
                path == only
                    || path
                        .as_bytes()
                        .strip_prefix(only.as_bytes())
                        .is_some_and(|rest| rest.starts_with(b"/"))
            }
            None => true,
        };

        let records = memory.records()?;
        // A decision is often written down after the change it is about: it
        // must not hide that change, so it marks the place only when there is
        // nothing else.
        let marks = |decisions: bool| {
            records
                .iter()
                .rev()
                .filter(|r| decisions || r.kind != Kind::Decision)
                .find_map(|r| r.reading.map(|reading| (reading, r.at_ms / 1000)))
        };
        let latest = marks(false).or_else(|| marks(true));
        let (compared_with, anchor) = match latest {
            Some(latest) => ("latest_note", Some(latest)),
            None => match memory.latest_reading()? {
                Some(reading) => ("latest_reading", Some(reading)),
                None => ("nothing", None),
            },
        };
        let mut differences = match anchor {
            Some((reading, _)) => memory.differences_since(reading, &now.pending)?,
            None => Default::default(),
        };
        for list in [
            &mut differences.added,
            &mut differences.changed,
            &mut differences.removed,
        ] {
            list.retain(|p| concerns(p));
        }
        let compared = anchor.is_some();
        let since = Since {
            compared_with,
            at: anchor.map(|a| a.1),
            added: differences.added,
            changed: differences.changed,
            removed: differences.removed,
            not_seen: if compared { now.pending.not_seen } else { 0 },
            not_compared: if compared {
                now.pending.not_compared
            } else {
                0
            },
        };

        // A goal is for the whole project; the rest may be narrowed.
        let goal = records
            .iter()
            .rev()
            .find(|r| r.kind == Kind::Goal && r.closed_ms.is_none())
            .map(|r| view(r, &now, &memory))
            .transpose()?;
        let described: Vec<_> = records
            .iter()
            .filter(|r| r.kind == Kind::Profile && r.closed_ms.is_none())
            .collect();
        let confirmed = described.iter().rposition(|r| r.channel != Channel::Ai);
        let profile = confirmed
            .and_then(|at| described.get(at))
            .map(|r| view(r, &now, &memory))
            .transpose()?;
        let profile_draft = described
            .iter()
            .skip(confirmed.map_or(0, |at| at + 1))
            .last()
            .map(|r| view(r, &now, &memory))
            .transpose()?;
        let open = records
            .iter()
            .filter(|r| r.closed_ms.is_none())
            .filter(|r| narrowed.is_none() || r.about.iter().any(|(p, _)| concerns(p)))
            .map(|r| view(r, &now, &memory))
            .collect::<Result<Vec<Note>, _>>()?;
        let of =
            |kind: Kind| -> Vec<Note> { open.iter().filter(|n| n.kind == kind).cloned().collect() };
        let (todo, questions) = (of(Kind::Todo), of(Kind::Question));
        let mut notes: Vec<Note> = open
            .iter()
            .filter(|n| matches!(n.kind, Kind::Note | Kind::Explanation))
            .cloned()
            .collect();
        notes.reverse();
        if narrowed.is_none() {
            notes.truncate(shown);
        }

        let mut decisions = self.decisions_now(project, &mut memory)?;
        decisions.retain(|d| {
            !d.state.is_over()
                && (narrowed.is_none() || d.note.about.iter().any(|a| concerns(&a.path)))
        });

        let mut runs = Vec::new();
        for module in memory.modules_run()? {
            if module == AI_MODULE {
                continue;
            }
            if let Some(check) = memory.last_check(&module)? {
                let ended = match check.category.as_deref() {
                    Some("interrupted") => "interrupted",
                    _ => check.status.as_str(),
                };
                runs.push(LastRun {
                    module,
                    at: check.started_ms / 1000,
                    ended,
                });
            }
        }
        let root = project.root.clone();
        let report = self.collect(project, &memory)?;
        let mut results = Results::default();
        for item in report.things().filter(|f| concerns(&f.finding.path)) {
            if item.rejected.is_some() {
                results.rejected += 1;
            } else if item.stale {
                results.to_confirm += 1;
            } else if item.finding.severity == Severity::Info {
                results.information += 1;
            } else {
                results.open += 1;
            }
        }
        Ok(Resume {
            root,
            about: narrowed,
            profile,
            profile_draft,
            goal,
            since,
            decisions,
            todo,
            questions,
            notes,
            results,
            runs,
            not_covered: report
                .coverage
                .into_iter()
                .filter(|c| c.state != State::Complete)
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn under_lib(name: &str, kind: EntryKind, target: Option<&str>) -> Entry {
        Entry {
            path: RelPath::from_bytes(format!("lib/{name}")),
            kind,
            size: 2,
            sha256: (kind == EntryKind::File).then(|| "same".to_owned()),
            status: Status::Read,
            language: None,
            zone: None,
            binary: false,
            executable: false,
            link_target: target.map(RelPath::from_bytes),
        }
    }

    /// A link sent elsewhere keeps its length and changes what the folder holds.
    #[test]
    fn a_folder_changes_when_a_link_inside_it_is_sent_elsewhere() {
        let folder = |target: &str| {
            let entries = [
                Entry {
                    path: RelPath::from_bytes("lib"),
                    ..under_lib("", EntryKind::Directory, None)
                },
                under_lib("current", EntryKind::Symlink, Some(target)),
                under_lib("v1", EntryKind::File, None),
            ];
            basis(&entries, &RelPath::from_bytes("lib")).unwrap()
        };
        assert_eq!(folder("v1"), folder("v1"));
        assert_ne!(folder("v1"), folder("v2"));
    }

    /// An empty folder lists the same whether it is empty or closed to us.
    #[test]
    fn a_folder_that_cannot_be_opened_now_is_not_the_same() {
        let path = RelPath::from_bytes("lib");
        let entries = |status| {
            [Entry {
                path: path.clone(),
                status,
                ..under_lib("", EntryKind::Directory, None)
            }]
        };
        let was = basis(&entries(Status::Read), &path).unwrap();
        let state_of = |status| {
            let entries = entries(status);
            let now = Now {
                entries: &entries,
                gaps: Gaps::new(&[], &[]),
                pending: Changes::default(),
            };
            state(&now, &path, &was, &BTreeSet::new())
        };
        assert_eq!(state_of(Status::Read), AboutState::Same);
        assert_eq!(state_of(Status::NotEntered), AboutState::Unknown);
    }
}
