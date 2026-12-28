//! Looking things up: where something is, what a part of the project has to do
//! with the rest, and what a change to it may reach.
//!
//! Answers come from the folder as it is now and from what is remembered.
//! Nothing is run and nothing is written down. Links between files are read
//! from the names they write, so none of them is certain.

use crate::{
    Engine, EngineError, Note,
    index::{reads, unchanged},
    reading::Project,
};
use rustcry_core::{
    fact::{Fact, FactKind},
    finding::Severity,
    inventory::{Entry, EntryKind, Status},
    map::{Declared, DeclaredKind},
    path::RelPath,
    resolve::{Resolver, Target},
};
use rustcry_modules::{Module, Produces};
use rustcry_store::Memory;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Most entries of one list in an answer. What is left out is counted.
const MOST: usize = 500;

/// How much of the structure the answer rests on.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Known {
    /// The structure was read at least once.
    pub read_before: bool,
    /// Files of a readable kind that were never read.
    pub never_read: u64,
    /// Files that changed since they were read.
    pub changed_since: u64,
    /// Files that could not be read whole.
    pub partly: u64,
    /// Files of a kind no module reads the structure of.
    pub without_rules: u64,
    /// Files of a readable kind whose content could not be had now.
    pub unread: u64,
}

/// Something defined in the project.
#[derive(Clone, Debug, Serialize)]
pub struct Definition {
    /// What it is, its name and where.
    #[serde(flatten)]
    pub fact: Fact,
    /// The file changed since this was read.
    pub out_of_date: bool,
}

/// Something a file says it uses.
#[derive(Clone, Debug, Serialize)]
pub struct Use {
    /// The file that says so.
    pub path: RelPath,
    /// The name as written.
    pub name: String,
    /// The line.
    pub line: u32,
    /// What the name points at. Absent when nothing is known about how files
    /// of this kind name things.
    #[serde(flatten)]
    pub target: Option<Target>,
}

/// How a link was arrived at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// The name written points at one place.
    Deduced,
    /// More than one file fits the name.
    Possible,
}

/// A file a change may reach.
#[derive(Clone, Debug, Serialize)]
pub struct Affected {
    /// That file.
    pub path: RelPath,
    /// Links between it and what was asked about.
    pub distance: u32,
    /// The file it uses on the way there.
    pub through: RelPath,
    /// The least sure link on the way.
    pub certainty: Certainty,
}

/// A tool result that belongs in the answer.
#[derive(Clone, Debug, Serialize)]
pub struct Mention {
    /// Short name, for `findings --id`.
    pub id: String,
    /// The module that reported it.
    pub module: String,
    /// How much it matters.
    pub severity: Severity,
    /// What it is. Untrusted text.
    pub title: String,
    /// The file.
    pub path: RelPath,
    /// The line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// It is from before and is to be confirmed.
    pub to_confirm: bool,
    /// A person rejected it.
    pub rejected: bool,
}

/// The answer of `impact`.
#[derive(Debug, Serialize)]
pub struct Impact {
    /// Resolved path of the folder.
    pub root: String,
    /// What was asked about, as given.
    pub asked: String,
    /// The files that stands for.
    pub of: Vec<RelPath>,
    /// Files that use them, directly or through others.
    pub affected: Vec<Affected>,
    /// Starting points and services declared in any of those files.
    pub declared: Vec<Declared>,
    /// Tool results in any of those files, such as addresses answered.
    pub results: Vec<Mention>,
    /// What the person kept about any of them.
    pub notes: Vec<Note>,
    /// How many of each list were left out.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub left_out: BTreeMap<&'static str, usize>,
    /// What the answer rests on.
    pub known: Known,
}

/// Everything a question is answered from.
struct Picture {
    root: String,
    entries: Vec<Entry>,
    declared: Vec<Declared>,
    definitions: Vec<Definition>,
    uses: Vec<Use>,
    results: Vec<Mention>,
    notes: Vec<Note>,
    known: Known,
}

/// `path` is `of` or is inside it.
fn within(path: &RelPath, of: &RelPath) -> bool {
    path == of
        || path
            .as_bytes()
            .strip_prefix(of.as_bytes())
            .is_some_and(|rest| rest.starts_with(b"/"))
}

/// Keeps the first `MOST` and counts the rest.
fn cut<T>(list: &mut Vec<T>, what: &'static str, left_out: &mut BTreeMap<&'static str, usize>) {
    if list.len() > MOST {
        left_out.insert(what, list.len() - MOST);
        list.truncate(MOST);
    }
}

impl Picture {
    fn entry(&self, path: &RelPath) -> Option<&Entry> {
        let at = self.entries.binary_search_by(|e| e.path.cmp(path)).ok()?;
        self.entries.get(at)
    }

    /// The files `asked` stands for: a file, everything in a folder, or the
    /// files that define something of that name.
    fn named(&self, asked: &str) -> Option<(Option<RelPath>, Vec<RelPath>, Vec<Definition>)> {
        let written = asked.trim_start_matches("./").trim_end_matches('/');
        let written = written
            .strip_prefix(self.root.as_str())
            .map_or(written, |rest| rest.trim_start_matches('/'));
        let path = RelPath::from_bytes(written.as_bytes());
        if let Some(entry) = self.entry(&path) {
            let files = if entry.kind == EntryKind::Directory {
                self.entries
                    .iter()
                    .filter(|e| e.kind == EntryKind::File && within(&e.path, &path))
                    .map(|e| e.path.clone())
                    .collect()
            } else {
                vec![path.clone()]
            };
            return Some((Some(path), files, Vec::new()));
        }
        // A name in the code: written the same, else the same but for capitals.
        let named = |same: &dyn Fn(&str) -> bool| -> Vec<Definition> {
            self.definitions
                .iter()
                .filter(|d| same(&d.fact.name))
                .cloned()
                .collect()
        };
        let mut found = named(&|name| name == asked);
        if found.is_empty() {
            found = named(&|name| name.eq_ignore_ascii_case(asked));
        }
        if found.is_empty() {
            return None;
        }
        let files: BTreeSet<RelPath> = found.iter().map(|d| d.fact.path.clone()).collect();
        Some((None, files.into_iter().collect(), found))
    }

    /// Files that use each file, with the line that says so.
    fn users(&self) -> BTreeMap<&RelPath, Vec<(&RelPath, u32, Certainty)>> {
        let mut users: BTreeMap<&RelPath, Vec<(&RelPath, u32, Certainty)>> = BTreeMap::new();
        for used in &self.uses {
            let (targets, certainty): (&[RelPath], _) = match &used.target {
                Some(Target::Unclear { paths }) => (paths, Certainty::Possible),
                Some(target) => (target.files(), Certainty::Deduced),
                None => continue,
            };
            for target in targets {
                if target != &used.path {
                    users
                        .entry(target)
                        .or_default()
                        .push((&used.path, used.line, certainty));
                }
            }
        }
        users
    }

    fn results_in(&self, files: &BTreeSet<&RelPath>) -> Vec<Mention> {
        self.results
            .iter()
            .filter(|r| files.contains(&r.path))
            .cloned()
            .collect()
    }

    fn declared_in(&self, files: &BTreeSet<&RelPath>) -> Vec<Declared> {
        self.declared
            .iter()
            .filter(|d| files.contains(&d.path))
            .cloned()
            .collect()
    }

    /// Records about any of the files, or about a folder that holds one.
    fn notes_about(&self, files: &BTreeSet<&RelPath>) -> Vec<Note> {
        self.notes
            .iter()
            .filter(|n| {
                n.about
                    .iter()
                    .any(|a| files.iter().any(|f| within(f, &a.path)))
            })
            .cloned()
            .collect()
    }
}

impl Engine {
    fn picture(&self, path: &Path) -> Result<Picture, EngineError> {
        let project = self.read(path)?;
        let modules: Vec<Module> = self
            .load_modules()?
            .modules
            .into_iter()
            .filter(|m| m.produces == Produces::Facts)
            .collect();
        let mut memory = self.memory(&project)?;
        let (definitions, uses, known) = self.structure(&project, &modules, &memory)?;
        let notes = self.open_records(&project, &mut memory)?;
        let entries = project.opened.entries.clone();
        let declared = project.opened.declarations.clone();
        let report = self.collect(project, &memory, None)?;
        let results = report
            .findings
            .into_iter()
            .map(|f| Mention {
                id: f.id,
                module: f.finding.module,
                severity: f.finding.severity,
                title: f.finding.title,
                path: f.finding.path,
                line: f.finding.line,
                to_confirm: f.stale,
                rejected: f.rejected.is_some(),
            })
            .collect();
        Ok(Picture {
            root: report.root,
            entries,
            declared,
            definitions,
            uses,
            results,
            notes,
            known,
        })
    }

    /// What is remembered of the structure, for the files that are still there.
    pub(crate) fn structure(
        &self,
        project: &Project,
        modules: &[Module],
        memory: &Memory,
    ) -> Result<(Vec<Definition>, Vec<Use>, Known), EngineError> {
        let entries = &project.opened.entries;
        let mut resolver = Resolver::new(
            &project.opened.resolve,
            entries
                .iter()
                .filter(|e| e.kind == EntryKind::File && e.zone.is_none())
                .map(|e| &e.path),
        );
        for declared in &project.opened.declarations {
            if declared.kind == DeclaredKind::Name {
                let to = declared.detail.as_deref().unwrap_or(".");
                resolver.stands_for(&declared.path, &declared.name, to);
            }
        }
        let mut definitions = Vec::new();
        let mut uses = Vec::new();
        let mut known = Known::default();
        for module in modules {
            let rules = rustcry_modules::fingerprint(&self.data, module);
            let sources = memory.fact_sources(&module.name)?;
            known.read_before |= !sources.is_empty();
            let mut fresh = BTreeSet::new();
            for entry in crate::index::readable(module, entries) {
                match sources.get(&entry.path) {
                    Some(source) if unchanged(source, entry, &rules) => {
                        known.partly += u64::from(!source.complete);
                        fresh.insert(&entry.path);
                    }
                    Some(_) => known.changed_since += 1,
                    None => known.never_read += 1,
                }
            }
            // Read before, and now something else in its place, such as a link.
            let mut replaced = BTreeSet::new();
            for fact in memory.facts(&module.name)? {
                let Ok(at) = entries.binary_search_by(|e| e.path.cmp(&fact.path)) else {
                    continue;
                };
                if entries.get(at).is_some_and(|e| e.kind != EntryKind::File) {
                    replaced.insert(fact.path.clone());
                }
                if fact.kind == FactKind::Import {
                    uses.push(Use {
                        target: resolver.resolve(&fact.path, &fact.name),
                        path: fact.path,
                        name: fact.name,
                        line: fact.line,
                    });
                } else {
                    definitions.push(Definition {
                        out_of_date: !fresh.contains(&fact.path),
                        fact,
                    });
                }
            }
            known.changed_since += replaced.len() as u64;
        }
        known.without_rules = entries
            .iter()
            .filter(|e| e.kind == EntryKind::File && e.status == Status::Read && e.zone.is_none())
            .filter(|e| !modules.iter().any(|m| reads(m, &e.path)))
            .count() as u64;
        // Too big, closed or only listed: nothing says what they use or define.
        // Folders that are only listed on purpose, such as those of libraries,
        // are not counted.
        known.unread = entries
            .iter()
            .filter(|e| e.kind == EntryKind::File && e.status != Status::Read && e.zone.is_none())
            .filter(|e| modules.iter().any(|m| reads(m, &e.path)))
            .count() as u64;
        definitions.sort_by(|a, b| (&a.fact.path, a.fact.line).cmp(&(&b.fact.path, b.fact.line)));
        uses.sort_by(|a, b| (&a.path, a.line, &a.name).cmp(&(&b.path, b.line, &b.name)));
        Ok((definitions, uses, known))
    }

    /// The files a change to `asked` may reach, by who uses whom.
    pub fn impact(&self, path: &Path, asked: &str) -> Result<Impact, EngineError> {
        let picture = self.picture(path)?;
        let (_, of, _) = picture
            .named(asked)
            .ok_or_else(|| EngineError::NotFound(asked.to_owned()))?;
        let users = picture.users();
        let mut affected: BTreeMap<&RelPath, Affected> = BTreeMap::new();
        let start: BTreeSet<&RelPath> = of.iter().collect();
        // Sure links first, so that a file reached both ways is told as deduced.
        for least in [Certainty::Deduced, Certainty::Possible] {
            let mut next: Vec<(&RelPath, u32, Certainty)> =
                start.iter().map(|f| (*f, 0, Certainty::Deduced)).collect();
            next.extend(
                affected
                    .iter()
                    .map(|(path, a)| (*path, a.distance, a.certainty)),
            );
            next.sort_by_key(|n| n.1);
            let mut at = 0;
            while let Some((file, distance, certainty)) = next.get(at).copied() {
                at += 1;
                for (from, _, link) in users.get(file).into_iter().flatten() {
                    if *link > least || start.contains(*from) || affected.contains_key(*from) {
                        continue;
                    }
                    let certainty = certainty.max(*link);
                    affected.insert(
                        from,
                        Affected {
                            path: (*from).clone(),
                            distance: distance + 1,
                            through: file.clone(),
                            certainty,
                        },
                    );
                    next.push((from, distance + 1, certainty));
                }
            }
        }
        let reached: BTreeSet<&RelPath> = start
            .iter()
            .copied()
            .chain(affected.keys().copied())
            .collect();
        let mut declared = picture.declared_in(&reached);
        // What a file brings in is not reached by changing it.
        declared.retain(|d| matches!(d.kind, DeclaredKind::Service | DeclaredKind::Entry));
        let mut results = picture.results_in(&reached);
        let mut notes = picture.notes_about(&reached);
        let mut affected: Vec<Affected> = affected.into_values().collect();
        affected.sort_by(|a, b| {
            (a.certainty, a.distance, &a.path).cmp(&(b.certainty, b.distance, &b.path))
        });
        let mut of = of.clone();
        let mut left_out = BTreeMap::new();
        cut(&mut of, "of", &mut left_out);
        cut(&mut affected, "affected", &mut left_out);
        cut(&mut declared, "declared", &mut left_out);
        cut(&mut results, "results", &mut left_out);
        cut(&mut notes, "notes", &mut left_out);
        Ok(Impact {
            asked: asked.to_owned(),
            of,
            affected,
            declared,
            results,
            notes,
            left_out,
            known: picture.known,
            root: picture.root,
        })
    }
}
