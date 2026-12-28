//! Reading a project and remembering it: the first step of most requests.

use crate::{Engine, EngineError};
use rustcry_core::{
    history::{Changes, Elsewhere},
    map::Map,
    report::OpenReport,
};
use rustcry_intake::{Limits, Opened, rules::RuleSet};
use rustcry_store::{Memory, Reading, Ticket};
use serde::Serialize;
use std::path::Path;

/// What memory added to a reading.
#[derive(Clone, Debug, Serialize)]
pub struct Remembered {
    /// Stable identifier of the project.
    pub project: String,
    /// How the folder differs from the last time.
    pub since_last: Changes,
    /// Folders, gone from where they were, that this one seems to be. Said on a
    /// first reading only; their memory is not joined to this one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub looks_like: Vec<Elsewhere>,
}

/// A folder that was opened.
#[derive(Debug, Serialize)]
pub struct OpenView {
    /// Resolved path of the folder.
    pub root: String,
    /// Rule packs that read it.
    pub packs: Vec<(String, u32)>,
    /// What is in it.
    #[serde(flatten)]
    pub report: OpenReport,
    /// Absent when memory was turned off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<Remembered>,
}

/// The map of a folder.
#[derive(Debug, Serialize)]
pub struct MapView {
    /// Resolved path of the folder.
    pub root: String,
    /// What is in it and what was not looked at.
    #[serde(flatten)]
    pub map: Map,
}

/// One project, read.
pub(crate) struct Project {
    pub root: String,
    pub packs: Vec<(String, u32)>,
    /// Fingerprint of the rules in use.
    pub rules: String,
    pub opened: Opened,
}

impl Engine {
    /// The built-in packs, then the user's, then the ones named by the client.
    fn load_rules(&self) -> Result<RuleSet, EngineError> {
        let mut rules = RuleSet::builtin()?;
        rules.add_dir(&self.data.join("packs"))?;
        for dir in &self.packs {
            // A folder that was asked for and is not there is a mistake, not
            // an empty one.
            if !dir.is_dir() {
                return Err(EngineError::NoPackFolder(dir.clone()));
            }
            rules.add_dir(dir)?;
        }
        Ok(rules)
    }

    /// Reads the folder. Nothing is remembered.
    pub(crate) fn read(&self, path: &Path) -> Result<Project, EngineError> {
        if self.data_inside(path) {
            return Err(EngineError::DataInProject);
        }
        let rules = self.load_rules()?;
        let opened = rustcry_intake::open(path, &rules, &Limits::default(), Some(&self.data))?;
        Ok(Project {
            root: opened.root.to_string_lossy().into_owned(),
            packs: rules.packs.clone(),
            rules: rules.fingerprint(),
            opened,
        })
    }

    /// Whether the data folder was pointed inside the folder to be read, which
    /// would let the project bring modules and approvals of its own. The usual
    /// place, under the home folder, is the person's even when that is read.
    pub(crate) fn data_inside(&self, path: &Path) -> bool {
        let usual = std::env::var_os("HOME")
            .map(|home| Path::new(&home).join(".local/share/rustcry"))
            .and_then(|p| resolved(&p));
        match (resolved(&self.data), path.canonicalize()) {
            (Some(data), Ok(root)) => data.starts_with(root) && Some(data) != usual,
            _ => false,
        }
    }

    /// The memory of the project that was read.
    pub(crate) fn memory(&self, project: &Project) -> Result<Memory, EngineError> {
        Ok(Memory::open(&self.data, &project.opened.root)?)
    }

    /// Opens a folder without running anything in it. With `remember`, also
    /// says what changed since it was last remembered.
    pub fn open(&self, path: &Path, remember: bool) -> Result<OpenView, EngineError> {
        let place = if remember { self.place(path)? } else { None };
        let project = self.read(path)?;
        // What an interrupted run left behind is removed on the way.
        rustcry_modules::cleanup(&self.data);
        let mut memory = place
            .map(|(memory, ticket)| Self::remember(memory, ticket, &project))
            .transpose()?;
        if let Some(memory) = memory.as_mut().filter(|m| m.since_last.first_time) {
            let root = &project.opened.root;
            memory.looks_like = Memory::moved_from(&self.data, root, &project.opened.entries)?;
        }
        Ok(OpenView {
            root: project.root,
            packs: project.packs,
            report: project.opened.report,
            memory,
        })
    }

    /// The memory of a folder and a place in it for this reading, both taken
    /// before listing. A path that is not a folder is refused by the listing.
    pub(crate) fn place(&self, path: &Path) -> Result<Option<(Memory, Ticket)>, EngineError> {
        match path.canonicalize() {
            Ok(root) if root.is_dir() => {
                let mut memory = Memory::open(&self.data, &root)?;
                let ticket = memory.begin_reading()?;
                Ok(Some((memory, ticket)))
            }
            _ => Ok(None),
        }
    }

    pub(crate) fn remember(
        mut memory: Memory,
        ticket: Ticket,
        project: &Project,
    ) -> Result<Remembered, EngineError> {
        let packs: Vec<String> = project
            .packs
            .iter()
            .map(|(name, v)| format!("{name}@{v}"))
            .collect();
        let since_last = memory.record(&Reading {
            ticket,
            engine: env!("CARGO_PKG_VERSION"),
            packs: &packs,
            rules: &project.rules,
            entries: &project.opened.entries,
            report: &project.opened.report,
        })?;
        Ok(Remembered {
            project: memory.project.id,
            since_last,
            looks_like: Vec::new(),
        })
    }

    /// What is in a folder and what has not been looked at.
    pub fn map(&self, path: &Path) -> Result<MapView, EngineError> {
        let project = self.read(path)?;
        let memory = self.memory(&project)?;
        let modules = memory.at_one_moment(|| self.coverage_now(&project, &memory))?;
        let opened = project.opened;
        let mut map =
            rustcry_core::map::build(&opened.entries, &opened.report, opened.parts, modules);
        map.declared = opened.declarations;
        map.undeclared = opened.undeclared;
        Ok(MapView {
            root: project.root,
            map,
        })
    }
}

/// Where `path` leads, also while its last folders are not there yet.
fn resolved(path: &Path) -> Option<std::path::PathBuf> {
    path.ancestors().find_map(|there| {
        let real = there.canonicalize().ok()?;
        Some(real.join(path.strip_prefix(there).ok()?))
    })
}
