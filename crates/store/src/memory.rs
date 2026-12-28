//! The memory of one project.
//!
//! What was seen is added, never rewritten away: an entry that disappears is
//! marked, and each reading keeps its own list of auto-start settings. An entry
//! that could not be looked at keeps the last content that was seen.

use crate::{StoreError, checks, decisions, facts, notes, talks};
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
    backup::Progress, params,
};
use rustcry_core::{
    gaps::Gaps,
    history::{Changes, Elsewhere},
    inventory::{Entry, EntryKind, Status},
    origin::Origin,
    path::RelPath,
    report::{AutoRun, OpenReport},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::ErrorKind,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// How long to wait for another session that is writing.
const WAIT: Duration = Duration::from_secs(20);

/// Each step brings a database one format forward. Steps are never edited after
/// a release, only added: an older memory is brought forward without losing it.
const REGISTRY_STEPS: &[Step] = &[
    Step::sql(
        "CREATE TABLE project (
    root BLOB PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
) WITHOUT ROWID;",
    ),
    // That a memory was deleted, without saying of which folder.
    Step::sql("CREATE TABLE forgotten (id TEXT NOT NULL, at INTEGER NOT NULL);"),
    // Which folder of the disk each one was, to tell when it was moved.
    Step::sql(
        "ALTER TABLE project ADD COLUMN dev INTEGER;
         ALTER TABLE project ADD COLUMN ino INTEGER;",
    ),
    // Where a memory was before its folder moved.
    Step::sql(
        "CREATE TABLE moved (id TEXT NOT NULL, at_ms INTEGER NOT NULL, from_path BLOB NOT NULL);",
    ),
];

/// The registry is never copied: it names folders, and a copy would still name
/// one after it is forgotten.
const REGISTRY_COPIES_FROM: i64 = i64::MAX;
/// Oldest format of a project whose copy is worth keeping when it changes.
/// Formats before it held text that was not filtered for credentials, which a
/// copy would keep.
const PROJECT_COPIES_FROM: i64 = 3;

/// Held, shared, by every session that has the project open.
const IN_USE: &str = "in-use.lock";

const PROJECT_STEPS: &[Step] = &[
    Step::sql(
        "CREATE TABLE reading (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    engine TEXT NOT NULL,
    packs TEXT NOT NULL,
    entries INTEGER NOT NULL,
    complete INTEGER NOT NULL
);
CREATE TABLE entry (
    path BLOB PRIMARY KEY,
    kind TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT,
    link_target BLOB,
    status TEXT NOT NULL,
    language TEXT,
    zone TEXT,
    origin TEXT NOT NULL,
    first_reading INTEGER NOT NULL,
    last_reading INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE autorun (
    rule TEXT NOT NULL,
    path BLOB NOT NULL,
    command TEXT,
    unparsed INTEGER NOT NULL
);",
    ),
    Step::sql(checks::FIRST),
    Step {
        sql: checks::HISTORY,
        then: Some(checks::filter_old_text),
    },
    Step::sql(READING_ORDER),
    Step::sql(checks::STANDING),
    Step::sql(checks::ANCHORS),
    Step::sql(notes::RECORDS),
    Step::sql(facts::FACTS),
    Step::sql(decisions::DECISIONS),
    Step::sql(talks::TALKS),
    Step::sql(crate::seen::SEEN),
    Step::sql(crate::opinions::OPINIONS),
    Step::sql(checks::ALL_READ),
    Step::sql(crate::opinions::PROOFS),
];

/// Readings take their place in line before the folder is listed. Those from
/// before have none.
const READING_ORDER: &str = "
ALTER TABLE reading ADD COLUMN ticket INTEGER;
CREATE TABLE sequence (last INTEGER NOT NULL);
INSERT INTO sequence VALUES (0);";

/// What SQL cannot do.
type Then = fn(&Transaction<'_>) -> Result<(), StoreError>;

/// One change of format.
pub(crate) struct Step {
    pub sql: &'static str,
    /// What SQL cannot do, in the same transaction.
    pub then: Option<Then>,
}

impl Step {
    const fn sql(sql: &'static str) -> Self {
        Self { sql, then: None }
    }
}

/// Identity of a project.
#[derive(Clone, Debug)]
pub struct Project {
    /// Stable identifier.
    pub id: String,
    /// When the folder was first opened, in seconds since 1970.
    pub created_at: i64,
}

/// The open memory of one project.
#[derive(Debug)]
pub struct Memory {
    pub(crate) connection: Connection,
    /// Format of the project's database, as this engine left it.
    format: i64,
    /// Which project this is.
    pub project: Project,
    /// Keeps the memory from being deleted while it is open.
    _in_use: File,
}

/// What is remembered of a folder.
#[derive(Clone, Debug)]
pub struct Kept {
    /// Identifier of the project.
    pub id: String,
    /// Times the folder was read.
    pub readings: u64,
    /// Times a tool ran on it.
    pub runs: u64,
    /// Goals, notes and other records a person kept.
    pub records: u64,
    /// Conversations with the AI.
    pub conversations: u64,
    /// False when the memory could not be read, and the counts say nothing.
    pub readable: bool,
}

/// A memory moved, or that would be, to the folder it is now.
#[derive(Clone, Debug)]
pub struct Move {
    /// What the moved memory holds.
    pub kept: Kept,
    /// Readings of the new folder that are replaced by the moved memory.
    pub replaced_readings: u64,
}

/// The place of a reading among those of a project. Take it before listing.
#[derive(Clone, Copy, Debug)]
pub struct Ticket(i64);

/// What is being remembered.
pub struct Reading<'a> {
    /// Taken before the folder was listed.
    pub ticket: Ticket,
    /// Version of the engine that read the folder.
    pub engine: &'a str,
    /// Packs in use, as `name@version`.
    pub packs: &'a [String],
    /// Fingerprint of the rules in use.
    pub rules: &'a str,
    /// Every entry seen.
    pub entries: &'a [Entry],
    /// The summary of the same reading.
    pub report: &'a OpenReport,
}

/// An entry as it was remembered.
struct Known {
    kind: String,
    size: i64,
    sha256: Option<String>,
    link_target: Option<Vec<u8>>,
    first_reading: i64,
}

type AutoRunKey = (String, Vec<u8>, Option<String>, bool);

fn millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn connect(file: &Path, steps: &[Step], copies_from: i64) -> Result<Connection, StoreError> {
    // Created here so that it is private from the first byte. The files SQLite
    // keeps beside it take the same permissions.
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(file)?;
    close_to_others(file, 0o600)?;
    let started = Instant::now();
    loop {
        match prepare(file, steps, copies_from) {
            // Sessions starting together can collide before the wait applies.
            Err(StoreError::Database(rusqlite::Error::SqliteFailure(e, _)))
                if matches!(e.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                    && started.elapsed() < WAIT =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

/// Keeps a copy of the database as it is, in `<name>.before`, before its format
/// changes. It only takes the place of an older copy once it is whole and on
/// disk. Without it the format is not changed.
fn keep_copy(connection: &Connection, file: &Path, format: i64) -> Result<(), StoreError> {
    let beside = |end: &str| {
        let mut name = file.as_os_str().to_owned();
        name.push(end);
        PathBuf::from(name)
    };
    let partial = beside(&format!(".{}.partial", uuid::Uuid::new_v4().simple()));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&partial)?;
    let copied = connection
        .backup(rusqlite::MAIN_DB, &partial, None::<fn(Progress)>)
        .and_then(|()| {
            Connection::open(&partial)?.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        });
    match copied {
        Ok(found) if found == format => {
            File::open(&partial)?.sync_all()?;
            fs::rename(&partial, beside(".before"))?;
            if let Some(folder) = file.parent() {
                File::open(folder)?.sync_all()?;
            }
            Ok(())
        }
        // Another session changed the format meanwhile, and kept its own copy.
        Ok(_) => Ok(fs::remove_file(&partial)?),
        Err(error) => {
            let _ = fs::remove_file(&partial);
            Err(error.into())
        }
    }
}

fn prepare(file: &Path, steps: &[Step], copies_from: i64) -> Result<Connection, StoreError> {
    let mut connection = Connection::open(file)?;
    connection.busy_timeout(WAIT)?;
    let supported = i64::try_from(steps.len()).unwrap_or(i64::MAX);
    let version = |c: &Connection| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    let found = version(&connection)?;
    // Refused before anything about the file is changed.
    if found > supported {
        return Err(StoreError::TooNew { found, supported });
    }
    connection.pragma_update(None, "journal_mode", "wal")?;
    // Deleted content is overwritten rather than left in free pages.
    connection.pragma_update(None, "secure_delete", true)?;
    if found < supported {
        if found >= copies_from {
            keep_copy(&connection, file, found)?;
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Another session may have moved it while this one waited.
        let found = version(&transaction)?;
        if found > supported {
            return Err(StoreError::TooNew { found, supported });
        }
        for step in steps.iter().skip(usize::try_from(found).unwrap_or(0)) {
            transaction.execute_batch(step.sql)?;
            if let Some(then) = step.then {
                then(&transaction)?;
            }
        }
        transaction.pragma_update(None, "user_version", supported)?;
        transaction.commit()?;
        if found > 0 {
            // So that replaced content does not linger in the journal. Best
            // effort: another session may still be reading it.
            let _: Result<i64, _> =
                connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0));
        }
    }
    Ok(connection)
}

/// Creates a folder that only its owner can read.
fn private_dir(path: &Path) -> std::io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// What was made before, or copied from elsewhere, may be readable by others.
fn close_to_others(path: &Path, mode: u32) -> std::io::Result<()> {
    if std::fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

fn registry(data_dir: &Path) -> Result<Connection, StoreError> {
    connect(
        &data_dir.join("registry.db"),
        REGISTRY_STEPS,
        REGISTRY_COPIES_FROM,
    )
}

fn identifier(registry: &Connection, root: &[u8]) -> Result<Option<String>, StoreError> {
    Ok(registry
        .query_row("SELECT id FROM project WHERE root = ?1", [root], |r| {
            r.get(0)
        })
        .optional()?)
}

fn lock_file(folder: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(folder.join(IN_USE))
}

/// Counts what a project holds, without changing it. A memory that cannot be
/// read is an error, never an empty one.
fn counted(data_dir: &Path, id: &str) -> Result<Kept, StoreError> {
    let mut kept = Kept {
        id: id.to_owned(),
        readings: 0,
        runs: 0,
        records: 0,
        conversations: 0,
        readable: true,
    };
    let database = data_dir.join("projects").join(id).join("project.db");
    if !database.try_exists()? {
        return Ok(kept);
    }
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    for (table, total) in [
        ("reading", &mut kept.readings),
        ("run", &mut kept.runs),
        ("record", &mut kept.records),
        ("talk", &mut kept.conversations),
    ] {
        // An older format does not have every table.
        let there: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |r| r.get(0),
        )?;
        if there {
            let found: i64 =
                connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            *total = u64::try_from(found).unwrap_or(0);
        }
    }
    Ok(kept)
}

/// The same for a memory that is going to be deleted, which may be damaged.
fn counted_to_delete(data_dir: &Path, id: &str) -> Kept {
    counted(data_dir, id).unwrap_or_else(|_| Kept {
        id: id.to_owned(),
        readings: 0,
        runs: 0,
        records: 0,
        conversations: 0,
        readable: false,
    })
}

fn folder_of_the_disk(root: &Path) -> Option<(i64, i64)> {
    let found = fs::metadata(root).ok()?;
    // Only compared for equality, so the sign does not matter.
    Some((found.dev().cast_signed(), found.ino().cast_signed()))
}

/// How many files the last reading of a project held, and how many of them are
/// among `entries`. What cannot be read counts as nothing.
fn shared_files(data_dir: &Path, id: &str, entries: &[Entry]) -> (u64, u64) {
    let database = data_dir.join("projects").join(id).join("project.db");
    let count = || -> rusqlite::Result<(u64, u64)> {
        let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut statement = connection.prepare(
            "SELECT path, sha256 FROM entry WHERE gone_reading IS NULL AND sha256 IS NOT NULL",
        )?;
        let mut rows = statement.query([])?;
        let (mut files, mut same) = (0_u64, 0_u64);
        while let Some(row) = rows.next()? {
            let path = RelPath::from_bytes(row.get::<_, Vec<u8>>(0)?);
            let sha: String = row.get(1)?;
            files += 1;
            let here = entries
                .binary_search_by(|e| e.path.cmp(&path))
                .ok()
                .and_then(|at| entries.get(at));
            if here.is_some_and(|e| e.sha256.as_deref() == Some(sha.as_str())) {
                same += 1;
            }
        }
        Ok((files, same))
    };
    count().unwrap_or((0, 0))
}

impl Memory {
    /// Opens the memory of the folder at `root`, creating it the first time.
    /// `root` must be a resolved path: it is what identifies the project.
    pub fn open(data_dir: &Path, root: &Path) -> Result<Self, StoreError> {
        private_dir(data_dir)?;
        let registry = registry(data_dir)?;
        let key = root.as_os_str().as_bytes();
        let (project, folder, in_use) = loop {
            registry.execute(
                "INSERT OR IGNORE INTO project (root, id, created_at) VALUES (?1, ?2, ?3)",
                params![key, uuid::Uuid::new_v4().to_string(), millis() / 1000],
            )?;
            let project = registry.query_row(
                "SELECT id, created_at FROM project WHERE root = ?1",
                [key],
                |r| {
                    Ok(Project {
                        id: r.get(0)?,
                        created_at: r.get(1)?,
                    })
                },
            )?;
            let folder = data_dir.join("projects").join(&project.id);
            private_dir(&folder)?;
            close_to_others(&folder, 0o700)?;
            let in_use = lock_file(&folder)?;
            in_use.lock_shared()?;
            // It may have been deleted while this one waited.
            if identifier(&registry, key)?.as_deref() == Some(project.id.as_str()) {
                break (project, folder, in_use);
            }
        };
        if let Some((dev, ino)) = folder_of_the_disk(root) {
            registry.execute(
                "UPDATE project SET dev = ?2, ino = ?3 WHERE root = ?1",
                params![key, dev, ino],
            )?;
        }
        let connection = connect(
            &folder.join("project.db"),
            PROJECT_STEPS,
            PROJECT_COPIES_FROM,
        )?;
        // What this engine writes, not what the file says by now: another may
        // have moved it on since it was opened.
        let format = i64::try_from(PROJECT_STEPS.len()).unwrap_or(i64::MAX);
        Ok(Self {
            connection,
            format,
            project,
            _in_use: in_use,
        })
    }

    /// Remembered folders, gone from where they were, that the folder at `root`
    /// with these `entries` seems to be. It only tells: nothing is joined.
    pub fn moved_from(
        data_dir: &Path,
        root: &Path,
        entries: &[Entry],
    ) -> Result<Vec<Elsewhere>, StoreError> {
        let registry = registry(data_dir)?;
        let here = folder_of_the_disk(root);
        let mut statement =
            registry.prepare("SELECT root, id, dev, ino FROM project WHERE root <> ?1")?;
        let rows = statement.query_map([root.as_os_str().as_bytes()], |r| {
            let place: Option<i64> = r.get(2)?;
            let number: Option<i64> = r.get(3)?;
            Ok((
                PathBuf::from(OsString::from_vec(r.get(0)?)),
                r.get::<_, String>(1)?,
                place.zip(number),
            ))
        })?;
        let mut found = Vec::new();
        for row in rows {
            let (old, id, was) = row?;
            // Still there: this is a copy, or another folder.
            if old.symlink_metadata().is_ok() {
                continue;
            }
            let (files, same_files) = shared_files(data_dir, &id, entries);
            // A number of the disk can be given out again, so it needs a file in
            // common; without it, most files have to be.
            let same_folder = here.is_some() && was == here && same_files > 0;
            let mostly = files > 0 && same_files.saturating_mul(2) >= files;
            if same_folder || mostly {
                found.push(Elsewhere {
                    root: old.to_string_lossy().into_owned(),
                    // Only reached when the memory could be read just above.
                    readings: counted(data_dir, &id)?.readings,
                    same_folder,
                    same_files,
                });
            }
        }
        found.sort_by_key(|a| std::cmp::Reverse((a.same_folder, a.same_files)));
        found.truncate(3);
        Ok(found)
    }

    /// Gives the memory of the folder that was at `from` to the folder at `to`,
    /// only when `confirmed`; otherwise it says what would happen. Refused while
    /// `from` still exists, and when `to` has work of its own, which joining
    /// would lose. Readings of `to` are replaced: reading it again gives them.
    pub fn move_to(
        data_dir: &Path,
        from: &Path,
        to: &Path,
        confirmed: bool,
    ) -> Result<Option<Move>, StoreError> {
        if !data_dir.join("registry.db").is_file() {
            return Ok(None);
        }
        let mut registry = registry(data_dir)?;
        let transaction = registry.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (from_key, to_key) = (from.as_os_str().as_bytes(), to.as_os_str().as_bytes());
        let Some(id) = identifier(&transaction, from_key)? else {
            return Ok(None);
        };
        // Only "not there" says it is gone: a folder that cannot be looked at
        // may well be.
        match from.symlink_metadata() {
            Ok(_) => return Err(StoreError::StillThere),
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(error) => return Err(error.into()),
        }
        let new = identifier(&transaction, to_key)?;
        // Unreadable is not empty: nothing is replaced that cannot be checked.
        let replaced = new.map(|id| counted(data_dir, &id)).transpose()?;
        if replaced
            .as_ref()
            .is_some_and(|n| n.runs > 0 || n.records > 0 || n.conversations > 0)
        {
            return Err(StoreError::HasOwnWork);
        }
        let moving = Move {
            kept: counted(data_dir, &id)?,
            replaced_readings: replaced.as_ref().map_or(0, |n| n.readings),
        };
        if !confirmed {
            return Ok(Some(moving));
        }
        // Held until the end: no session works on either while they change.
        let mut held = Vec::new();
        for id in [Some(&id), replaced.as_ref().map(|n| &n.id)]
            .into_iter()
            .flatten()
        {
            let folder = data_dir.join("projects").join(id);
            private_dir(&folder)?;
            let lock = lock_file(&folder)?;
            match lock.try_lock() {
                Ok(()) => held.push(lock),
                Err(TryLockError::WouldBlock) => return Err(StoreError::InUse),
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        // Counted again: a session may have saved work before it was held.
        if let Some(replaced) = &replaced {
            let now = counted(data_dir, &replaced.id)?;
            if now.runs > 0 || now.records > 0 || now.conversations > 0 {
                return Err(StoreError::HasOwnWork);
            }
        }
        // Everything that says which memory is whose changes in one
        // transaction: stopped at any point, it is as before or as after.
        transaction.execute("DELETE FROM project WHERE root = ?1", [to_key])?;
        // Nothing keeps saying where the memory being replaced used to be.
        if let Some(replaced) = &replaced {
            transaction.execute("DELETE FROM moved WHERE id = ?1", [&replaced.id])?;
        }
        transaction.execute(
            "INSERT INTO moved (id, at_ms, from_path) VALUES (?1, ?2, ?3)",
            params![id, millis(), from_key],
        )?;
        let (dev, ino) = folder_of_the_disk(to).unzip();
        transaction.execute(
            "UPDATE project SET root = ?2, dev = ?3, ino = ?4 WHERE root = ?1",
            params![from_key, to_key, dev, ino],
        )?;
        transaction.commit()?;
        // Only now, when nothing points to it. Left behind if this is stopped:
        // it holds no work of a person, and nothing reads it.
        if let Some(replaced) = &replaced {
            let _ = fs::remove_dir_all(data_dir.join("projects").join(&replaced.id));
        }
        Ok(Some(moving))
    }

    /// What is remembered of the folder at `root`, or nothing. It creates
    /// nothing.
    pub fn kept(data_dir: &Path, root: &Path) -> Result<Option<Kept>, StoreError> {
        if !data_dir.join("registry.db").is_file() {
            return Ok(None);
        }
        let registry = registry(data_dir)?;
        let Some(id) = identifier(&registry, root.as_os_str().as_bytes())? else {
            return Ok(None);
        };
        Ok(Some(counted_to_delete(data_dir, &id)))
    }

    /// Deletes all that is remembered of the folder at `root`: readings, runs,
    /// results and the copy kept from an older format. What is left says that a
    /// memory was deleted, not which. Refused while a session has it open. The
    /// files are removed; this is not an erasure of the disk.
    pub fn forget(data_dir: &Path, root: &Path) -> Result<Option<Kept>, StoreError> {
        if !data_dir.join("registry.db").is_file() {
            return Ok(None);
        }
        let mut registry = registry(data_dir)?;
        let key = root.as_os_str().as_bytes();
        // Held until the end, so that no session takes the old identifier.
        let transaction = registry.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(id) = identifier(&transaction, key)? else {
            return Ok(None);
        };
        let folder = data_dir.join("projects").join(&id);
        private_dir(&folder)?;
        let in_use = lock_file(&folder)?;
        match in_use.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(StoreError::InUse),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let kept = counted_to_delete(data_dir, &id);
        fs::remove_dir_all(&folder)?;
        transaction.execute("DELETE FROM moved WHERE id = ?1", [&kept.id])?;
        transaction.execute("DELETE FROM project WHERE root = ?1", [key])?;
        transaction.execute(
            "INSERT INTO forgotten (id, at) VALUES (?1, ?2)",
            params![kept.id, millis() / 1000],
        )?;
        transaction.commit()?;
        // So that the path does not linger in the journal. Best effort.
        let _: Result<i64, _> =
            registry.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0));
        Ok(Some(kept))
    }

    /// Begins a write. A newer engine may have moved the database since it was
    /// opened, and then nothing more is written to it.
    pub(crate) fn writing(&mut self) -> Result<Transaction<'_>, StoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found: i64 = transaction.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found != self.format {
            return Err(StoreError::TooNew {
                found,
                supported: self.format,
            });
        }
        Ok(transaction)
    }

    /// Takes a place in line for a reading.
    pub fn begin_reading(&mut self) -> Result<Ticket, StoreError> {
        let transaction = self.writing()?;
        transaction.execute("UPDATE sequence SET last = last + 1", [])?;
        let ticket = transaction.query_row("SELECT last FROM sequence", [], |r| r.get(0))?;
        transaction.commit()?;
        Ok(Ticket(ticket))
    }

    /// What differs now from the latest reading. Nothing is written: asking
    /// does not move the point later readings are compared with.
    pub fn compare(
        &mut self,
        entries: &[Entry],
        report: &OpenReport,
    ) -> Result<Changes, StoreError> {
        let transaction = self.writing()?;
        let mut changes = Changes::default();
        let mut known = load_entries(&transaction)?;
        let number: i64 =
            transaction.query_row("SELECT coalesce(max(id), 0) + 1 FROM reading", [], |r| {
                r.get(0)
            })?;
        changes.first_time = number == 1;
        store_entries(&transaction, entries, number, &mut known, &mut changes)?;
        mark_missing(&transaction, entries, report, number, known, &mut changes)?;
        // Dropped, not committed.
        drop(transaction);
        Ok(changes)
    }

    /// Stores a reading and says how it differs from the previous one. Either
    /// all of it is stored or nothing is.
    pub fn record(&mut self, reading: &Reading<'_>) -> Result<Changes, StoreError> {
        let transaction = self.writing()?;
        // A folder listed after this one began is already remembered.
        let superseded: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM reading WHERE ticket > ?1)",
            [reading.ticket.0],
            |r| r.get(0),
        )?;
        if superseded {
            return Ok(Changes {
                superseded: true,
                ..Changes::default()
            });
        }
        let previous: Option<(i64, Option<String>)> = transaction
            .query_row(
                "SELECT id, rules FROM reading ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let number = previous.as_ref().map_or(0, |p| p.0) + 1;
        transaction.execute(
            "INSERT INTO reading (id, at, engine, packs, rules, entries, complete, ticket)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                number,
                millis() / 1000,
                reading.engine,
                reading.packs.join(","),
                reading.rules,
                i64::try_from(reading.entries.len()).unwrap_or(i64::MAX),
                reading.report.limits.is_empty(),
                reading.ticket.0,
            ],
        )?;

        let mut changes = Changes {
            first_time: previous.is_none(),
            // Readings from before rules were recorded say nothing about them.
            rules_changed: previous
                .as_ref()
                .is_some_and(|p| p.1.as_deref().is_some_and(|rules| rules != reading.rules)),
            ..Changes::default()
        };
        let mut known = load_entries(&transaction)?;
        store_entries(
            &transaction,
            reading.entries,
            number,
            &mut known,
            &mut changes,
        )?;
        mark_missing(
            &transaction,
            reading.entries,
            reading.report,
            number,
            known,
            &mut changes,
        )?;
        store_autorun(&transaction, number, &reading.report.autorun, &mut changes)?;
        if !changes.first_time {
            let mut keep = transaction.prepare(
                "INSERT OR REPLACE INTO change (reading, path, what) VALUES (?1, ?2, ?3)",
            )?;
            for (what, paths) in [
                ("added", &changes.added),
                ("changed", &changes.changed),
                ("removed", &changes.removed),
            ] {
                for path in paths {
                    keep.execute(params![number, path.as_bytes(), what])?;
                }
            }
        }
        if changes.first_time {
            changes = Changes {
                first_time: true,
                ..Changes::default()
            };
        }
        transaction.commit()?;
        Ok(changes)
    }
}

fn load_entries(transaction: &Transaction<'_>) -> Result<BTreeMap<Vec<u8>, Known>, StoreError> {
    let mut statement = transaction.prepare(
        "SELECT path, kind, size, sha256, link_target, first_reading FROM entry
         WHERE gone_reading IS NULL",
    )?;
    let rows = statement.query_map([], |r| {
        let known = Known {
            kind: r.get(1)?,
            size: r.get(2)?,
            sha256: r.get(3)?,
            link_target: r.get(4)?,
            first_reading: r.get(5)?,
        };
        Ok((r.get::<_, Vec<u8>>(0)?, known))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Writes the entries seen, taking each one out of `known`.
fn store_entries(
    transaction: &Transaction<'_>,
    entries: &[Entry],
    number: i64,
    known: &mut BTreeMap<Vec<u8>, Known>,
    changes: &mut Changes,
) -> Result<(), StoreError> {
    let mut write = transaction.prepare(
        "INSERT OR REPLACE INTO entry
         (path, kind, size, sha256, link_target, status, language, zone, origin, first_reading, last_reading)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    let mut unread = transaction.prepare("UPDATE entry SET status = ?2 WHERE path = ?1")?;
    // Everything here was observed by the engine itself.
    let origin = Origin::Code.as_str();
    for entry in entries {
        let size = i64::try_from(entry.size).unwrap_or(i64::MAX);
        // Where a link points can hold a password, and memory only needs to
        // know whether it changed: a fingerprint does that.
        let target = entry
            .link_target
            .as_ref()
            .map(|t| Sha256::digest(t.as_bytes()).to_vec());
        let before = known.remove(entry.path.as_bytes());
        match &before {
            None => changes.added.push(entry.path.clone()),
            // Keep what was last seen: failing to read proves no change.
            Some(_) if entry.status == Status::Unreadable => {
                unread.execute(params![entry.path.as_bytes(), entry.status.as_str()])?;
                changes.not_seen += 1;
                continue;
            }
            Some(old) => {
                let differs = old.kind != entry.kind.as_str()
                    || old.link_target != target
                    || match (entry.kind, &old.sha256, &entry.sha256) {
                        (EntryKind::File, Some(a), Some(b)) => a != b,
                        (EntryKind::File, _, _) => old.size != size,
                        _ => false,
                    };
                if differs {
                    changes.changed.push(entry.path.clone());
                } else if entry.kind == EntryKind::File
                    && (entry.sha256.is_none() || old.sha256.is_none())
                {
                    // The same size says nothing about the content.
                    changes.not_compared += 1;
                }
            }
        }
        // A file only listed this time keeps the fingerprint of when it was
        // last read, so that a later change of the same size is still seen.
        let remembered = before
            .as_ref()
            .filter(|old| entry.kind == EntryKind::File && old.size == size)
            .and_then(|old| old.sha256.clone());
        write.execute(params![
            entry.path.as_bytes(),
            entry.kind.as_str(),
            size,
            entry.sha256.clone().or(remembered),
            target,
            entry.status.as_str(),
            entry.language,
            entry.zone,
            origin,
            before.map_or(number, |old| old.first_reading),
            number,
        ])?;
    }
    Ok(())
}

/// Marks entries that are gone. An entry that could not be looked for is left
/// as it was: not seeing it proves nothing.
fn mark_missing(
    transaction: &Transaction<'_>,
    entries: &[Entry],
    report: &OpenReport,
    number: i64,
    missing: BTreeMap<Vec<u8>, Known>,
    changes: &mut Changes,
) -> Result<(), StoreError> {
    let gaps = Gaps::new(entries, &report.limits);
    let mut statement =
        transaction.prepare("UPDATE entry SET gone_reading = ?2 WHERE path = ?1")?;
    for path in missing.into_keys() {
        if gaps.could_hide(&path) {
            changes.not_seen += 1;
        } else {
            statement.execute(params![path, number])?;
            changes.removed.push(RelPath::from_bytes(path));
        }
    }
    Ok(())
}

fn store_autorun(
    transaction: &Transaction<'_>,
    number: i64,
    items: &[AutoRun],
    changes: &mut Changes,
) -> Result<(), StoreError> {
    let mut before: BTreeSet<AutoRunKey> = {
        let mut statement = transaction
            .prepare("SELECT rule, path, command, unparsed FROM autorun WHERE reading = ?1")?;
        let rows = statement.query_map([number - 1], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        rows.collect::<Result<_, _>>()?
    };
    let changed: BTreeSet<&RelPath> = changes.changed.iter().collect();
    let mut statement = transaction.prepare(
        "INSERT INTO autorun (reading, rule, path, command, unparsed) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut current = BTreeSet::new();
    for item in items {
        statement.execute(params![
            number,
            item.rule,
            item.path.as_bytes(),
            item.command,
            item.unparsed
        ])?;
        let key = (
            item.rule.clone(),
            item.path.as_bytes().to_vec(),
            item.command.clone(),
            item.unparsed,
        );
        if before.remove(&key) || current.contains(&key) {
            if changed.contains(&item.path) {
                changes.changed_autorun.push(item.clone());
            }
        } else {
            changes.new_autorun.push(item.clone());
        }
        current.insert(key);
    }
    changes.removed_autorun = before.len() as u64;
    Ok(())
}
