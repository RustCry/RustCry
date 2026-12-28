//! Where the work on a project stands and what would come next. The engine
//! says it from what it keeps: no AI is asked.

use crate::{AI_MODULE, Engine, EngineError, Reading, Severity, State};
use serde::Serialize;
use std::path::Path;

/// Whether the project was described, and by whom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Described {
    /// Nobody said what it is.
    No,
    /// An AI wrote a draft that waits for the person.
    Draft,
    /// The person said it or confirmed it.
    Yes,
}

/// What would move the work on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NextStep {
    /// Nothing was checked yet.
    Check,
    /// Files changed since the last check.
    CheckAgain,
    /// Code changed under suspicions of an AI, which did not look again.
    Verify,
    /// An AI has not looked at the project.
    Audit,
    /// Files that answer requests were not read.
    ReadTheRest,
    /// A draft of what the project is waits to be confirmed.
    Confirm,
    /// There are findings to go through.
    Review,
    /// Nothing is waiting: the report can be written.
    Report,
}

/// The state of the work on a project.
#[derive(Debug, Serialize)]
pub struct Status {
    /// Whether any tool ran.
    pub checked: bool,
    /// Whether files changed since a tool that reported ran.
    pub changed: bool,
    /// Current findings of the tools, above information.
    pub tools: usize,
    /// Of those, the ones an AI read, and of those the ones it took for false.
    pub assessed: usize,
    /// Of those read, the ones it took for false.
    pub false_alarms: usize,
    /// Current suspicions of an AI.
    pub suspicions: usize,
    /// Suspicions whose file changed and that were not looked at again.
    pub to_confirm: usize,
    /// Suspicions an AI looked at again and found gone.
    pub gone: usize,
    /// Findings the person rejected.
    pub rejected: usize,
    /// How many of those current are high.
    pub high: usize,
    /// Files that answer requests, and how many an AI did not see.
    pub routes: usize,
    /// Of those, the ones an AI did not see.
    pub unread: usize,
    /// Whether an AI was shown anything of the project as it is.
    pub ai_looked: bool,
    /// Whether the project was described.
    pub described: Described,
    /// What would move the work on.
    pub next: NextStep,
}

impl Engine {
    /// Where the work on the project at `path` stands.
    pub fn status(&self, path: &Path) -> Result<Status, EngineError> {
        let report = self.findings(path)?;
        let resume = self.resume_whole(path)?;
        let (routes, unread) = self.ai_routes(path)?;
        let (read, _) = self.ai_seen(path)?;
        let checked = !resume.runs.is_empty();
        let changed = report
            .coverage
            .iter()
            .any(|c| c.state == State::Partial && c.reason.contains("files changed"));
        let current: Vec<_> = report
            .findings
            .iter()
            .filter(|f| {
                // A suspicion that was seen to be still there counts again.
                let still = f
                    .opinion
                    .as_ref()
                    .is_some_and(|o| o.reading == Reading::Holds);
                (!f.stale || (still && f.finding.module == AI_MODULE))
                    && f.rejected.is_none()
                    && f.finding.severity != Severity::Info
            })
            .collect();
        let tools: Vec<_> = current
            .iter()
            .filter(|f| f.finding.module != AI_MODULE)
            .collect();
        let changed_under = report
            .findings
            .iter()
            .filter(|f| f.stale && f.rejected.is_none() && f.finding.module == AI_MODULE);
        let to_confirm = changed_under
            .clone()
            .filter(|f| f.opinion.is_none())
            .count();
        let gone = changed_under
            .filter(|f| {
                f.opinion
                    .as_ref()
                    .is_some_and(|o| o.reading == Reading::DoesNotHold)
            })
            .count();
        let described = if resume.profile_draft.is_some() {
            Described::Draft
        } else if resume.profile.is_some() {
            Described::Yes
        } else {
            Described::No
        };
        let mut status = Status {
            checked,
            changed,
            tools: tools.len(),
            assessed: tools.iter().filter(|f| f.opinion.is_some()).count(),
            false_alarms: tools
                .iter()
                .filter(|f| {
                    f.opinion
                        .as_ref()
                        .is_some_and(|o| o.reading == Reading::DoesNotHold)
                })
                .count(),
            suspicions: current.len() - tools.len(),
            to_confirm,
            gone,
            rejected: report
                .findings
                .iter()
                .filter(|f| f.rejected.is_some())
                .count(),
            high: current
                .iter()
                .filter(|f| f.finding.severity == Severity::High)
                .count(),
            routes,
            unread: unread.len(),
            ai_looked: !read.is_empty(),
            described,
            next: NextStep::Report,
        };
        status.next = next_step(&status, current.len());
        Ok(status)
    }
}

fn next_step(status: &Status, current: usize) -> NextStep {
    if !status.checked {
        NextStep::Check
    } else if status.to_confirm > 0 {
        NextStep::Verify
    } else if status.changed {
        NextStep::CheckAgain
    } else if !status.ai_looked {
        NextStep::Audit
    } else if status.unread > 0 {
        NextStep::ReadTheRest
    } else if status.described == Described::Draft {
        NextStep::Confirm
    } else if current > 0 {
        NextStep::Review
    } else {
        NextStep::Report
    }
}
