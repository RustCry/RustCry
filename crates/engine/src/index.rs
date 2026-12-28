//! Reading how a project is made: what it defines and what its files use.
//!
//! Only files that changed since they were read, or whose rules changed, are
//! read again. Facts are kept apart from flaws and from their history.

use crate::{Engine, EngineError, reading::Project};
use rustcry_core::{
    fact::{FactChange, FactKind},
    gaps::Gaps,
    inventory::{Entry, EntryKind, Status},
    map::State,
    path::RelPath,
};
use rustcry_modules::{Module, Produces};
use rustcry_rooms::Podman;
use rustcry_store::{FactSource, Memory};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// What one module that reads facts did.
#[derive(Debug, Serialize)]
pub struct Reader {
    /// Module name.
    pub module: String,
    /// Files it read now.
    pub read: u64,
    /// Files whose facts were still good.
    pub kept: u64,
    /// Files of its languages whose facts are missing or out of date.
    pub out_of_date: u64,
    /// Files it could not read whole.
    pub partly: u64,
    /// What is remembered, counted by kind.
    pub known: BTreeMap<&'static str, u64>,
    /// Why it did not run, when it should have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// It has to be downloaded first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub not_installed: bool,
    /// Why this does not cover everything.
    pub incomplete: Vec<String>,
}

/// The answer of `index`.
#[derive(Debug, Serialize)]
pub struct Indexed {
    /// Resolved path of the folder.
    pub root: String,
    /// What each module did.
    pub readers: Vec<Reader>,
    /// What differs in files that had been read before.
    pub changes: Vec<FactChange>,
    /// Files read by the engine that no module has rules for.
    pub without_rules: u64,
}

/// Whether a module has rules for a file.
pub(crate) fn reads(module: &Module, path: &RelPath) -> bool {
    let name = path.as_bytes();
    let name = name.rsplit(|b| *b == b'/').next().unwrap_or(name);
    let Some(dot) = name.iter().rposition(|b| *b == b'.') else {
        return false;
    };
    let ending = name.get(dot + 1..).unwrap_or_default();
    module
        .reads
        .iter()
        .any(|known| ending.eq_ignore_ascii_case(known.as_bytes()))
}

/// The files of the project a module has rules for and whose content was read.
pub(crate) fn readable<'a>(
    module: &'a Module,
    entries: &'a [Entry],
) -> impl Iterator<Item = &'a Entry> {
    entries.iter().filter(move |e| {
        e.kind == EntryKind::File && e.status == Status::Read && reads(module, &e.path)
    })
}

/// Whether remembered facts were read from the file as it is now, by the rules
/// as they are now. They may still be only a part of it.
pub(crate) fn unchanged(source: &FactSource, entry: &Entry, rules: &str) -> bool {
    entry.sha256.as_deref() == Some(source.sha256.as_str()) && source.rules == rules
}

impl Engine {
    /// Reads how the project is made with the modules that do that, each in a
    /// closed room, and remembers it.
    pub fn index(&self, path: &Path) -> Result<Indexed, EngineError> {
        let project = self.read(path)?;
        rustcry_modules::cleanup(&self.data);
        let modules: Vec<Module> = self
            .load_modules()?
            .modules
            .into_iter()
            .filter(|m| m.produces == Produces::Facts)
            .collect();
        let mut memory = self.memory(&project)?;
        let mut readers = Vec::new();
        let mut changes = Vec::new();
        for module in &modules {
            readers.push(self.read_with(None, module, &project, &mut memory, &mut changes)?);
        }
        let entries = &project.opened.entries;
        let without_rules = entries
            .iter()
            .filter(|e| e.kind == EntryKind::File && e.status == Status::Read)
            .filter(|e| !modules.iter().any(|m| reads(m, &e.path)))
            .count() as u64;
        changes.sort_by(|a, b| (&a.path, a.kind, &a.name).cmp(&(&b.path, b.kind, &b.name)));
        Ok(Indexed {
            root: project.root,
            readers,
            changes,
            without_rules,
        })
    }

    pub(crate) fn read_with(
        &self,
        podman: Option<&Podman>,
        module: &Module,
        project: &Project,
        memory: &mut Memory,
        changes: &mut Vec<FactChange>,
    ) -> Result<Reader, EngineError> {
        let data = &self.data;
        let entries = &project.opened.entries;
        let gaps = Gaps::new(entries, &project.opened.report.limits);
        let rules = rustcry_modules::fingerprint(data, module);
        let sources = memory.fact_sources(&module.name)?;
        let eligible: BTreeMap<&RelPath, &Entry> =
            readable(module, entries).map(|e| (&e.path, e)).collect();
        let stale: BTreeSet<&RelPath> = eligible
            .iter()
            .filter(|(path, entry)| {
                !sources
                    .get(**path)
                    // What was only read in part is read again.
                    .is_some_and(|source| source.complete && unchanged(source, entry, &rules))
            })
            .map(|(path, _)| *path)
            .collect();
        // Facts go only with files that are known to be gone or to be something
        // else now: what cannot be looked at keeps what was known of it.
        let unseen = |e: &Entry| match e.status {
            Status::Unreadable => true,
            Status::TooLarge | Status::Listed => e.kind == EntryKind::File,
            _ => false,
        };
        let gone: Vec<RelPath> = sources
            .keys()
            .filter(|path| !eligible.contains_key(path))
            .filter(
                |path| match entries.binary_search_by(|e| e.path.cmp(path)) {
                    Ok(at) => entries.get(at).is_some_and(|e| !unseen(e)),
                    Err(_) => !gaps.could_hide(path.as_bytes()),
                },
            )
            .cloned()
            .collect();

        let mut reader = Reader {
            module: module.name.clone(),
            read: 0,
            kept: (eligible.len() - stale.len()) as u64,
            out_of_date: stale.len() as u64,
            partly: 0,
            known: BTreeMap::new(),
            failed: None,
            not_installed: false,
            incomplete: Vec::new(),
        };
        let mut files = Vec::new();
        if !stale.is_empty() {
            let found;
            let podman = match podman {
                Some(podman) => podman,
                None => {
                    found = Podman::find().ok_or(EngineError::NoContainerEngine)?;
                    found
                        .require_rootless()
                        .map_err(EngineError::ContainerEngine)?;
                    &found
                }
            };
            let missing = rustcry_modules::missing(podman, module, data)
                .map_err(EngineError::ContainerEngine)?;
            if missing.is_some() {
                reader.not_installed = true;
                reader.failed = missing.map(str::to_owned);
            } else {
                let only: Vec<Entry> = entries
                    .iter()
                    .filter(|e| e.kind == EntryKind::Directory || stale.contains(&e.path))
                    .cloned()
                    .collect();
                let key = memory.anchor_key()?;
                let root = &project.opened.root;
                match rustcry_modules::read_facts(podman, module, root, &only, data, &key) {
                    Ok(run) => {
                        reader.read = run.files.len() as u64;
                        reader.out_of_date -= reader.read.min(reader.out_of_date);
                        reader.incomplete = run.incomplete;
                        reader.incomplete.extend(run.why_left_out);
                        files = run.files;
                    }
                    Err(error) => reader.failed = Some(error.to_string()),
                }
            }
        }
        changes.extend(memory.replace_facts(&module.name, &rules, &files, &gone)?);
        reader.partly = memory
            .fact_sources(&module.name)?
            .values()
            .filter(|s| !s.complete)
            .count() as u64;
        for fact in memory.facts(&module.name)? {
            *reader.known.entry(fact.kind.as_str()).or_default() += 1;
        }
        for kind in FactKind::ALL {
            reader.known.entry(kind.as_str()).or_default();
        }
        Ok(reader)
    }
}

impl Engine {
    /// How much of the structure a module has read, from what is remembered.
    pub(crate) fn facts_coverage(
        &self,
        module: &Module,
        project: &Project,
        memory: &Memory,
    ) -> Result<(State, String), EngineError> {
        let entries = &project.opened.entries;
        let rules = rustcry_modules::fingerprint(&self.data, module);
        let sources = memory.fact_sources(&module.name)?;
        let name = &module.name;
        if sources.is_empty() {
            if !module.runs_here() {
                return Ok((
                    State::Unavailable,
                    "its program is for another kind of machine".to_owned(),
                ));
            }
            let Some(podman) = Podman::find() else {
                return Ok((
                    State::Unavailable,
                    EngineError::NoContainerEngine.to_string(),
                ));
            };
            return Ok(
                match rustcry_modules::missing(&podman, module, &self.data) {
                    Ok(None) => (
                        State::NotRun,
                        format!("{name} has not been run: rustcry check"),
                    ),
                    Ok(Some(_)) => (
                        State::Unavailable,
                        format!("install the module first: rustcry modules install {name}"),
                    ),
                    Err(_) => (
                        State::Unavailable,
                        format!("cannot tell whether {name} is installed: rustcry doctor"),
                    ),
                },
            );
        }
        let (mut good, mut old, mut partly) = (0_u64, 0_u64, 0_u64);
        for entry in readable(module, entries) {
            match sources.get(&entry.path) {
                Some(source) if unchanged(source, entry, &rules) => {
                    good += 1;
                    partly += u64::from(!source.complete);
                }
                _ => old += 1,
            }
        }
        let mut reason = format!("by {name}: {good} file(s) read as they are now");
        if old > 0 {
            reason.push_str(&format!("; {old} changed or new since"));
        }
        if partly > 0 {
            reason.push_str(&format!("; {partly} not read whole"));
        }
        // Never whole: there are always things its rules do not see.
        reason.push_str(&format!("; {}", module.scope));
        Ok((State::Partial, reason))
    }
}
