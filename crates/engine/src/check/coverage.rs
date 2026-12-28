//! What the runs of the tools covered and what they left out.

use super::{Seen, now_ms};
use crate::{Engine, EngineError, reading::Project};
use rustcry_core::{
    finding::RunStatus,
    gaps::Gaps,
    inventory::{EntryKind, Status},
    map::{Coverage, State},
};
use rustcry_intake::input_digest;
use rustcry_modules::{Module, Produces, Source};
use rustcry_store::Memory;
use std::collections::BTreeMap;

/// Capabilities that a tool provides.
const TOOL_CAPABILITIES: [(&str, &str); 4] = [
    ("secrets", "Secrets left in files"),
    ("dependencies", "Known flaws in dependencies"),
    ("patterns", "Risky patterns in code"),
    ("routes", "Addresses the program answers"),
];

impl Engine {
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
    pub(super) fn coverage(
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
