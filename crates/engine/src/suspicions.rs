//! What the AI suspects, kept as a finding of its own: listed, rejected and
//! confirmed like those of the tools, and never taken for proven.
//!
//! The engine accepts a suspicion only about a line it gave to the AI, as the
//! file is now. Nothing here can remove or change what a tool reported.

use crate::{Engine, EngineError, check};
use rustcry_core::{
    finding::{Finding, Observation, RunStatus, Severity},
    path::RelPath,
    text::redact_prose,
};
use rustcry_intake::input_digest;
use rustcry_store::Check;
use std::path::Path;

/// The name under which suspicions are kept. No module may take it.
pub const AI_MODULE: &str = "ai";

/// Most characters of the title and of each of the other texts.
const TITLE_CHARS: usize = 120;
/// The module that finds the addresses a program answers.
const ROUTES: &str = "noir";
const TEXT_CHARS: usize = 600;

/// How sure the AI says it is. It is not how grave the flaw would be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    /// Little more than a guess.
    Low,
    /// The code points to it.
    Medium,
    /// The code shows it; still not tried.
    High,
}

impl Confidence {
    /// The name it is written with.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// Something the AI thinks may be a flaw.
#[derive(Debug)]
pub struct Suspicion<'a> {
    /// Where it is.
    pub file: &'a RelPath,
    /// The line that was read.
    pub line: u32,
    /// The kind of flaw, by its number in the CWE list.
    pub cwe: u32,
    /// Its name, in a few words.
    pub title: &'a str,
    /// What someone could do with it.
    pub impact: &'a str,
    /// How the person can tell whether it is so.
    pub confirm: &'a str,
    /// What the person can change, in words.
    pub change: &'a str,
    /// How grave it would be.
    pub severity: Severity,
    /// How sure the AI is.
    pub confidence: Confidence,
}

/// One line of at most `most` characters, with credentials taken out.
pub(crate) fn tidy(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    redact_prose(&line).chars().take(most).collect()
}

impl Engine {
    /// Keeps that these ranges of lines, of files as they are now, were given
    /// to the AI.
    pub fn ai_saw(&self, path: &Path, shown: &[(RelPath, u32, u32)]) -> Result<(), EngineError> {
        if shown.is_empty() {
            return Ok(());
        }
        let project = self.read(path)?;
        let mut memory = self.memory(&project)?;
        for (file, first, last) in shown {
            let sha256 = crate::ai_read::listed(&project, file)?.sha256.clone();
            if let Some(sha256) = sha256 {
                memory.saw(file, &sha256, *first, *last)?;
            }
        }
        Ok(())
    }

    /// The files of which lines were given to the AI and that are still as
    /// they were then, and those that changed since.
    pub fn ai_seen(&self, path: &Path) -> Result<(Vec<RelPath>, Vec<RelPath>), EngineError> {
        let project = self.read(path)?;
        let memory = self.memory(&project)?;
        let mut now = std::collections::BTreeMap::new();
        for (file, sha256) in memory.seen_files()? {
            let current = crate::ai_read::listed(&project, &file)
                .ok()
                .and_then(|e| e.sha256.clone());
            *now.entry(file).or_insert(false) |= current.as_deref() == Some(sha256.as_str());
        }
        let (as_read, changed): (Vec<_>, Vec<_>) = now.into_iter().partition(|(_, same)| *same);
        let names = |list: Vec<(RelPath, bool)>| list.into_iter().map(|(p, _)| p).collect();
        Ok((names(as_read), names(changed)))
    }

    /// The files where the program answers requests, and of those the ones no
    /// AI was shown as they are now. Both are empty until the tool that finds
    /// the addresses has run.
    pub fn ai_routes(&self, path: &Path) -> Result<(usize, Vec<RelPath>), EngineError> {
        let answering: std::collections::BTreeSet<RelPath> = self
            .findings(path)?
            .findings
            .into_iter()
            .filter(|f| f.finding.module == ROUTES && !f.finding.path.as_bytes().is_empty())
            .map(|f| f.finding.path)
            .collect();
        let (read, _) = self.ai_seen(path)?;
        let all = answering.len();
        let unread = answering
            .into_iter()
            .filter(|file| !read.contains(file))
            .collect();
        Ok((all, unread))
    }

    /// Keeps a suspicion and gives back the id it is listed by.
    pub fn suspect(&self, path: &Path, suspicion: &Suspicion<'_>) -> Result<String, EngineError> {
        let title = tidy(suspicion.title, TITLE_CHARS);
        let impact = tidy(suspicion.impact, TEXT_CHARS);
        let confirm = tidy(suspicion.confirm, TEXT_CHARS);
        let change = tidy(suspicion.change, TEXT_CHARS);
        if [&title, &impact, &confirm, &change]
            .iter()
            .any(|t| t.is_empty())
        {
            return Err(EngineError::EmptyNote);
        }
        let project = self.read(path)?;
        let mut memory = self.memory(&project)?;
        let sha256 = crate::ai_read::listed(&project, suspicion.file)?
            .sha256
            .clone();
        let seen = match &sha256 {
            Some(sha256) => memory.was_seen(suspicion.file, sha256, suspicion.line)?,
            None => false,
        };
        if !seen {
            return Err(EngineError::NotSeen);
        }
        let observation = Observation {
            finding: Finding {
                module: AI_MODULE.to_owned(),
                rule: format!("CWE-{}", suspicion.cwe),
                title,
                severity: suspicion.severity,
                path: suspicion.file.clone(),
                line: Some(suspicion.line),
                message: Some(format!(
                    "What someone could do: {impact} To confirm: {confirm} What to change: {change} \
                     Certainty of the AI: {}.",
                    suspicion.confidence.as_str()
                )),
            },
            file_sha256: sha256,
            anchor: None,
        };
        let check = Check {
            module: AI_MODULE.to_owned(),
            module_version: None,
            image: None,
            fingerprint: AI_MODULE.to_owned(),
            input_digest: input_digest(&project.opened.entries),
            started_ms: check::now_ms(),
            duration_ms: None,
            status: RunStatus::Complete,
            category: None,
            exit_code: None,
            reason: None,
            files: None,
            left_out: 0,
            all_read: false,
        };
        let id = check::id_of(&observation);
        let since = memory.mark()?;
        let started = memory.start_run(&check, since)?;
        // Nothing of what was there is ever dropped.
        memory.record_run(started, &check, &[observation], &[], &|_| false)?;
        Ok(id)
    }
}
