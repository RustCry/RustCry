//! Running modules, remembering what they report and saying what it covers.

use crate::{AI_MODULE, Engine, EngineError, Opinion, Progress, Reading, Watch, reading::Project};
use rustcry_core::{
    finding::{Examined, Finding, Observation, RunStatus, Severity, Suppression},
    gaps::Gaps,
    inventory::{Entry, EntryKind, Status},
    map::{Coverage, State},
    path::RelPath,
    record::Channel,
    text::hex,
};
use rustcry_intake::input_digest;
use rustcry_modules::{Explain, Module, Produces, Run, RunError, Source};
use rustcry_rooms::Podman;
use rustcry_store::{Check, Decision, FindingChanges, Mark, Memory, Started, detail};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

/// Longest reason kept for a rejection.
const REASON_CHARS: usize = 500;

/// Capabilities that a tool provides.
const TOOL_CAPABILITIES: [(&str, &str); 4] = [
    ("secrets", "Secrets left in files"),
    ("dependencies", "Known flaws in dependencies"),
    ("patterns", "Risky patterns in code"),
    ("routes", "Addresses the program answers"),
];

/// What one module did in one check.
#[derive(Debug, Serialize)]
pub struct ModuleResult {
    /// Module name.
    pub module: String,
    /// How far it got.
    pub status: RunStatus,
    /// Why there is no result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Stable name of the failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<&'static str>,
    /// Why the result does not cover everything.
    pub reasons: Vec<String>,
    /// Files the tool was given.
    pub files: u64,
    /// Files of the project it was not given.
    pub left_out: u64,
    /// Results not listed before.
    pub new: u64,
    /// Results no longer listed. This does not prove they were fixed.
    pub no_longer_reported: u64,
    /// Results from before that this run could not confirm or drop.
    pub to_confirm: u64,
}

/// What a person said when rejecting a result.
#[derive(Clone, Debug, Serialize)]
pub struct Rejection {
    /// Why.
    pub reason: String,
    /// When, in seconds since 1970.
    pub at: i64,
    /// How it reached the engine. Who wrote it is never verified.
    pub channel: Channel,
}

/// A finding as it stands now.
#[derive(Clone, Debug, Serialize)]
pub struct Listed {
    /// Short name of this result. It stays while the module, rule, file,
    /// message and the words of its line stay, wherever the line moves to.
    pub id: String,
    /// Groups the results of this answer that are taken as one thing to deal
    /// with. It is the id of the first of them, so it can change when the group
    /// does. Grouping is a reading of what tools said, not proof of a cause.
    pub cause: String,
    /// What was reported.
    #[serde(flatten)]
    pub finding: Finding,
    /// It is from before and is to be confirmed. It does not count as current.
    pub stale: bool,
    /// Why it is to be confirmed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
    /// A person rejected it, and what it was about has not changed since. It
    /// does not count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected: Option<Rejection>,
    /// Something a reader should know about an earlier decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What an AI said of it after reading the code, while that code stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opinion: Option<Opinion>,
    /// Its place in the file, to write a decision down.
    #[serde(skip)]
    place: i64,
    /// What a decision about it holds for.
    #[serde(skip)]
    basis: String,
}

impl Listed {
    /// A result that is in no memory, for trying out what reads reports. A
    /// decision cannot be written about it.
    #[doc(hidden)]
    pub fn unremembered(id: String, finding: Finding) -> Self {
        Self {
            cause: id.clone(),
            id,
            finding,
            stale: false,
            why: None,
            rejected: None,
            note: None,
            opinion: None,
            place: 0,
            basis: String::new(),
        }
    }

    /// A result as seen by a run of the project `digest`.
    fn new(observation: Observation, digest: &str, why: Option<&'static str>) -> Self {
        let id = id_of(&observation);
        let place = observation.place();
        // The code around its line, else its file, else the whole project.
        let basis = match observation.anchor {
            Some(anchor) => anchor.around,
            None => observation.file_sha256.unwrap_or_else(|| digest.to_owned()),
        };
        Self {
            id,
            cause: String::new(),
            finding: observation.finding,
            stale: why.is_some(),
            why,
            rejected: None,
            note: None,
            opinion: None,
            place,
            basis,
        }
    }
}

/// What the engine knows about the findings of a folder.
#[derive(Debug, Serialize)]
pub struct Report {
    /// Resolved path of the folder.
    pub root: String,
    /// What ran in this request.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ran: Vec<ModuleResult>,
    /// Modules that could have run and are not installed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_installed: Vec<String>,
    /// Current findings first.
    pub findings: Vec<Listed>,
    /// What in the project asked tools to look away.
    pub suppressions: Vec<Suppression>,
    /// Capabilities with their state, so that no result is not read as clean.
    pub coverage: Vec<Coverage>,
    /// Module files of the person that cannot be used, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rejected_modules: Vec<String>,
}

/// What a report amounts to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// No current finding above information. This is only as wide as the
    /// coverage says.
    Quiet,
    /// There are current findings to look at.
    Findings,
    /// Part of what was asked produced no result. What is valid is in the
    /// report.
    Incomplete(String),
}

/// What one module of a check saw. The answer is built from this, whatever
/// another check records meanwhile.
struct Seen {
    check: Check,
    observations: Vec<Observation>,
    suppressions: Vec<Suppression>,
}

/// What a check was asked for and what its modules saw.
pub(crate) struct Request<'a> {
    /// The one module asked for, when there was one.
    only: Option<&'a str>,
    /// By module name.
    seen: BTreeMap<String, Seen>,
}

/// One result in full, with those that share its cause.
#[derive(Debug, Serialize)]
pub struct Detail {
    /// The result asked for.
    pub finding: Listed,
    /// Other results with the same cause.
    pub same_cause: Vec<Listed>,
    /// Plain words from the module, when it has them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explanation: Option<Explain>,
}

/// Stable short name of a result: the module, the rule, the file, the place in
/// it and what was said.
pub(crate) fn id_of(observation: &Observation) -> String {
    let finding = &observation.finding;
    let mut hasher = Sha256::new();
    for part in [
        finding.module.as_bytes(),
        finding.rule.as_bytes(),
        finding.path.as_bytes(),
        &observation.place().to_le_bytes(),
        detail(finding).as_bytes(),
    ] {
        hasher.update(part);
        hasher.update([0]);
    }
    hex(&hasher.finalize()).chars().take(10).collect()
}

/// What tells one cause from another: what the module looks for, the file, and
/// either the thing named or the rule and line. A result with neither stands
/// alone: two rules that meet on one line are not taken as one cause. Current
/// results are never joined with ones still to be confirmed.
fn cause_key(item: &Listed, module: Option<&Module>) -> (bool, bool, String, Vec<u8>, String) {
    let finding = &item.finding;
    let capability = module.map_or(&finding.module, |m| &m.capability).clone();
    let named = module
        .filter(|m| m.cause_is_quoted_name)
        .and(finding.message.as_deref())
        .and_then(|m| m.split('\'').nth(1))
        .map(|name| format!("named {name}"));
    let part = named
        .or_else(|| {
            finding
                .line
                .map(|line| format!("line {line} of {}/{}", finding.module, finding.rule))
        })
        .unwrap_or_else(|| item.id.clone());
    (
        item.stale,
        item.rejected.is_some(),
        capability,
        finding.path.as_bytes().to_vec(),
        part,
    )
}

impl Report {
    /// One result for each thing to deal with. Everything that is counted is
    /// counted from these, so that every screen says the same number.
    pub fn things(&self) -> impl Iterator<Item = &Listed> {
        self.findings.iter().filter(|f| f.id == f.cause)
    }

    /// How many different things there are to deal with, current and not.
    pub fn causes(&self) -> usize {
        self.findings
            .iter()
            .map(|f| &f.cause)
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// Decides what the report amounts to. Information, such as a list of
    /// routes, is not a problem to fix.
    pub fn verdict(&self) -> Verdict {
        let names = |failed: bool| -> Vec<&str> {
            self.ran
                .iter()
                .filter(|r| r.category.is_some() && (r.status == RunStatus::Failed) == failed)
                .map(|r| r.module.as_str())
                .collect()
        };
        let mut wrong = Vec::new();
        for (modules, what) in [
            (names(true), "no result from"),
            (names(false), "did not finish"),
        ] {
            if !modules.is_empty() {
                wrong.push(format!("{what}: {}", modules.join(", ")));
            }
        }
        if !self.rejected_modules.is_empty() {
            wrong.push(format!(
                "{} module file(s) of yours cannot be used",
                self.rejected_modules.len()
            ));
        }
        if !wrong.is_empty() {
            return Verdict::Incomplete(wrong.join("; "));
        }
        let found = self
            .findings
            .iter()
            .any(|f| !f.stale && f.rejected.is_none() && f.finding.severity != Severity::Info);
        if found {
            Verdict::Findings
        } else {
            Verdict::Quiet
        }
    }
}

impl Engine {
    /// Runs the installed tools on a copy of the folder, in closed rooms. With
    /// `only`, runs that module and answers about it alone.
    pub fn check(&self, path: &Path, only: Option<&str>) -> Result<Report, EngineError> {
        self.check_watched(path, only, &Watch::silent())
    }

    /// Like [`Engine::check`], saying what it does and stopping when asked. A
    /// check that was stopped is an error: it never answers as if it had looked.
    pub fn check_watched(
        &self,
        path: &Path,
        only: Option<&str>,
        watch: &Watch<'_>,
    ) -> Result<Report, EngineError> {
        // Taken before listing: what another check records from here on may be
        // about files this one never sees, so this one must not drop it.
        let since = self.mark(path)?;
        watch.tell(Progress::Reading);
        let project = self.read(path)?;
        rustcry_modules::cleanup(&self.data);
        let available = self.load_modules()?;
        // A check of everything also reads how the project is made, so that
        // nobody has to know there is such a step.
        let readers: Vec<Module> = match only {
            Some(_) => Vec::new(),
            None => available
                .modules
                .iter()
                .filter(|m| m.produces == Produces::Facts)
                .cloned()
                .collect(),
        };
        let selected = match only {
            Some(name) => {
                let module = Self::named(available, name)?;
                if module.produces == Produces::Facts {
                    return Err(EngineError::NotAChecker(module.name));
                }
                vec![module]
            }
            None => available
                .modules
                .into_iter()
                .filter(|m| m.produces == Produces::Findings)
                .collect(),
        };
        let podman = Podman::find()
            .ok_or(EngineError::NoContainerEngine)?
            .stopping(watch.stop_flag());
        podman
            .require_rootless()
            .map_err(EngineError::ContainerEngine)?;
        let (mut installed, mut missing, mut why) = (Vec::new(), Vec::new(), Vec::new());
        for module in selected {
            match rustcry_modules::missing(&podman, &module, &self.data)
                .map_err(EngineError::ContainerEngine)?
            {
                None => installed.push(module),
                Some(what) => {
                    why.push(format!("{}: {what}", module.name));
                    missing.push(module);
                }
            }
        }
        if installed.is_empty() {
            return Err(EngineError::NeedsInstall(why));
        }
        let mut memory = self.memory(&project)?;
        let (ran, seen) =
            self.run_modules(&podman, &installed, &project, since, &mut memory, watch)?;
        // A reader that is not installed or gives no result shows up in what
        // was not covered; the findings stand without it.
        let mut changes = Vec::new();
        for module in &readers {
            if watch.stopped() {
                break;
            }
            self.read_with(Some(&podman), module, &project, &mut memory, &mut changes)?;
        }
        if watch.stopped() {
            return Err(EngineError::Cancelled);
        }
        let request = Request { only, seen };
        let mut report = self.collect(project, &memory, Some(&request))?;
        report.ran = ran;
        report.not_installed = missing.into_iter().map(|m| m.name).collect();
        Ok(report)
    }

    /// What memory holds about the findings of a folder. Nothing is run.
    pub fn findings(&self, path: &Path) -> Result<Report, EngineError> {
        let project = self.read(path)?;
        let memory = self.memory(&project)?;
        self.collect(project, &memory, None)
    }

    /// One finding in full. `id` may be shortened while it stays unambiguous.
    pub fn finding(&self, path: &Path, id: &str) -> Result<Detail, EngineError> {
        let report = self.findings(path)?;
        let mut matching = report
            .findings
            .iter()
            .filter(|f| !id.is_empty() && f.id.starts_with(id));
        let (Some(found), None) = (matching.next(), matching.next()) else {
            return Err(EngineError::UnknownFinding(id.to_owned()));
        };
        let explanation = self
            .load_modules()?
            .modules
            .into_iter()
            .find(|m| m.name == found.finding.module)
            .and_then(|m| m.explain);
        Ok(Detail {
            same_cause: report
                .findings
                .iter()
                .filter(|f| f.cause == found.cause && f.id != found.id)
                .cloned()
                .collect(),
            finding: found.clone(),
            explanation,
        })
    }

    /// Rejects a result with a reason, or opens it again when there is none.
    /// Nothing is deleted. A rejection holds while what it was about stays the
    /// same.
    pub fn decide(
        &self,
        path: &Path,
        id: &str,
        reject: Option<&str>,
        channel: Channel,
    ) -> Result<Detail, EngineError> {
        if channel == Channel::Ai {
            return Err(EngineError::ByThePerson);
        }
        let reason = reject.map(|r| clip(r.trim(), REASON_CHARS));
        if reason.as_deref() == Some("") {
            return Err(EngineError::EmptyReason);
        }
        let project = self.read(path)?;
        let mut memory = self.memory(&project)?;
        let report = self.collect(project, &memory, None)?;
        let mut matching = report
            .findings
            .iter()
            .filter(|f| !id.is_empty() && f.id.starts_with(id));
        let (Some(found), None) = (matching.next(), matching.next()) else {
            return Err(EngineError::UnknownFinding(id.to_owned()));
        };
        if reason.is_none() && found.rejected.is_none() {
            return Err(EngineError::NotRejected(found.id.clone()));
        }
        let decision = Decision {
            rule: found.finding.rule.clone(),
            path: found.finding.path.clone(),
            place: found.place,
            detail: detail(&found.finding).to_owned(),
            basis: found.basis.clone(),
            rejected: reason.is_some(),
            reason,
            at_ms: now_ms(),
            channel,
        };
        memory.decide(&found.finding.module, &decision)?;
        self.finding(path, &found.id)
    }

    /// What memory holds about the folder before it is listed. A path that is
    /// not a folder is refused by the listing itself.
    fn mark(&self, path: &Path) -> Result<Mark, EngineError> {
        match path.canonicalize() {
            Ok(root) if root.is_dir() => Ok(Memory::open(&self.data, &root)?.mark()?),
            _ => Ok(Mark::default()),
        }
    }

    fn run_modules(
        &self,
        podman: &Podman,
        installed: &[Module],
        project: &Project,
        since: Mark,
        memory: &mut Memory,
        watch: &Watch<'_>,
    ) -> Result<(Vec<ModuleResult>, BTreeMap<String, Seen>), EngineError> {
        let data = &self.data;
        let entries = &project.opened.entries;
        let gaps = Gaps::new(entries, &project.opened.report.limits);
        let key = memory.anchor_key()?;
        let mut results = Vec::new();
        let mut seen = BTreeMap::new();
        for (number, module) in installed.iter().enumerate() {
            if watch.stopped() {
                break;
            }
            watch.tell(Progress::Started {
                module: module.name.clone(),
                number: number + 1,
                of: installed.len(),
            });
            let timer = Instant::now();
            let mut check = Check {
                module: module.name.clone(),
                module_version: Some(module.version),
                image: Some(module.tool.image.clone()),
                fingerprint: rustcry_modules::fingerprint(data, module),
                input_digest: input_digest(entries),
                started_ms: now_ms(),
                duration_ms: None,
                status: RunStatus::Failed,
                category: None,
                exit_code: None,
                reason: None,
                files: None,
                left_out: 0,
                all_read: false,
            };
            // If this process dies, what stays is that the module was started.
            let started = memory.start_run(&check, since)?;
            let root = &project.opened.root;
            let outcome = rustcry_modules::run(podman, module, root, entries, data, &key);
            check.duration_ms = i64::try_from(timer.elapsed().as_millis()).ok();
            let (result, saw) = match outcome {
                Ok(run) => record_result(memory, started, module, check, run, project, &gaps)?,
                Err(error) => record_failure(memory, started, check, &error)?,
            };
            watch.tell(Progress::Ended {
                module: module.name.clone(),
                status: result.status,
            });
            results.push(result);
            seen.insert(module.name.clone(), saw);
        }
        Ok((results, seen))
    }

    /// How far each tool capability got.
    pub(crate) fn coverage_now(
        &self,
        project: &Project,
        memory: &Memory,
    ) -> Result<Vec<Coverage>, EngineError> {
        self.coverage(project, memory, &BTreeMap::new())
    }

    /// How far each tool capability got, from the runs in `seen` and, for the
    /// other modules, from what memory holds about past runs.
    fn coverage(
        &self,
        project: &Project,
        memory: &Memory,
        seen: &BTreeMap<String, Seen>,
    ) -> Result<Vec<Coverage>, EngineError> {
        let folder = self.load_modules()?;
        let available = &folder.modules;
        let data = &self.data;
        let digest = input_digest(&project.opened.entries);
        let gaps = Gaps::new(&project.opened.entries, &project.opened.report.limits);
        let mut lines = Vec::new();
        // Those the engine always speaks of, then any other a module brings.
        let mut capabilities = TOOL_CAPABILITIES.to_vec();
        for module in available {
            if !capabilities.iter().any(|(c, _)| *c == module.capability) {
                capabilities.push((&module.capability, &module.label));
            }
        }
        for (capability, label) in capabilities {
            let providers: Vec<&Module> = available
                .iter()
                .filter(|m| m.capability == capability)
                .collect();
            if providers.is_empty() {
                lines.push(Coverage::new(
                    capability,
                    label,
                    State::Unavailable,
                    "no module for this yet",
                ));
            }
            for module in providers {
                let name = &module.name;
                if module.produces == Produces::Facts {
                    let (state, reason) = self.facts_coverage(module, project, memory)?;
                    lines.push(Coverage::new(capability, label, state, reason));
                    continue;
                }
                let last = match seen.get(name) {
                    Some(own) => Some(own.check.clone()),
                    None => memory.last_check(name)?,
                };
                let (state, reason) = match last {
                    None => (State::NotRun, format!("{name} has not been run")),
                    Some(check) if check.status == RunStatus::Failed => (
                        State::NotRun,
                        format!(
                            "the last run of {name} gave no result: {}",
                            check.reason.unwrap_or_default()
                        ),
                    ),
                    Some(check) => {
                        let mut reasons = Vec::new();
                        if check.input_digest != digest {
                            reasons.push(format!("files changed since {name} last ran"));
                        }
                        if check.fingerprint != rustcry_modules::fingerprint(data, module) {
                            reasons.push(format!(
                                "{name}, its rules or its data changed since it last ran"
                            ));
                        }
                        reasons.extend(check.reason);
                        // Whatever the run said, a folder that cannot be read now
                        // is not covered.
                        if reasons.is_empty() {
                            reasons.extend(gaps.notes().iter().cloned());
                        }
                        // Files that appeared where the folder is only listed
                        // are in no digest, and no tool was given them.
                        if reasons.is_empty() {
                            let ungiven = project
                                .opened
                                .entries
                                .iter()
                                .filter(|e| e.kind == EntryKind::File && e.status != Status::Read)
                                .count();
                            if ungiven > 0 {
                                reasons.push(format!(
                                    "{ungiven} file(s) here are listed and not given to tools"
                                ));
                            }
                        }
                        let by = described(module, rustcry_modules::data_date(data, module));
                        if reasons.is_empty() {
                            (
                                State::Complete,
                                format!("by {by}, on the files as they are now: {}", module.scope),
                            )
                        } else {
                            (State::Partial, format!("by {by}: {}", reasons.join("; ")))
                        }
                    }
                };
                lines.push(Coverage::new(capability, label, state, reason));
            }
        }
        if !folder.rejected.is_empty() {
            let why: Vec<String> = folder
                .rejected
                .iter()
                .map(|r| r.error.to_string())
                .collect();
            lines.push(Coverage::new(
                "modules",
                "Module files of yours",
                State::Unavailable,
                why.join("; "),
            ));
        }
        Ok(lines)
    }

    /// What memory holds, as the answer to `request`, or as it stands. All of it
    /// is read as it was at one moment, whatever another check records meanwhile.
    pub(crate) fn collect(
        &self,
        project: Project,
        memory: &Memory,
        request: Option<&Request<'_>>,
    ) -> Result<Report, EngineError> {
        memory.at_one_moment(|| self.collect_now(project, memory, request))
    }

    fn collect_now(
        &self,
        project: Project,
        memory: &Memory,
        request: Option<&Request<'_>>,
    ) -> Result<Report, EngineError> {
        let none = BTreeMap::new();
        let seen = request.map_or(&none, |r| &r.seen);
        let coverage = self.coverage(&project, memory, seen)?;
        let data = &self.data;
        let folder = self.load_modules()?;
        let available = &folder.modules;
        let entries = &project.opened.entries;
        let digest = input_digest(entries);
        let mut findings = Vec::new();
        let mut suppressions = Vec::new();
        for name in memory.modules_run()? {
            if request.is_some_and(|r| r.only.is_some_and(|only| only != name)) {
                continue;
            }
            let own = seen.get(&name);
            let answered = own.filter(|s| s.check.status != RunStatus::Failed);
            // What this check did not look at cannot decide its answer.
            let unasked = match (own, answered) {
                (_, Some(_)) => None,
                (Some(_), None) => Some("its module gave no result in this check"),
                (None, None) => request.map(|_| "its module did not run in this check"),
            };
            // By id, as this check saw it: what memory holds under one may be
            // of another check that ran meanwhile, about other code.
            let saw: BTreeMap<String, &Observation> = own
                .iter()
                .flat_map(|s| &s.observations)
                .map(|o| (id_of(o), o))
                .collect();
            let mut listed = BTreeSet::new();
            let fingerprint = available
                .iter()
                .find(|m| m.name == name)
                .map(|m| rustcry_modules::fingerprint(data, m));
            for item in memory.reported(&name)? {
                let finding = &item.observation.finding;
                let now = entries
                    .binary_search_by(|e| e.path.cmp(&finding.path))
                    .ok()
                    .and_then(|at| entries.get(at));
                let id = id_of(&item.observation);
                // What this very check reported is current in its answer: the
                // file may have been edited between being listed and copied, or
                // another check may have recorded in between.
                let seen_now = saw.contains_key(&id);
                listed.insert(id.clone());
                // A result that names no file is about the project as a whole.
                let whole = finding.path.as_bytes().is_empty();
                // Only the run that saw it says which project it was about: a
                // later one that failed or is running says nothing.
                let changed = if whole {
                    item.input_digest != digest
                } else {
                    now.is_none_or(|e| e.sha256 != item.observation.file_sha256)
                };
                let why = if name == AI_MODULE {
                    // A suspicion is about the file as it was read; no run of a
                    // tool confirms or removes it.
                    changed.then_some(FILE_CHANGED)
                } else if seen_now {
                    None
                } else if changed && whole {
                    Some("the project changed since it was reported")
                } else if changed {
                    Some(FILE_CHANGED)
                } else if !item.confirmed {
                    Some("the latest run did not report it, without showing that it is gone")
                } else if fingerprint.as_ref() != Some(&item.fingerprint) {
                    Some("the tool or its rules changed since it was reported")
                } else {
                    unasked
                };
                let (observation, digest_of_it) = match (saw.get(&id), own) {
                    (Some(mine), Some(own)) => ((*mine).clone(), &own.check.input_digest),
                    _ => (item.observation, &item.input_digest),
                };
                findings.push(Listed::new(observation, digest_of_it, why));
            }
            // What this check saw and another has dropped since is still part
            // of its answer.
            if let Some(own) = own {
                for observation in &own.observations {
                    if listed.insert(id_of(observation)) {
                        let digest = &own.check.input_digest;
                        findings.push(Listed::new(observation.clone(), digest, None));
                    }
                }
            }
            let decisions = memory.decisions(&name)?;
            for item in findings.iter_mut().filter(|f| f.finding.module == name) {
                apply(item, &decisions, entries);
            }
            match answered {
                Some(own) => suppressions.extend(own.suppressions.iter().cloned()),
                None => suppressions.extend(memory.suppressions(&name)?),
            }
        }
        findings.sort_by(|a, b| {
            let key = |f: &Listed| (f.rejected.is_some(), f.stale, f.finding.severity);
            key(a)
                .cmp(&key(b))
                .then_with(|| a.finding.path.cmp(&b.finding.path))
                .then_with(|| a.finding.line.cmp(&b.finding.line))
        });
        for kept in memory.opinions()? {
            let Some(reading) = Reading::from_name(&kept.verdict) else {
                continue;
            };
            for item in findings.iter_mut().filter(|f| f.id == kept.finding) {
                let now = entries
                    .binary_search_by(|e| e.path.cmp(&item.finding.path))
                    .ok()
                    .and_then(|at| entries.get(at))
                    .and_then(|e| e.sha256.as_deref());
                if now == Some(kept.sha256.as_str()) {
                    item.opinion = Some(Opinion {
                        reading,
                        why: kept.why.clone(),
                    });
                }
            }
        }
        let mut causes = BTreeMap::new();
        for item in &mut findings {
            let module = available.iter().find(|m| m.name == item.finding.module);
            item.cause = causes
                .entry(cause_key(item, module))
                .or_insert_with(|| item.id.clone())
                .clone();
        }
        suppressions.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.what.cmp(&b.what)));
        Ok(Report {
            root: project.root,
            ran: Vec::new(),
            not_installed: Vec::new(),
            findings,
            suppressions,
            coverage,
            rejected_modules: match request {
                Some(r) if r.only.is_some() => Vec::new(),
                _ => folder
                    .rejected
                    .iter()
                    .map(|r| r.error.to_string())
                    .collect(),
            },
        })
    }
}

/// Why a result is to be confirmed when its own file is not what it was.
const FILE_CHANGED: &str = "the file changed, is gone or could not be read since it was reported";

/// Marks what a person decided about a result, when it still holds.
fn apply(item: &mut Listed, decisions: &[Decision], entries: &[Entry]) {
    let said = detail(&item.finding);
    let same =
        |d: &&Decision| d.rule == item.finding.rule && d.place == item.place && d.detail == said;
    let here = decisions
        .iter()
        .filter(same)
        .find(|d| d.path == item.finding.path);
    if let Some(decision) = here {
        if !decision.rejected {
            return;
        }
        // The basis comes from the run that saw it: once the file changed it
        // says nothing about the code there now.
        if decision.basis == item.basis && item.why == Some(FILE_CHANGED) {
            item.note = Some(
                "you rejected it before; its file changed since, so check again to see whether that still holds"
                    .to_owned(),
            );
        } else if decision.basis == item.basis {
            item.rejected = Some(Rejection {
                reason: decision.reason.clone().unwrap_or_default(),
                at: decision.at_ms / 1000,
                channel: decision.channel,
            });
        } else {
            item.note = Some(
                "you rejected it before; what it was about changed, so it is open again".to_owned(),
            );
        }
        return;
    }
    // The same code under another name, the old one being gone. It is only
    // said: a decision does not move by itself.
    let gone = |path: &RelPath| entries.binary_search_by(|e| e.path.cmp(path)).is_err();
    let moved = decisions
        .iter()
        .filter(same)
        .find(|d| d.rejected && d.basis == item.basis && gone(&d.path));
    if let Some(earlier) = moved {
        item.note = Some(format!(
            "you rejected the same code in {}, which is gone; reject this one if that still holds",
            earlier.path.display()
        ));
    }
}

/// The module's name, with what a reader of its coverage should know about it:
/// that it stands in for a built-in one, and how old its downloaded data is.
fn described(module: &Module, data_date: Option<i64>) -> String {
    let mut notes = Vec::new();
    if module.source == Source::ReplacesBuiltIn {
        notes.push("yours, in place of the built-in one".to_owned());
    }
    if let Some(date) = data_date {
        let days = (now_ms() / 1000).saturating_sub(date).max(0) / 86_400;
        notes.push(match days {
            0 => "data from today".to_owned(),
            1 => "data from 1 day ago".to_owned(),
            days => format!("data from {days} days ago"),
        });
    }
    if notes.is_empty() {
        module.name.clone()
    } else {
        format!("{} ({})", module.name, notes.join(", "))
    }
}

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Why a run that produced a result does not cover everything.
fn reasons(module: &Module, run: &Run, gaps: &Gaps) -> Vec<String> {
    let mut reasons = run.incomplete.clone();
    if run.troubled > 0 {
        reasons.push(format!("{} file(s) could not be read whole", run.troubled));
    }
    reasons.extend(gaps.notes().iter().cloned());
    if run.changed > 0 {
        reasons.push(format!(
            "{} file(s) changed while being copied; the newer content was looked at",
            run.changed
        ));
    }
    if run.left_out > 0 {
        reasons.push(format!(
            "{} file(s) not given to it ({})",
            run.left_out,
            run.why_left_out.join(", ")
        ));
    }
    if module.partial {
        reasons.push(module.scope.clone());
    }
    reasons
}

fn record_result(
    memory: &mut Memory,
    started: Started,
    module: &Module,
    mut check: Check,
    run: Run,
    project: &Project,
    gaps: &Gaps,
) -> Result<(ModuleResult, Seen), EngineError> {
    let reasons = reasons(module, &run, gaps);
    check.status = if reasons.is_empty() {
        RunStatus::Complete
    } else {
        RunStatus::Partial
    };
    check.reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    // A tool that did not end as it should is not a failed one: what it did
    // report is kept, and the answer is not a success.
    let category = run.unfinished.then_some("unfinished");
    check.category = category.map(str::to_owned);
    check.fingerprint = run.fingerprint.clone();
    check.files = Some(run.files);
    check.left_out = run.left_out;
    let entries = &project.opened.entries;
    check.all_read = !run.unfinished
        && run.incomplete.is_empty()
        && entries
            .iter()
            .filter(|e| e.kind == EntryKind::File && e.status == Status::Read)
            .all(|e| run.given.get(&e.path) == e.sha256.as_ref());
    let gone = |path: &_| gaps.confirms_gone(entries, path);
    let examined = Examined {
        fingerprint: &run.fingerprint,
        whole: run.incomplete.is_empty(),
        everything: run.left_out == 0 && gaps.notes().is_empty(),
        given: &run.given,
        gone: &gone,
    };
    let FindingChanges { new, gone, kept } = memory.record_run(
        started,
        &check,
        &run.observations,
        &run.suppressions,
        &|r| examined.drops(&r.observation.finding.path, &r.fingerprint),
    )?;
    let result = ModuleResult {
        module: check.module.clone(),
        status: check.status,
        error: None,
        category,
        reasons,
        files: run.files,
        left_out: run.left_out,
        new,
        no_longer_reported: gone,
        to_confirm: kept,
    };
    let seen = Seen {
        check,
        observations: run.observations,
        suppressions: run.suppressions,
    };
    Ok((result, seen))
}

fn record_failure(
    memory: &mut Memory,
    started: Started,
    mut check: Check,
    error: &RunError,
) -> Result<(ModuleResult, Seen), EngineError> {
    // The message is written by the engine: nothing the tool said is in it.
    let message = error.to_string();
    check.category = Some(error.category().to_owned());
    check.exit_code = error.exit_code();
    check.reason = Some(message.clone());
    memory.record_run(started, &check, &[], &[], &|_| false)?;
    let result = ModuleResult {
        module: check.module.clone(),
        status: RunStatus::Failed,
        error: Some(message),
        category: Some(error.category()),
        reasons: Vec::new(),
        files: 0,
        left_out: 0,
        new: 0,
        no_longer_reported: 0,
        to_confirm: 0,
    };
    let seen = Seen {
        check,
        observations: Vec::new(),
        suppressions: Vec::new(),
    };
    Ok((result, seen))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(rule: &str, line: u32, message: &str) -> Finding {
        Finding {
            module: "m".into(),
            rule: rule.into(),
            title: "t".into(),
            severity: Severity::Low,
            path: RelPath::from_bytes("a"),
            line: Some(line),
            message: Some(message.into()),
        }
    }

    fn seen(finding: Finding) -> Observation {
        Observation {
            finding,
            file_sha256: None,
            anchor: None,
        }
    }

    fn cause_of(finding: Finding, stale: bool) -> (bool, bool, String, Vec<u8>, String) {
        let why = stale.then_some("old");
        cause_key(&Listed::new(seen(finding), "d", why), None)
    }

    #[test]
    fn an_id_follows_the_place_and_the_words_and_not_the_weight() {
        let first = finding("r", 3, "said");
        let graver = Finding {
            severity: Severity::High,
            ..first.clone()
        };
        let id = |f: &Finding| id_of(&seen(f.clone()));
        assert_eq!(id(&first), id(&graver));
        // With no anchor, the line number is what tells its place.
        assert_ne!(id(&first), id(&finding("r", 4, "said")));
        assert_ne!(id(&first), id(&finding("r", 3, "said otherwise")));
        assert_ne!(id(&first), id(&finding("s", 3, "said")));
        // With one, a line that moved is the same result.
        let anchored = |line| {
            id_of(&Observation {
                anchor: Some(rustcry_core::finding::Anchor {
                    place: -7,
                    around: "x".to_owned(),
                }),
                ..seen(finding("r", line, "said"))
            })
        };
        assert_eq!(anchored(3), anchored(9));
    }

    #[test]
    fn meeting_on_a_line_does_not_make_two_rules_one_cause() {
        let one = cause_of(finding("r", 3, "x"), false);
        assert_eq!(one, cause_of(finding("r", 3, "y"), false));
        assert_ne!(one, cause_of(finding("s", 3, "x"), false));
        assert_ne!(one, cause_of(finding("r", 4, "x"), false));
        // What is to be confirmed is never joined with what is current.
        assert_ne!(one, cause_of(finding("r", 3, "x"), true));
    }
}
