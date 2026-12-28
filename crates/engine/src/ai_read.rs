//! What the AI may be given of a file. It leaves the computer: the AI is to
//! see how all of the project is made, and no secret or personal value. Code is
//! shown as it is, with secrets and personal data replaced; a file that is made
//! of values is shown without them. Nothing is sent before the check for secrets
//! ran over the project exactly as it is now.
//!
//! It lowers what can leak. It does not prove that nothing does: names and free
//! text are not recognised.

use crate::{
    Detail, Engine, EngineError, Listed, ai_view,
    excerpt::{MAX_BYTES, SecretLines, SourceLine, lines_with},
    reading::Project,
};
use rustcry_core::{
    finding::RunStatus,
    gaps::Gaps,
    inventory::{Entry, EntryKind, Status},
    map::Coverage,
    path::RelPath,
    text::{Labels, hex, mask_personal},
};
use rustcry_modules::{Module, Produces, Source};
use rustcry_store::Memory;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

/// Most lines on each side of the one asked for.
const MOST_AROUND: u32 = 100;
/// Files and results named in a brief.
const MOST_LISTED: usize = 200;
const MOST_FINDINGS: usize = 100;
/// Most names and lines a search gives back.
const MOST_NAMES: usize = 50;
const MOST_MATCHES: usize = 60;
/// Most a search reads through.
const MOST_SEARCHED_FILES: usize = 3000;
const MOST_SEARCHED_BYTES: u64 = 32 * 1024 * 1024;
/// Largest database opened to say how it is made.
const MAX_DATABASE_BYTES: u64 = 20 * 1024 * 1024;

/// How a file is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// As it is, with secrets and personal data replaced.
    Code,
    /// Names and no values.
    Settings,
    /// A file of queries, without the values of the statements that carry data.
    Queries,
    /// How a database is made, without rows. Its lines are not those of a file.
    Database,
    /// The names of the columns of a sheet of data.
    Sheet,
    /// A key: it is there, and nothing of it is shown.
    Key,
}

/// A file as the AI receives it.
#[derive(Debug)]
pub struct AiFile {
    /// How it is shown.
    pub view: View,
    /// The lines asked for.
    pub lines: Vec<SourceLine>,
    /// The first line after the returned window, if the view continues.
    pub next_line: Option<u32>,
}

/// What the AI is told of a project at first.
#[derive(Debug)]
pub struct AiBrief {
    /// Files of each language.
    pub languages: BTreeMap<String, u64>,
    /// Files of the project, without those of libraries and of logins.
    pub files: Vec<RelPath>,
    /// Files left out of the list.
    pub more_files: usize,
    /// What the tools reported, the current and gravest first.
    pub findings: Vec<Listed>,
    /// Results left out of the list.
    pub more_findings: usize,
    /// Whether the check for secrets covers the project as it is now, without
    /// which no content is given.
    pub checked: bool,
    /// How far each part of the check got.
    pub coverage: Vec<Coverage>,
    /// What could not be looked at when the folder was listed.
    pub not_seen: Vec<String>,
}

/// A name defined in the code.
#[derive(Debug)]
pub struct AiSymbol {
    /// The name.
    pub name: String,
    /// The file.
    pub path: RelPath,
    /// The line.
    pub line: u32,
}

/// A line that has what was looked for.
#[derive(Debug)]
pub struct AiMatch {
    /// The file.
    pub path: RelPath,
    /// The line, as the AI may see it.
    pub line: SourceLine,
}

/// What a search of the AI's found.
#[derive(Debug, Default)]
pub struct AiSearch {
    /// Files whose path has the term.
    pub files: Vec<RelPath>,
    /// Names in the code that have it.
    pub symbols: Vec<AiSymbol>,
    /// Lines that have it.
    pub matches: Vec<AiMatch>,
    /// Whether the text of the files was looked at.
    pub checked: bool,
    /// Files whose content is not given: not text, too large or changed.
    pub not_searched: u64,
    /// A limit was reached and there may be more.
    pub cut: bool,
}

/// One finding, as the AI may see it.
#[derive(Debug)]
pub struct AiFinding {
    /// The finding and what goes with it.
    pub detail: Detail,
    /// The lines around it, or why they are not given. Absent when the tool
    /// gave no line.
    pub code: Option<Result<AiFile, EngineError>>,
}

/// Why nothing of a file is given to the AI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Withheld {
    /// It is inside a folder of logins and keys.
    #[error("this folder holds logins and keys of the computer or of version control")]
    PrivateFolder,
    /// Not text, too large, or not read when the folder was listed.
    #[error("it is not a text file that can be read")]
    NotText,
    /// No finished check for secrets covers the project as it is now.
    #[error("run the check for secrets first: it has not seen the files as they are now")]
    NotChecked,
}

impl Engine {
    /// The lines around `line` of `file`, as they may be sent to the AI.
    /// `labels` are kept by the caller, so that one person has one label.
    pub fn ai_file(
        &self,
        path: &Path,
        file: &RelPath,
        line: u32,
        around: u32,
        labels: &mut Labels,
    ) -> Result<AiFile, EngineError> {
        // Refused by its name alone, before anything is read.
        kind(file)?;
        let project = self.read(path)?;
        let listed = listed(&project, file)?;
        if !self.secrets_checked(&project)? {
            return Err(Withheld::NotChecked.into());
        }
        let secret = self.secret_lines(&project.opened.root, file)?;
        let around = around.min(MOST_AROUND);
        self.view_of(&project, listed, secret, line, around, labels)
    }

    /// The one way the content of a file is turned into what the AI may see.
    /// The caller has established that the check for secrets covers the
    /// project; `secret` is where that check found one in this file.
    fn view_of(
        &self,
        project: &Project,
        listed: &Entry,
        mut secret: SecretLines,
        line: u32,
        around: u32,
        labels: &mut Labels,
    ) -> Result<AiFile, EngineError> {
        let file = &listed.path;
        let kind = kind(file)?;
        let root = &project.opened.root;
        let most = if kind == View::Database {
            MAX_DATABASE_BYTES
        } else {
            MAX_BYTES
        };
        if listed.kind != EntryKind::File || listed.status != Status::Read || listed.size > most {
            return Err(Withheld::NotText.into());
        }
        let content = rustcry_intake::read_inside(root, file.as_bytes(), most)
            .map_err(|_| EngineError::NotInProject(file.display().into()))?;
        // What was checked is what was listed, and nothing else is sent.
        let now = hex(&Sha256::digest(&content));
        if listed.sha256.as_deref() != Some(now.as_str()) {
            return Err(Withheld::NotChecked.into());
        }
        let text = match kind {
            View::Database if rustcry_store::is_database(&content) => {
                // Its lines are not the file's: what the check pointed at is
                // a place in the file.
                secret.clear();
                // What its triggers, views and defaults carry is data too.
                rustcry_store::database_outline(&self.data, &content)?
                    .iter()
                    .map(|statement| ai_view::queries(statement))
                    .collect::<Vec<_>>()
                    .join(";\n")
            }
            View::Database => return Err(Withheld::NotText.into()),
            View::Key => {
                secret.clear();
                "[a key or a key store: nothing of it leaves this computer]".to_owned()
            }
            _ if content.contains(&0) => return Err(Withheld::NotText.into()),
            View::Code => String::from_utf8_lossy(&content).into_owned(),
            View::Settings => ai_view::settings(&String::from_utf8_lossy(&content)),
            View::Queries => ai_view::queries(&String::from_utf8_lossy(&content)),
            View::Sheet => ai_view::sheet(&String::from_utf8_lossy(&content)),
        };
        let mask = |line: String| mask_personal(&line, labels);
        let lines = lines_with(&text, &now, line, around, &secret, mask);
        let last = line.saturating_add(around);
        let next_line = last
            .checked_add(1)
            .filter(|_| text.lines().nth(last as usize).is_some());
        Ok(AiFile {
            view: kind,
            lines,
            next_line,
        })
    }

    /// What the AI is told of a project before it asks for anything: names,
    /// what the tools reported and what was not looked at. No content of a
    /// file is in it. The folder is read once.
    pub fn ai_brief(&self, path: &Path) -> Result<AiBrief, EngineError> {
        let project = self.read(path)?;
        let checked = self.secrets_checked(&project)?;
        let entries = &project.opened.entries;
        let mut languages: BTreeMap<String, u64> = BTreeMap::new();
        let mut files = Vec::new();
        let mut more_files = 0;
        for entry in entries.iter().filter(|e| may_be_named(e)) {
            if let Some(language) = &entry.language {
                *languages.entry(language.clone()).or_default() += 1;
            }
            if files.len() < MOST_LISTED {
                files.push(entry.path.clone());
            } else {
                more_files += 1;
            }
        }
        let not_seen = Gaps::new(entries, &project.opened.report.limits)
            .notes()
            .to_vec();
        let memory = self.memory(&project)?;
        let secrets = self.secret_places(&project.opened.root)?;
        let report = self.collect(project, &memory, None)?;
        let mut findings = report.findings;
        let more_findings = findings.len().saturating_sub(MOST_FINDINGS);
        findings.truncate(MOST_FINDINGS);
        let ruled = self.titled_by_rules()?;
        for item in &mut findings {
            withhold(item, checked, &secrets, &ruled);
        }
        Ok(AiBrief {
            languages,
            files,
            more_files,
            findings,
            more_findings,
            checked,
            coverage: report.coverage,
            not_seen,
        })
    }

    /// Looks for `term` in the names of files, in the names defined in the
    /// code and in the text of the files as the AI may see it, never in the
    /// files themselves: what is hidden cannot be found, so nothing is learnt
    /// by trying. Without a finished check for secrets only names of files are
    /// looked at. The folder is read once. It ends with
    /// [`EngineError::Cancelled`] soon after `stop` is set.
    pub fn ai_search(
        &self,
        path: &Path,
        term: &str,
        labels: &mut Labels,
        stop: &AtomicBool,
    ) -> Result<AiSearch, EngineError> {
        let wanted = term.trim().to_lowercase();
        if wanted.is_empty() {
            return Err(EngineError::NotFound(term.to_owned()));
        }
        let has = |text: &str| text.to_lowercase().contains(&wanted);
        let project = self.read(path)?;
        let mut found = AiSearch {
            checked: self.secrets_checked(&project)?,
            ..AiSearch::default()
        };
        let entries = &project.opened.entries;
        for entry in entries.iter().filter(|e| may_be_named(e)) {
            if has(&entry.path.display()) {
                if found.files.len() < MOST_NAMES {
                    found.files.push(entry.path.clone());
                } else {
                    found.cut = true;
                }
            }
        }
        if !found.checked {
            return Ok(found);
        }

        let modules: Vec<Module> = self
            .load_modules()?
            .modules
            .into_iter()
            .filter(|m| m.produces == Produces::Facts)
            .collect();
        let memory = self.memory(&project)?;
        let (definitions, _, _) = self.structure(&project, &modules, &memory)?;
        for definition in definitions {
            let fact = definition.fact;
            // A name read from a file as it was before is not what the check
            // for secrets saw.
            if definition.out_of_date || kind(&fact.path).is_err() || !has(&fact.name) {
                continue;
            }
            if found.symbols.len() < MOST_NAMES {
                found.symbols.push(AiSymbol {
                    name: fact.name,
                    path: fact.path,
                    line: fact.line,
                });
            } else {
                found.cut = true;
            }
        }

        let mut secrets = self.secret_places(&project.opened.root)?;
        let (mut files, mut bytes) = (0_usize, 0_u64);
        for entry in entries.iter().filter(|e| may_be_named(e)) {
            if stop.load(Ordering::SeqCst) {
                return Err(EngineError::Cancelled);
            }
            if found.matches.len() >= MOST_MATCHES {
                found.cut = true;
                break;
            }
            files += 1;
            bytes = bytes.saturating_add(entry.size);
            if files > MOST_SEARCHED_FILES || bytes > MOST_SEARCHED_BYTES {
                found.cut = true;
                break;
            }
            let secret = secrets.remove(&entry.path).unwrap_or_default();
            let Ok(view) = self.view_of(&project, entry, secret, 1, u32::MAX, labels) else {
                found.not_searched += 1;
                continue;
            };
            for line in view.lines.into_iter().filter(|l| has(&l.text)) {
                if found.matches.len() >= MOST_MATCHES {
                    found.cut = true;
                    break;
                }
                found.matches.push(AiMatch {
                    path: entry.path.clone(),
                    line,
                });
            }
        }
        Ok(found)
    }

    /// One finding as the AI may see it, with the lines around it. A message of
    /// a tool can quote the code, so it is left out, also where it is the
    /// title, unless the check for secrets covers the project and found
    /// nothing in that file.
    pub fn ai_finding(
        &self,
        path: &Path,
        id: &str,
        around: u32,
        labels: &mut Labels,
    ) -> Result<AiFinding, EngineError> {
        let mut detail = self.finding(path, id)?;
        let project = self.read(path)?;
        let checked = self.secrets_checked(&project)?;
        let secrets = self.secret_places(&project.opened.root)?;
        let ruled = self.titled_by_rules()?;
        for item in std::iter::once(&mut detail.finding).chain(&mut detail.same_cause) {
            withhold(item, checked, &secrets, &ruled);
        }
        let file = detail.finding.finding.path.clone();
        let line = detail.finding.finding.line;
        let code = line.map(|line| {
            let entry = listed(&project, &file)?;
            if !checked {
                return Err(Withheld::NotChecked.into());
            }
            let secret = secrets.get(&file).cloned().unwrap_or_default();
            let around = around.min(MOST_AROUND);
            self.view_of(&project, entry, secret, line, around, labels)
        });
        Ok(AiFinding { detail, code })
    }

    /// The modules whose titles are the words of their rules. The others make
    /// them of the message of the tool.
    fn titled_by_rules(&self) -> Result<BTreeSet<String>, EngineError> {
        Ok(self
            .load_modules()?
            .modules
            .into_iter()
            .filter(|m| !m.title_from_message)
            .map(|m| m.name)
            .collect())
    }

    /// The built-in module that has to look for secrets before any content of
    /// the project at `path` is given, when it has not yet.
    pub fn ai_needs(&self, path: &Path) -> Result<Option<String>, EngineError> {
        let project = self.read(path)?;
        if self.secrets_checked(&project)? {
            return Ok(None);
        }
        Ok(self
            .modules()?
            .into_iter()
            .find(|m| m.capability == "secrets" && m.source == Source::BuiltIn && m.installed)
            .map(|m| m.name))
    }

    /// Whether a built-in module that looks for secrets finished over the files as they
    /// are now, with the rules it has now.
    fn secrets_checked(&self, project: &Project) -> Result<bool, EngineError> {
        let root = &project.opened.root;
        if !self.remembers(root)? {
            return Ok(false);
        }
        let memory = Memory::open(&self.data, root)?;
        let now = rustcry_intake::input_digest(&project.opened.entries);
        for module in self.load_modules()?.modules {
            // Only a module of the engine's own opens content to the AI: one of
            // the person's, approved to run, was not approved to decide this.
            if module.capability != "secrets" || module.source != Source::BuiltIn {
                continue;
            }
            let fingerprint = rustcry_modules::fingerprint(&self.data, &module);
            if memory.last_check(&module.name)?.is_some_and(|check| {
                // A tool that was not given some file may still have seen all
                // the files there are to be given to the AI.
                (check.status == RunStatus::Complete
                    || (check.status == RunStatus::Partial && check.all_read))
                    && check.input_digest == now
                    && check.fingerprint == fingerprint
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Takes out of a finding what its tool may have copied from the code, unless
/// that code is known to have no secret in it. A title of an unknown origin
/// gives way to the name of the rule.
fn withhold(
    item: &mut Listed,
    checked: bool,
    secrets: &BTreeMap<RelPath, SecretLines>,
    ruled: &BTreeSet<String>,
) {
    if checked && !item.stale && !secrets.contains_key(&item.finding.path) {
        return;
    }
    let finding = &mut item.finding;
    finding.message = None;
    if !ruled.contains(&finding.module) {
        finding.title.clone_from(&finding.rule);
    }
}

/// Endings of keys and key stores.
const KEYS: [&str; 10] = [
    "pem", "key", "p12", "pfx", "jks", "keystore", "ppk", "asc", "gpg", "kdbx",
];

/// Files whose whole purpose is to hold credentials or settings with them.
const SETTINGS: [&str; 11] = [
    ".npmrc",
    ".netrc",
    ".pypirc",
    ".htpasswd",
    ".git-credentials",
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.toml",
    "secrets.yaml",
    "secrets.yml",
];

/// The entry of `file` in the listing of the project.
pub(crate) fn listed<'a>(project: &'a Project, file: &RelPath) -> Result<&'a Entry, EngineError> {
    project
        .opened
        .entries
        .iter()
        .find(|e| e.path == *file)
        .ok_or_else(|| EngineError::NotInProject(file.display().into()))
}

/// Whether the AI is told that this file is there: not those of libraries, nor
/// those in folders of logins and keys.
fn may_be_named(entry: &Entry) -> bool {
    entry.kind == EntryKind::File && entry.zone.is_none() && kind(&entry.path).is_ok()
}

/// How a file of this name is shown, or why it is not at all.
fn kind(file: &RelPath) -> Result<View, Withheld> {
    let path = String::from_utf8_lossy(file.as_bytes()).to_ascii_lowercase();
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    if parts.any(|p| matches!(p, ".git" | ".ssh" | ".aws" | ".gnupg")) {
        return Err(Withheld::PrivateFolder);
    }
    // A copy of a file is shown as the file, and one of an unknown kind by
    // its names only.
    let copy = [".backup", ".bak", ".old", ".orig", "~"]
        .iter()
        .find_map(|end| name.strip_suffix(end));
    if let Some(inner) = copy {
        let inner = kind(&RelPath::from_bytes(inner.as_bytes().to_vec()))?;
        return Ok(if inner == View::Code {
            View::Settings
        } else {
            inner
        });
    }
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let ssh_key = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].contains(&name);
    Ok(if ssh_key || KEYS.contains(&ending) {
        View::Key
    } else if name.starts_with(".env")
        || matches!(ending, "env" | "tfvars" | "tfstate")
        || SETTINGS.contains(&name)
        || name.ends_with("serviceaccountkey.json")
    {
        View::Settings
    } else if ending == "sql" {
        View::Queries
    } else if matches!(ending, "db" | "sqlite" | "sqlite3") {
        View::Database
    } else if matches!(ending, "csv" | "tsv") {
        View::Sheet
    } else {
        View::Code
    })
}
