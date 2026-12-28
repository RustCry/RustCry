//! Listing findings and saying what they amount to.

use super::{Detail, Listed, Rejection, Report, Request, Verdict, now_ms};
use crate::{AI_MODULE, Engine, EngineError, Opinion, Reading, reading::Project};
use rustcry_core::{
    finding::{Finding, Observation, RunStatus, Severity},
    inventory::Entry,
    path::RelPath,
    record::Channel,
    text::hex,
};
use rustcry_intake::input_digest;
use rustcry_modules::Module;
use rustcry_store::{Decision, Memory, detail};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Longest reason kept for a rejection.
const REASON_CHARS: usize = 500;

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
    /// What memory holds about the findings of a folder. Nothing is run.
    pub fn findings(&self, path: &Path) -> Result<Report, EngineError> {
        let project = self.read(path)?;
        self.findings_for(&project)
    }

    pub(crate) fn findings_for(&self, project: &Project) -> Result<Report, EngineError> {
        let memory = self.memory(project)?;
        self.collect(project, &memory)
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
        let report = self.collect(&project, &memory)?;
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

    pub(crate) fn collect(
        &self,
        project: &Project,
        memory: &Memory,
    ) -> Result<Report, EngineError> {
        self.collect_report(project, memory, None)
    }

    /// What memory holds, as the answer to `request`, or as it stands. All of it
    /// is read as it was at one moment, whatever another check records meanwhile.
    pub(super) fn collect_report(
        &self,
        project: &Project,
        memory: &Memory,
        request: Option<&Request<'_>>,
    ) -> Result<Report, EngineError> {
        memory.at_one_moment(|| self.collect_now(project, memory, request))
    }

    fn collect_now(
        &self,
        project: &Project,
        memory: &Memory,
        request: Option<&Request<'_>>,
    ) -> Result<Report, EngineError> {
        let none = BTreeMap::new();
        let seen = request.map_or(&none, |r| &r.seen);
        let coverage = self.coverage(project, memory, seen)?;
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
            let holds = |path: &RelPath, sha256: &str| {
                entries
                    .binary_search_by(|e| e.path.cmp(path))
                    .ok()
                    .and_then(|at| entries.get(at))
                    .and_then(|e| e.sha256.as_deref())
                    == Some(sha256)
            };
            if kept.proof.as_ref().is_some_and(|(p, s)| !holds(p, s)) {
                continue;
            }
            for item in findings.iter_mut().filter(|f| f.id == kept.finding) {
                if holds(&item.finding.path, &kept.sha256) {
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
            root: project.root.clone(),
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

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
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
