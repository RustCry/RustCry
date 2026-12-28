//! The AI's reading of a finding of a tool: whether it holds in this project.
//! It is shown beside the finding. Only a person rejects one.

use crate::{AI_MODULE, Engine, EngineError, check, suspicions::tidy};
use rustcry_core::{path::RelPath, text::redact_prose};
use rustcry_store::StoredOpinion;
use serde::Serialize;
use std::path::Path;

/// Most characters of the reason.
const WHY_CHARS: usize = 600;

/// What the AI concluded after reading the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    /// The code shows the flaw the tool points at.
    Holds,
    /// The code shows why it is not one here.
    DoesNotHold,
    /// It cannot be told from what was read.
    Unsure,
}

impl Reading {
    /// The word it is kept and asked with.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Holds => "holds",
            Self::DoesNotHold => "does_not_hold",
            Self::Unsure => "unsure",
        }
    }

    /// The reading a word stands for.
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Holds, Self::DoesNotHold, Self::Unsure]
            .into_iter()
            .find(|r| r.as_str() == name)
    }
}

/// A reading with its reason.
#[derive(Clone, Debug, Serialize)]
pub struct Opinion {
    /// What was concluded.
    pub reading: Reading,
    /// Why, in the words of the AI. Not verified.
    pub why: String,
}

impl Engine {
    /// Keeps the AI's reading of the finding `id`, when the AI was shown the
    /// code it is about, as it is now. Its own suspicions it reads again only
    /// after their file changed: then `holds` says the flaw is still there and
    /// `does_not_hold` that it no longer is. A `does_not_hold` needs a cited
    /// line shown to the AI from the current file.
    pub fn assess(
        &self,
        path: &Path,
        id: &str,
        reading: Reading,
        why: &str,
        evidence: Option<(&RelPath, u32)>,
    ) -> Result<String, EngineError> {
        let why = tidy(why, WHY_CHARS);
        if why.is_empty() {
            return Err(EngineError::EmptyNote);
        }
        let found = self.finding(path, id)?.finding;
        let own = found.finding.module == AI_MODULE;
        if own && !found.stale {
            return Err(EngineError::Unchanged);
        }
        let project = self.read(path)?;
        let mut memory = self.memory(&project)?;
        let file = &found.finding.path;
        let sha256 = crate::ai_read::listed(&project, file)?.sha256.clone();
        let Some(sha256) = sha256 else {
            return Err(EngineError::NotSeen);
        };
        // A finding about a whole file, such as a library of a list, is read
        // when anything of the file was.
        // The lines of a changed file may have moved.
        let seen = match found.finding.line.filter(|_| !own) {
            Some(line) => memory.was_seen(file, &sha256, line)?,
            None => memory
                .seen_files()?
                .iter()
                .any(|(seen, of)| seen == file && *of == sha256),
        };
        if !seen {
            return Err(EngineError::NotSeen);
        }
        let mut proof = None;
        let why = if reading == Reading::DoesNotHold {
            let Some((file, line)) = evidence else {
                return Err(EngineError::NotSeen);
            };
            let Some(sha256) = crate::ai_read::listed(&project, file)?.sha256.as_deref() else {
                return Err(EngineError::NotSeen);
            };
            if line == 0 || !memory.was_seen(file, sha256, line)? {
                return Err(EngineError::NotSeen);
            }
            proof = Some((file.clone(), sha256.to_owned()));
            format!("{}:{line} — {why}", redact_prose(&file.display()))
        } else {
            why
        };
        memory.keep_opinion(
            &StoredOpinion {
                finding: found.id.clone(),
                verdict: reading.as_str().to_owned(),
                why,
                sha256,
                proof,
            },
            check::now_ms(),
        )?;
        Ok(found.id)
    }
}
