//! How a database file of a project is made: its tables, rules and views, and
//! not one row.

use crate::StoreError;
use rusqlite::{Connection, OpenFlags};
use std::{io::Write as _, os::unix::fs::OpenOptionsExt as _, path::Path};

/// What every SQLite file starts with.
const MAGIC: &[u8] = b"SQLite format 3\0";

/// Whether `content` is an SQLite database.
pub fn is_database(content: &[u8]) -> bool {
    content.starts_with(MAGIC)
}

/// The statements that made the database in `content`. The file is not trusted:
/// it is read from a private copy, read only, and only its list of parts.
pub fn database_outline(data_dir: &Path, content: &[u8]) -> Result<Vec<String>, StoreError> {
    let copy = data_dir.join(format!("outline-{}.tmp", std::process::id()));
    // One left by a session that was stopped is replaced.
    let _ = std::fs::remove_file(&copy);
    let read = || -> Result<Vec<String>, StoreError> {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&copy)?
            .write_all(content)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(&copy, flags)?;
        connection.pragma_update(None, "trusted_schema", false)?;
        let mut statement = connection.prepare(
            "SELECT substr(sql, 1, 4000) FROM sqlite_schema WHERE sql IS NOT NULL \
             ORDER BY type DESC, name LIMIT 500",
        )?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let outline = read();
    let _ = std::fs::remove_file(&copy);
    outline
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_told_and_no_row_is() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("app.db");
        Connection::open(&file)
            .unwrap()
            .execute_batch(
                "CREATE TABLE clients (email TEXT, password TEXT);
                 INSERT INTO clients VALUES ('ana@example.com', 'hunter2');",
            )
            .unwrap();
        let content = std::fs::read(&file).unwrap();
        assert!(is_database(&content));
        let outline = database_outline(folder.path(), &content).unwrap();
        assert_eq!(
            outline,
            ["CREATE TABLE clients (email TEXT, password TEXT)"]
        );
        assert!(database_outline(folder.path(), b"SQLite format 3\0broken").is_err());
        let left = std::fs::read_dir(folder.path()).unwrap().count();
        assert_eq!(left, 1, "the copy is removed");
    }
}
