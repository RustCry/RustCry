//! What a person keeps: goals, notes and what is left to do.
//!
//! Records are only added. Closing one is another record of its own, and
//! changing what a record says means writing a new one.

use crate::{Memory, StoreError};
use rusqlite::{OptionalExtension, Transaction, params};
use rustcry_core::{
    history::Changes,
    path::RelPath,
    record::{Channel, Kind},
    text::redact_prose,
};
use std::collections::BTreeMap;

/// Records, what they are about and what changed at each reading.
pub(crate) const RECORDS: &str = "
CREATE TABLE record (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    channel TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    reading INTEGER
);
CREATE TABLE about (
    record INTEGER NOT NULL,
    path BLOB NOT NULL,
    basis TEXT NOT NULL,
    PRIMARY KEY (record, path)
) WITHOUT ROWID;
CREATE TABLE closed (
    record INTEGER PRIMARY KEY,
    at_ms INTEGER NOT NULL,
    channel TEXT NOT NULL
);
CREATE TABLE change (
    reading INTEGER NOT NULL,
    path BLOB NOT NULL,
    what TEXT NOT NULL,
    PRIMARY KEY (reading, path)
) WITHOUT ROWID;";

/// One thing a person kept.
#[derive(Clone, Debug)]
pub struct Record {
    /// Short name, to close it.
    pub id: String,
    /// What it is.
    pub kind: Kind,
    /// What it says, with credentials filtered out.
    pub text: String,
    /// How it reached the engine. Not who wrote it.
    pub channel: Channel,
    /// When, in milliseconds since 1970.
    pub at_ms: i64,
    /// The latest reading of the folder when it was written.
    pub reading: Option<i64>,
    /// What it is about, with what each was like then.
    pub about: Vec<(RelPath, String)>,
    /// When it was closed.
    pub closed_ms: Option<i64>,
}

/// Paths that differ between two readings of a folder.
#[derive(Clone, Debug, Default)]
pub struct Differences {
    /// Not there before.
    pub added: Vec<RelPath>,
    /// Different now.
    pub changed: Vec<RelPath>,
    /// Gone.
    pub removed: Vec<RelPath>,
}

impl Memory {
    /// Keeps a record, tied to the latest reading. Returns its short name.
    pub fn add_record(
        &mut self,
        kind: Kind,
        text: &str,
        channel: Channel,
        at_ms: i64,
        about: &[(RelPath, String)],
    ) -> Result<String, StoreError> {
        let transaction = self.writing()?;
        let name = insert(&transaction, kind, text, channel, at_ms, about)?;
        transaction.commit()?;
        Ok(name)
    }

    /// Closes an open record. False when there is none of that name.
    pub fn close_record(
        &mut self,
        name: &str,
        channel: Channel,
        at_ms: i64,
    ) -> Result<bool, StoreError> {
        let transaction = self.writing()?;
        let closed = transaction.execute(
            "INSERT OR IGNORE INTO closed (record, at_ms, channel)
             SELECT id, ?2, ?3 FROM record WHERE name = ?1 AND kind != 'decision'",
            params![name, at_ms, channel.as_str()],
        )?;
        transaction.commit()?;
        Ok(closed > 0)
    }

    /// Every record, oldest first.
    pub fn records(&self) -> Result<Vec<Record>, StoreError> {
        let mut about: BTreeMap<i64, Vec<(RelPath, String)>> = BTreeMap::new();
        let mut statement = self
            .connection
            .prepare("SELECT record, path, basis FROM about ORDER BY record, path")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let path = RelPath::from_bytes(row.get::<_, Vec<u8>>(1)?);
            about
                .entry(row.get(0)?)
                .or_default()
                .push((path, row.get(2)?));
        }
        let mut statement = self.connection.prepare(
            "SELECT r.id, r.name, r.kind, r.text, r.channel, r.at_ms, r.reading, c.at_ms
             FROM record r LEFT JOIN closed c ON c.record = r.id
             ORDER BY r.id",
        )?;
        let rows = statement.query_map([], |r| {
            let kind: String = r.get(2)?;
            Ok((
                r.get::<_, i64>(0)?,
                Record {
                    id: r.get(1)?,
                    // A kind this version does not know is still shown.
                    kind: Kind::from_name(&kind).unwrap_or(Kind::Note),
                    text: r.get(3)?,
                    channel: Channel::from_name(&r.get::<_, String>(4)?),
                    at_ms: r.get(5)?,
                    reading: r.get(6)?,
                    about: Vec::new(),
                    closed_ms: r.get(7)?,
                },
            ))
        })?;
        let mut records = Vec::new();
        for row in rows {
            let (number, mut record) = row?;
            record.about = about.remove(&number).unwrap_or_default();
            records.push(record);
        }
        Ok(records)
    }

    /// The number of the latest reading, and when it was.
    pub fn latest_reading(&self) -> Result<Option<(i64, i64)>, StoreError> {
        Ok(self
            .connection
            .query_row(
                "SELECT id, at FROM reading ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// What differs from how the folder was at a reading: what each reading
    /// since then recorded, then what `now` differs from the latest one.
    pub fn differences_since(
        &self,
        reading: i64,
        now: &Changes,
    ) -> Result<Differences, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT path, what FROM change WHERE reading > ?1 ORDER BY reading, path")?;
        let mut rows = statement.query([reading])?;
        let mut state: BTreeMap<Vec<u8>, &str> = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let path: Vec<u8> = row.get(0)?;
            let what: String = row.get(1)?;
            follow(&mut state, path, &what);
        }
        for (what, paths) in [
            ("added", &now.added),
            ("changed", &now.changed),
            ("removed", &now.removed),
        ] {
            for path in paths {
                follow(&mut state, path.as_bytes().to_vec(), what);
            }
        }
        let mut differences = Differences::default();
        for (path, what) in state {
            let path = RelPath::from_bytes(path);
            match what {
                "added" => differences.added.push(path),
                "removed" => differences.removed.push(path),
                _ => differences.changed.push(path),
            }
        }
        Ok(differences)
    }
}

/// Writes a record inside a change of memory. Returns its short name.
pub(crate) fn insert(
    transaction: &Transaction<'_>,
    kind: Kind,
    text: &str,
    channel: Channel,
    at_ms: i64,
    about: &[(RelPath, String)],
) -> Result<String, StoreError> {
    let reading: Option<i64> =
        transaction.query_row("SELECT max(id) FROM reading", [], |r| r.get(0))?;
    let name: String = uuid::Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(8)
        .collect();
    transaction.execute(
        "INSERT INTO record (name, kind, text, channel, at_ms, reading)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            name,
            kind.as_str(),
            redact_prose(text),
            channel.as_str(),
            at_ms,
            reading,
        ],
    )?;
    let record = transaction.last_insert_rowid();
    for (path, basis) in about {
        transaction.execute(
            "INSERT OR IGNORE INTO about (record, path, basis) VALUES (?1, ?2, ?3)",
            params![record, path.as_bytes(), basis],
        )?;
    }
    Ok(name)
}

/// Adds one difference to what was known of a path.
fn follow(state: &mut BTreeMap<Vec<u8>, &str>, path: Vec<u8>, what: &str) {
    let next = match (state.get(&path).copied(), what) {
        // It came and went: nothing to tell.
        (Some("added"), "removed") => None,
        (Some("added"), _) | (None, "added") => Some("added"),
        (Some("removed"), "added") => Some("changed"),
        (_, "removed") => Some("removed"),
        _ => Some("changed"),
    };
    match next {
        Some(next) => state.insert(path, next),
        None => state.remove(&path),
    };
}
