//! Running modules, remembering what they report and saying what it covers.

mod coverage;
mod report;
mod run;

pub(crate) use report::id_of;

use crate::Opinion;
use rustcry_core::{
    finding::{Finding, Observation, RunStatus, Suppression},
    map::Coverage,
    record::Channel,
};
use rustcry_modules::Explain;
use rustcry_store::Check;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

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
struct Request<'a> {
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

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
