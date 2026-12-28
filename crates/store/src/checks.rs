//! What tools reported, and when.
//!
//! Every run is kept with what it reported. A result stays listed until a run
//! that examined its place again drops it, and that is written down too, so
//! nothing is ever rewritten away.
//!
//! The clock is not trusted to order runs. Each run takes the next number when
//! it starts: the newest one is what a module says now. A run can only drop what
//! was recorded before its project was listed, so two runs that overlap never
//! undo each other.

use crate::{Memory, StoreError};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use rustcry_core::{
    finding::{Anchor, Finding, Observation, RunStatus, Severity, Suppression},
    origin::Origin,
    path::RelPath,
    record::Channel,
    text::redact,
};
use std::collections::BTreeMap;

/// The first format of tool results.
pub(crate) const FIRST: &str = "CREATE TABLE run (
    id INTEGER PRIMARY KEY,
    module TEXT NOT NULL,
    module_version INTEGER NOT NULL,
    image TEXT NOT NULL,
    input_digest TEXT NOT NULL,
    at INTEGER NOT NULL,
    ok INTEGER NOT NULL,
    error TEXT,
    left_out INTEGER NOT NULL
);
CREATE TABLE finding (
    module TEXT NOT NULL,
    rule TEXT NOT NULL,
    path BLOB NOT NULL,
    line INTEGER NOT NULL,
    title TEXT NOT NULL,
    severity TEXT NOT NULL,
    message TEXT,
    file_sha256 TEXT,
    detail TEXT NOT NULL,
    origin TEXT NOT NULL,
    first_run INTEGER NOT NULL,
    PRIMARY KEY (module, rule, path, line, detail)
) WITHOUT ROWID;
CREATE TABLE suppression (
    module TEXT NOT NULL,
    path BLOB NOT NULL,
    what TEXT NOT NULL
);";

/// Keeps history, and how far each run got. What the first format did not
/// record stays unknown: no past run or coverage is invented, and its error
/// texts, which may quote the project, are not carried over.
pub(crate) const HISTORY: &str = "
ALTER TABLE reading ADD COLUMN rules TEXT;
ALTER TABLE entry ADD COLUMN gone_reading INTEGER;
ALTER TABLE autorun ADD COLUMN reading INTEGER;
UPDATE autorun SET reading = (SELECT max(id) FROM reading);
CREATE INDEX autorun_by_reading ON autorun (reading);

ALTER TABLE run RENAME TO run_first;
ALTER TABLE suppression RENAME TO suppression_first;
CREATE TABLE run (
    id INTEGER PRIMARY KEY,
    module TEXT NOT NULL,
    module_version INTEGER,
    image TEXT,
    fingerprint TEXT NOT NULL,
    input_digest TEXT NOT NULL,
    started_ms INTEGER NOT NULL,
    duration_ms INTEGER,
    status TEXT NOT NULL,
    category TEXT,
    exit_code INTEGER,
    reason TEXT,
    files INTEGER,
    left_out INTEGER NOT NULL
);
CREATE INDEX run_by_module ON run (module, started_ms);
CREATE TABLE observation (
    run INTEGER NOT NULL,
    rule TEXT NOT NULL,
    path BLOB NOT NULL,
    line INTEGER NOT NULL,
    detail TEXT NOT NULL,
    title TEXT NOT NULL,
    severity TEXT NOT NULL,
    message TEXT,
    file_sha256 TEXT,
    origin TEXT NOT NULL,
    PRIMARY KEY (run, rule, path, line, detail)
) WITHOUT ROWID;
CREATE TABLE dropped (
    run INTEGER NOT NULL,
    rule TEXT NOT NULL,
    path BLOB NOT NULL,
    line INTEGER NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY (run, rule, path, line, detail)
) WITHOUT ROWID;
CREATE TABLE suppression (
    run INTEGER NOT NULL,
    path BLOB NOT NULL,
    what TEXT NOT NULL
);

INSERT INTO run
SELECT id, module, module_version, image, '', input_digest, at * 1000, NULL,
       CASE ok WHEN 1 THEN 'partial' ELSE 'failed' END,
       CASE ok WHEN 1 THEN NULL ELSE 'unknown' END,
       NULL,
       CASE ok WHEN 1 THEN 'recorded before coverage was tracked'
               ELSE 'it failed; the old message was not kept' END,
       NULL, left_out
FROM run_first;
-- When each result was first seen, and the run that saw it last.
INSERT OR IGNORE INTO observation
SELECT first_run, rule, path, line, detail, title, severity, message, file_sha256, origin FROM finding;
INSERT OR IGNORE INTO observation
SELECT last.id, rule, path, line, detail, title, severity, message, file_sha256, origin
FROM finding JOIN (SELECT module, max(id) AS id FROM run_first WHERE ok = 1 GROUP BY module) AS last
USING (module);
INSERT INTO suppression
SELECT last.id, path, what
FROM suppression_first
JOIN (SELECT module, max(id) AS id FROM run_first WHERE ok = 1 GROUP BY module) AS last
USING (module);
DROP TABLE finding;
DROP TABLE run_first;
DROP TABLE suppression_first;";

/// What stands now, kept beside the history so that answering does not replay
/// it. For each result: the sighting that is shown (that of the run that
/// started last), the latest record holding a sighting, and the latest run that
/// dropped it. It is listed while it was recorded after it was dropped. It only
/// repeats what the history says, and is built from it for older memory.
pub(crate) const STANDING: &str = "
CREATE TABLE standing (
    module TEXT NOT NULL,
    rule TEXT NOT NULL,
    path BLOB NOT NULL,
    line INTEGER NOT NULL,
    detail TEXT NOT NULL,
    seen_run INTEGER NOT NULL,
    seen_order INTEGER NOT NULL,
    recorded INTEGER NOT NULL,
    dropped INTEGER,
    PRIMARY KEY (module, rule, path, line, detail)
) WITHOUT ROWID;
CREATE INDEX suppression_by_run ON suppression (run);

INSERT INTO standing (module, rule, path, line, detail, seen_run, seen_order, recorded)
SELECT module, rule, path, line, detail, id, started_ms, recorded
FROM (
    SELECT r.module AS module, o.rule AS rule, o.path AS path, o.line AS line,
           o.detail AS detail, r.id AS id, r.started_ms AS started_ms,
           max(r.id) OVER (PARTITION BY r.module, o.rule, o.path, o.line, o.detail) AS recorded,
           row_number() OVER (
               PARTITION BY r.module, o.rule, o.path, o.line, o.detail
               ORDER BY r.started_ms DESC, r.id DESC
           ) AS place
    FROM observation o JOIN run r ON r.id = o.run
    WHERE r.status <> 'failed'
)
WHERE place = 1;

UPDATE standing SET dropped = gone.run
FROM (
    SELECT r.module AS module, d.rule AS rule, d.path AS path, d.line AS line,
           d.detail AS detail, max(d.run) AS run
    FROM dropped d JOIN run r ON r.id = d.run
    GROUP BY r.module, d.rule, d.path, d.line, d.detail
) AS gone
WHERE standing.module = gone.module AND standing.rule = gone.rule
  AND standing.path = gone.path AND standing.line = gone.line
  AND standing.detail = gone.detail;";

/// Results are told apart by an anchor instead of a line number, the line is
/// kept as data, and what a person decides about a result is written down. In
/// the key columns, a place below zero is an anchor; a line number otherwise,
/// which is what older records hold.
/// Runs kept before this was tracked count only when they were complete.
pub(crate) const ALL_READ: &str = "ALTER TABLE run ADD COLUMN all_read INTEGER NOT NULL DEFAULT 0;";

pub(crate) const ANCHORS: &str = "
ALTER TABLE observation RENAME COLUMN line TO place;
ALTER TABLE observation ADD COLUMN line INTEGER NOT NULL DEFAULT 0;
ALTER TABLE observation ADD COLUMN around TEXT;
UPDATE observation SET line = place;
ALTER TABLE dropped RENAME COLUMN line TO place;
ALTER TABLE standing RENAME COLUMN line TO place;
CREATE TABLE secret (key BLOB NOT NULL);
CREATE TABLE decision (
    id INTEGER PRIMARY KEY,
    channel TEXT NOT NULL,
    module TEXT NOT NULL,
    rule TEXT NOT NULL,
    path BLOB NOT NULL,
    place INTEGER NOT NULL,
    detail TEXT NOT NULL,
    basis TEXT NOT NULL,
    rejected INTEGER NOT NULL,
    reason TEXT,
    at_ms INTEGER NOT NULL
);
CREATE INDEX decision_by_module ON decision (module);";

/// Texts kept by the first format were not filtered for credentials.
pub(crate) fn filter_old_text(transaction: &Transaction<'_>) -> Result<(), StoreError> {
    type Row = (i64, String, Vec<u8>, i64, String, String, Option<String>);
    let rows: Vec<Row> = {
        let mut statement = transaction
            .prepare("SELECT run, rule, path, line, detail, title, message FROM observation")?;
        let rows = statement.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?;
        rows.collect::<Result<_, _>>()?
    };
    let mut update = transaction.prepare(
        "UPDATE OR REPLACE observation SET detail = ?6, title = ?7, message = ?8
         WHERE run = ?1 AND rule = ?2 AND path = ?3 AND line = ?4 AND detail = ?5",
    )?;
    for (run, rule, path, line, detail, title, message) in rows {
        let (new_detail, new_title) = (redact(&detail), redact(&title));
        let new_message = message.as_deref().map(redact);
        if new_detail != detail || new_title != title || new_message != message {
            update.execute(params![
                run,
                rule,
                path,
                line,
                detail,
                new_detail,
                new_title,
                new_message
            ])?;
        }
    }
    Ok(())
}

/// Rule, path, place and detail: what makes two reports the same one. The detail
/// tells apart results that share a place, such as two packages with the same
/// flaw in one file.
type Key = (String, Vec<u8>, i64, String);

/// What a person last said about a result.
#[derive(Clone, Debug)]
pub struct Decision {
    /// The tool's rule.
    pub rule: String,
    /// File concerned.
    pub path: RelPath,
    /// Its place in the file, as [`Observation::place`].
    pub place: i64,
    /// What tells it from others in that place.
    pub detail: String,
    /// What the decision was made about. It holds while this stays the same.
    pub basis: String,
    /// Rejected, or open again.
    pub rejected: bool,
    /// Why, in the person's words.
    pub reason: Option<String>,
    /// When, in milliseconds since 1970.
    pub at_ms: i64,
    /// How it reached the engine. Not who wrote it.
    pub channel: Channel,
}

/// The words that tell a result from others in the same place. Those of an AI
/// change each time it says the same thing, so they tell nothing: one kind of
/// flaw on one line is one suspicion.
pub fn detail(finding: &Finding) -> &str {
    if finding.module == "ai" {
        return "";
    }
    finding.message.as_deref().unwrap_or(&finding.title)
}

/// One execution of a module.
#[derive(Clone, Debug)]
pub struct Check {
    /// Module name.
    pub module: String,
    /// Version of the module file that ran, so that a result can be traced.
    pub module_version: Option<u32>,
    /// Image that ran.
    pub image: Option<String>,
    /// Fingerprint of the module, its rules and its data.
    pub fingerprint: String,
    /// Fingerprint of the files as the tool saw them.
    pub input_digest: String,
    /// When it started, in milliseconds since 1970.
    pub started_ms: i64,
    /// How long it took.
    pub duration_ms: Option<i64>,
    /// How it ended.
    pub status: RunStatus,
    /// Stable name of the failure.
    pub category: Option<String>,
    /// Exit code of the tool, when the failure has one.
    pub exit_code: Option<i32>,
    /// Why it does not cover everything, in words written by the engine.
    pub reason: Option<String>,
    /// Files the tool was given.
    pub files: Option<u64>,
    /// Files of the project the tool was not given.
    pub left_out: u64,
    /// The tool finished and was given every file of the project that could be
    /// read, as it was listed. Files that are never read, such as those of
    /// libraries, do not count.
    pub all_read: bool,
}

/// Something a module currently reports.
#[derive(Clone, Debug)]
pub struct Reported {
    /// The finding and the content of its file at the time.
    pub observation: Observation,
    /// Fingerprint of the module that reported it.
    pub fingerprint: String,
    /// Fingerprint of the files of the run that saw it last.
    pub input_digest: String,
    /// The latest run that produced a result reported it too.
    pub confirmed: bool,
}

/// How a run changed what a module reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindingChanges {
    /// Not listed before.
    pub new: u64,
    /// No longer listed. This does not prove it was fixed.
    pub gone: u64,
    /// Listed from before and not seen by this run: to be confirmed.
    pub kept: u64,
}

struct Stored {
    reported: Reported,
    /// The latest record that holds a sighting of it.
    recorded: i64,
}

/// What memory held at one moment. Only that can be dropped by a run that
/// looked at the project afterwards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark(i64);

/// A run that was announced and has not recorded its result.
#[derive(Clone, Copy, Debug)]
pub struct Started {
    /// Its place among the runs of its module: never repeated, never going back.
    order: i64,
    since: Mark,
}

const RUN_COLUMNS: &str = "module, fingerprint, input_digest, started_ms, duration_ms, status, \
                           category, exit_code, reason, files, left_out, module_version, image, all_read";

fn read_check(row: &Row<'_>) -> rusqlite::Result<Check> {
    let status: String = row.get(5)?;
    let count = |n: i64| u64::try_from(n).unwrap_or(0);
    Ok(Check {
        module: row.get(0)?,
        fingerprint: row.get(1)?,
        input_digest: row.get(2)?,
        started_ms: row.get(3)?,
        duration_ms: row.get(4)?,
        // An unknown state is never taken as complete.
        status: match status.as_str() {
            "complete" => RunStatus::Complete,
            "partial" => RunStatus::Partial,
            _ => RunStatus::Failed,
        },
        category: row.get(6)?,
        exit_code: row.get(7)?,
        reason: row.get(8)?,
        files: row.get::<_, Option<i64>>(9)?.map(count),
        left_out: count(row.get(10)?),
        module_version: row.get(11)?,
        image: row.get(12)?,
        all_read: row.get(13)?,
    })
}

fn latest_usable(connection: &Connection, module: &str) -> Result<Option<i64>, StoreError> {
    Ok(connection
        .query_row(
            "SELECT id FROM run WHERE module = ?1 AND status <> 'failed'
             ORDER BY started_ms DESC, id DESC LIMIT 1",
            [module],
            |r| r.get(0),
        )
        .optional()?)
}

/// A row of a result as both readings of memory select it.
fn read_stored(
    row: &Row<'_>,
    module: &str,
    latest: Option<i64>,
) -> rusqlite::Result<(Key, Stored)> {
    let key: Key = (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
    let line: u32 = row.get(11)?;
    let anchor = row.get::<_, Option<String>>(12)?.map(|around| Anchor {
        place: key.2,
        around,
    });
    let finding = Finding {
        module: module.to_owned(),
        rule: key.0.clone(),
        path: RelPath::from_bytes(key.1.clone()),
        line: (line > 0).then_some(line),
        title: row.get(4)?,
        // An unknown name is shown as the most severe, never hidden.
        severity: Severity::from_name(&row.get::<_, String>(5)?).unwrap_or(Severity::High),
        message: row.get(6)?,
    };
    let id: i64 = row.get(9)?;
    let reported = Reported {
        observation: Observation {
            finding,
            file_sha256: row.get(7)?,
            anchor,
        },
        fingerprint: row.get(8)?,
        input_digest: row.get(10)?,
        confirmed: Some(id) == latest,
    };
    Ok((
        key,
        Stored {
            reported,
            recorded: id,
        },
    ))
}

/// What a module currently reports: the last sighting of each result, unless a
/// later run dropped it. Its cost follows what there is, not how many runs there
/// were.
fn current(connection: &Connection, module: &str) -> Result<BTreeMap<Key, Stored>, StoreError> {
    let latest = latest_usable(connection, module)?;
    let mut statement = connection.prepare(
        "SELECT s.rule, s.path, s.place, s.detail, o.title, o.severity, o.message, o.file_sha256,
                r.fingerprint, r.id, r.input_digest, o.line, o.around, s.recorded
         FROM standing s
         JOIN run r ON r.id = s.seen_run
         JOIN observation o ON o.run = s.seen_run AND o.rule = s.rule AND o.path = s.path
              AND o.place = s.place AND o.detail = s.detail
         WHERE s.module = ?1 AND (s.dropped IS NULL OR s.recorded > s.dropped)",
    )?;
    let rows = statement.query_map([module], |r| {
        let (key, mut stored) = read_stored(r, module, latest)?;
        stored.recorded = r.get(13)?;
        Ok((key, stored))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The same as [`current`], worked out from the whole history. It is what the
/// kept state has to agree with.
fn replayed(connection: &Connection, module: &str) -> Result<BTreeMap<Key, Stored>, StoreError> {
    let latest = latest_usable(connection, module)?;
    let mut statement = connection.prepare(
        "SELECT o.rule, o.path, o.place, o.detail, o.title, o.severity, o.message, o.file_sha256,
                r.fingerprint, r.id, r.input_digest, o.line, o.around
         FROM observation o JOIN run r ON r.id = o.run
         WHERE r.module = ?1 AND r.status <> 'failed'
         ORDER BY r.started_ms, r.id",
    )?;
    let rows = statement.query_map([module], |r| read_stored(r, module, latest))?;
    // Later sightings come last and replace earlier ones.
    // One row at a time: collecting a map would first hold the whole history.
    let mut listed: BTreeMap<Key, Stored> = BTreeMap::new();
    for row in rows {
        let (key, mut stored) = row?;
        if let Some(earlier) = listed.get(&key) {
            stored.recorded = stored.recorded.max(earlier.recorded);
        }
        listed.insert(key, stored);
    }

    let mut statement = connection.prepare(
        "SELECT d.rule, d.path, d.place, d.detail, d.run
         FROM dropped d JOIN run r ON r.id = d.run WHERE r.module = ?1",
    )?;
    let rows = statement.query_map([module], |r| {
        Ok(((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?), r.get(4)?))
    })?;
    for row in rows {
        let (key, when): (Key, i64) = row?;
        // A sighting recorded after it was dropped brings it back.
        if listed.get(&key).is_some_and(|s| s.recorded < when) {
            listed.remove(&key);
        }
    }
    Ok(listed)
}

fn insert_run(connection: &Connection, check: &Check, order: i64) -> Result<i64, StoreError> {
    let count = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    connection.execute(
        &format!(
            "INSERT INTO run ({RUN_COLUMNS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)"
        ),
        params![
            check.module,
            check.fingerprint,
            check.input_digest,
            order,
            check.duration_ms,
            check.status.as_str(),
            check.category,
            check.exit_code,
            check.reason,
            check.files.map(count),
            count(check.left_out),
            check.module_version,
            check.image,
            check.all_read,
        ],
    )?;
    Ok(connection.last_insert_rowid())
}

/// The category of a run that was announced and has not recorded a result.
const INTERRUPTED: &str = "interrupted";

impl Memory {
    /// Runs `read` on one unchanging view of memory: what another session
    /// records meanwhile is seen whole by the next read, or not at all.
    pub fn at_one_moment<T, E: From<StoreError>>(
        &self,
        read: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        if !self.connection.is_autocommit() {
            return read();
        }
        // Dropping it ends the view; nothing is written.
        let _view = self
            .connection
            .unchecked_transaction()
            .map_err(StoreError::from)?;
        read()
    }

    /// What memory holds now. Take it before listing the project.
    pub fn mark(&self) -> Result<Mark, StoreError> {
        Ok(Mark(self.connection.query_row(
            "SELECT coalesce(max(id), 0) FROM run",
            [],
            |r| r.get(0),
        )?))
    }

    /// Announces a run before its tool starts, so that one that dies leaves a
    /// trace instead of the coverage of the run before. `since` is what memory
    /// held before the project was listed. `check.started_ms` is the clock's
    /// time, moved forward if needed so that order never goes back.
    pub fn start_run(&mut self, check: &Check, since: Mark) -> Result<Started, StoreError> {
        let transaction = self.writing()?;
        // Order only has to hold among the runs of one module.
        let last: Option<i64> = transaction.query_row(
            "SELECT max(started_ms) FROM run WHERE module = ?1",
            [&check.module],
            |r| r.get(0),
        )?;
        let order = last.map_or(check.started_ms, |last| {
            check.started_ms.max(last.saturating_add(1))
        });
        let announced = Check {
            status: RunStatus::Failed,
            category: Some(INTERRUPTED.to_owned()),
            reason: Some("it was started and has not recorded a result".to_owned()),
            duration_ms: None,
            exit_code: None,
            ..check.clone()
        };
        insert_run(&transaction, &announced, order)?;
        transaction.commit()?;
        Ok(Started { order, since })
    }

    /// Records a run with what it reported, in place of its announcement.
    /// `drops` says which earlier results, not repeated by this run, it examined
    /// well enough to stop listing. A failed run adds nothing but itself.
    pub fn record_run(
        &mut self,
        started: Started,
        check: &Check,
        observations: &[Observation],
        suppressions: &[Suppression],
        drops: &dyn Fn(&Reported) -> bool,
    ) -> Result<FindingChanges, StoreError> {
        let transaction = self.writing()?;
        let before = current(&transaction, &check.module)?;
        let run = insert_run(&transaction, check, started.order)?;
        // The new row goes in first: the number of a removed one is never reused.
        transaction.execute(
            "DELETE FROM run WHERE module = ?1 AND started_ms = ?2 AND category = ?3 AND id <> ?4",
            params![check.module, started.order, INTERRUPTED, run],
        )?;
        let mut repeated = std::collections::BTreeSet::new();
        let mut gone = 0_u64;
        if check.status != RunStatus::Failed {
            let mut insert = transaction.prepare(
                "INSERT OR IGNORE INTO observation
                 (run, rule, path, place, detail, title, severity, message, file_sha256, origin,
                  line, around)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?;
            let mut stand = transaction.prepare(
                "INSERT INTO standing
                     (module, rule, path, place, detail, seen_run, seen_order, recorded)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?6)
                 ON CONFLICT (module, rule, path, place, detail) DO UPDATE SET
                     seen_run = iif((excluded.seen_order, excluded.seen_run)
                                    > (seen_order, seen_run), excluded.seen_run, seen_run),
                     seen_order = max(seen_order, excluded.seen_order),
                     recorded = max(recorded, excluded.recorded)",
            )?;
            for observation in observations {
                let f = &observation.finding;
                stand.execute(params![
                    check.module,
                    f.rule,
                    f.path.as_bytes(),
                    observation.place(),
                    detail(f),
                    run,
                    started.order,
                ])?;
                insert.execute(params![
                    run,
                    f.rule,
                    f.path.as_bytes(),
                    observation.place(),
                    detail(f),
                    f.title,
                    f.severity.as_str(),
                    f.message,
                    observation.file_sha256,
                    Origin::Tool.as_str(),
                    f.line.unwrap_or(0),
                    observation.anchor.as_ref().map(|a| &a.around),
                ])?;
                repeated.insert((
                    f.rule.clone(),
                    f.path.as_bytes().to_vec(),
                    observation.place(),
                    detail(f).to_owned(),
                ));
            }
            let mut drop = transaction.prepare(
                "INSERT INTO dropped (run, rule, path, place, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut fall = transaction.prepare(
                "UPDATE standing SET dropped = ?6
                 WHERE module = ?1 AND rule = ?2 AND path = ?3 AND place = ?4 AND detail = ?5",
            )?;
            for (key, stored) in &before {
                // What was recorded since the project was listed may be about
                // files this run never saw.
                if !repeated.contains(key)
                    && stored.recorded <= started.since.0
                    && drops(&stored.reported)
                {
                    drop.execute(params![run, key.0, key.1, key.2, key.3])?;
                    fall.execute(params![check.module, key.0, key.1, key.2, key.3, run])?;
                    gone += 1;
                }
            }
            let mut insert = transaction
                .prepare("INSERT INTO suppression (run, path, what) VALUES (?1, ?2, ?3)")?;
            for s in suppressions {
                insert.execute(params![run, s.path.as_bytes(), s.what])?;
            }
        }
        let changes = if check.status == RunStatus::Failed {
            // A failed run changes nothing that is shown.
            FindingChanges {
                new: 0,
                gone: 0,
                kept: before.values().filter(|s| !s.reported.confirmed).count() as u64,
            }
        } else if latest_usable(&transaction, &check.module)? == Some(run) {
            // The usual case: this run is the latest, so the difference follows
            // from what was there before it, without reading the history again.
            let again = repeated.iter().filter(|k| before.contains_key(*k)).count() as u64;
            FindingChanges {
                new: repeated.len() as u64 - again,
                gone,
                kept: before.len() as u64 - gone - again,
            }
        } else {
            // A run that started later has recorded: only the history can say.
            let after = current(&transaction, &check.module)?;
            FindingChanges {
                new: after.keys().filter(|k| !before.contains_key(*k)).count() as u64,
                gone: before.keys().filter(|k| !after.contains_key(*k)).count() as u64,
                kept: after.values().filter(|s| !s.reported.confirmed).count() as u64,
            }
        };
        transaction.commit()?;
        Ok(changes)
    }

    /// The key of this project's anchors, made the first time it is asked for.
    pub fn anchor_key(&mut self) -> Result<Vec<u8>, StoreError> {
        let transaction = self.writing()?;
        let kept = transaction
            .query_row("SELECT key FROM secret", [], |r| r.get(0))
            .optional()?;
        let key: Vec<u8> = match kept {
            Some(key) => key,
            None => {
                let key: Vec<u8> = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()]
                    .iter()
                    .flat_map(|u| u.into_bytes())
                    .collect();
                transaction.execute("INSERT INTO secret (key) VALUES (?1)", [&key])?;
                key
            }
        };
        transaction.commit()?;
        Ok(key)
    }

    /// Writes down what a person says about a result. Nothing is replaced: the
    /// latest one stands.
    pub fn decide(&mut self, module: &str, decision: &Decision) -> Result<(), StoreError> {
        let transaction = self.writing()?;
        transaction.execute(
            "INSERT INTO decision
             (module, rule, path, place, detail, basis, rejected, reason, at_ms, channel)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                module,
                decision.rule,
                decision.path.as_bytes(),
                decision.place,
                decision.detail,
                decision.basis,
                decision.rejected,
                decision.reason.as_deref().map(redact),
                decision.at_ms,
                decision.channel.as_str(),
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// What stands about each result of a module that anything was said about.
    pub fn decisions(&self, module: &str) -> Result<Vec<Decision>, StoreError> {
        let mut statement = self.connection.prepare(
            "SELECT rule, path, place, detail, basis, rejected, reason, at_ms, channel
             FROM decision WHERE id IN (
                 SELECT max(id) FROM decision WHERE module = ?1
                 GROUP BY rule, path, place, detail
             )
             ORDER BY id",
        )?;
        let rows = statement.query_map([module], |r| {
            Ok(Decision {
                rule: r.get(0)?,
                path: RelPath::from_bytes(r.get::<_, Vec<u8>>(1)?),
                place: r.get(2)?,
                detail: r.get(3)?,
                basis: r.get(4)?,
                rejected: r.get(5)?,
                reason: r.get(6)?,
                at_ms: r.get(7)?,
                channel: Channel::from_name(&r.get::<_, String>(8)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The run of a module that started last.
    pub fn last_check(&self, module: &str) -> Result<Option<Check>, StoreError> {
        Ok(self
            .connection
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM run WHERE module = ?1
                     ORDER BY started_ms DESC, id DESC LIMIT 1"
                ),
                [module],
                read_check,
            )
            .optional()?)
    }

    /// The names of the modules that ever ran here.
    pub fn modules_run(&self) -> Result<Vec<String>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT DISTINCT module FROM run ORDER BY module")?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// What a module currently reports.
    pub fn reported(&self, module: &str) -> Result<Vec<Reported>, StoreError> {
        let listed = self.at_one_moment(|| current(&self.connection, module))?;
        Ok(listed.into_values().map(|s| s.reported).collect())
    }

    /// [`Memory::reported`] worked out from the whole history instead of the
    /// kept state, so that a test can tell whether the two agree.
    #[doc(hidden)]
    pub fn replayed(&self, module: &str) -> Result<Vec<Reported>, StoreError> {
        let listed = self.at_one_moment(|| replayed(&self.connection, module))?;
        Ok(listed.into_values().map(|s| s.reported).collect())
    }

    /// What in the project asked a module to look away, at its latest run that
    /// produced a result.
    pub fn suppressions(&self, module: &str) -> Result<Vec<Suppression>, StoreError> {
        self.at_one_moment(|| self.suppressions_now(module))
    }

    fn suppressions_now(&self, module: &str) -> Result<Vec<Suppression>, StoreError> {
        let Some(run) = latest_usable(&self.connection, module)? else {
            return Ok(Vec::new());
        };
        let mut statement = self
            .connection
            .prepare("SELECT path, what FROM suppression WHERE run = ?1 ORDER BY path, what")?;
        let rows = statement.query_map([run], |r| {
            Ok(Suppression {
                module: module.to_owned(),
                path: RelPath::from_bytes(r.get::<_, Vec<u8>>(0)?),
                what: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
