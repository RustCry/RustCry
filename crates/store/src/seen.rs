//! Which lines of which files were given to an AI. The engine writes it, not
//! the AI: it is what was shown, which is not the same as looked at well.

use crate::{Memory, StoreError};
use rusqlite::params;
use rustcry_core::path::RelPath;

/// Ranges of lines, each of a file as it was.
pub(crate) const SEEN: &str = "
CREATE TABLE seen (
    path BLOB NOT NULL,
    sha256 TEXT NOT NULL,
    first INTEGER NOT NULL,
    last INTEGER NOT NULL,
    PRIMARY KEY (path, sha256, first, last)
) WITHOUT ROWID;";

impl Memory {
    /// Keeps that the lines `first` to `last` of the file at `path`, whose
    /// content was `sha256`, were given.
    pub fn saw(
        &mut self,
        path: &RelPath,
        sha256: &str,
        first: u32,
        last: u32,
    ) -> Result<(), StoreError> {
        self.connection.execute(
            "INSERT OR IGNORE INTO seen (path, sha256, first, last) VALUES (?1, ?2, ?3, ?4)",
            params![path.as_bytes(), sha256, first, last],
        )?;
        Ok(())
    }

    /// Whether that line of that content was given.
    pub fn was_seen(&self, path: &RelPath, sha256: &str, line: u32) -> Result<bool, StoreError> {
        Ok(self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM seen
             WHERE path = ?1 AND sha256 = ?2 AND first <= ?3 AND last >= ?3)",
            params![path.as_bytes(), sha256, line],
            |row| row.get(0),
        )?)
    }

    /// Every file of which something was given, with the content it then had.
    pub fn seen_files(&self) -> Result<Vec<(RelPath, String)>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT DISTINCT path, sha256 FROM seen ORDER BY path")?;
        let rows = statement.query_map([], |row| {
            Ok((
                RelPath::from_bytes(row.get::<_, Vec<u8>>(0)?),
                row.get::<_, String>(1)?,
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
