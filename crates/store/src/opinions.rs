//! What an AI said about a finding of a tool, after reading the code. It is a
//! reading beside the finding: it never changes what the tool reported nor
//! what counts.

use crate::{Memory, StoreError};
use rusqlite::params;
use rustcry_core::path::RelPath;

/// The latest reading of each finding, of the file as it then was.
pub(crate) const OPINIONS: &str = "
CREATE TABLE opinion (
    finding TEXT PRIMARY KEY,
    verdict TEXT NOT NULL,
    why TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    at_ms INTEGER NOT NULL
) WITHOUT ROWID;";

/// A false alarm rests on a line that may be in another file: what that file
/// held is kept, so that the reading falls when it changes.
pub(crate) const PROOFS: &str = "
ALTER TABLE opinion ADD COLUMN proof_path BLOB;
ALTER TABLE opinion ADD COLUMN proof_sha256 TEXT;";

/// One reading, as kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredOpinion {
    /// The id of the finding it is about.
    pub finding: String,
    /// The word for what was concluded.
    pub verdict: String,
    /// Why.
    pub why: String,
    /// The content of the file it was about.
    pub sha256: String,
    /// The file it rests on and what it held, when another line is the proof.
    pub proof: Option<(RelPath, String)>,
}

impl Memory {
    /// Keeps a reading, in place of an earlier one of the same finding.
    pub fn keep_opinion(&mut self, opinion: &StoredOpinion, at_ms: i64) -> Result<(), StoreError> {
        self.connection.execute(
            "INSERT OR REPLACE INTO opinion
                 (finding, verdict, why, sha256, at_ms, proof_path, proof_sha256)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                opinion.finding,
                opinion.verdict,
                opinion.why,
                opinion.sha256,
                at_ms,
                opinion.proof.as_ref().map(|(path, _)| path.as_bytes()),
                opinion.proof.as_ref().map(|(_, sha256)| sha256)
            ],
        )?;
        Ok(())
    }

    /// Every reading that is kept.
    pub fn opinions(&self) -> Result<Vec<StoredOpinion>, StoreError> {
        let mut statement = self.connection.prepare(
            "SELECT finding, verdict, why, sha256, proof_path, proof_sha256 FROM opinion",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(StoredOpinion {
                finding: row.get(0)?,
                verdict: row.get(1)?,
                why: row.get(2)?,
                sha256: row.get(3)?,
                proof: row
                    .get::<_, Option<Vec<u8>>>(4)?
                    .map(RelPath::from_bytes)
                    .zip(row.get(5)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
