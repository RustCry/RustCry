//! Memory has to survive reopening and must not claim what it did not see.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use rustcry_core::{
    finding::{Finding, Observation, RunStatus, Severity, Suppression},
    history::Changes,
    inventory::{Entry, EntryKind, Status},
    path::RelPath,
    report::{AutoRun, Limit, OpenReport, Trigger},
};
use rustcry_store::{Check, FindingChanges, Memory, Reading, Reported, Started, StoreError};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

fn file(path: &str, sha: &str) -> Entry {
    Entry {
        path: RelPath::from_bytes(path.as_bytes()),
        kind: EntryKind::File,
        size: 1,
        sha256: Some(sha.into()),
        status: Status::Read,
        language: None,
        zone: None,
        binary: false,
        executable: false,
        link_target: None,
    }
}

fn hook(command: &str) -> AutoRun {
    AutoRun {
        rule: "r".into(),
        trigger: Trigger::Open,
        path: RelPath::from_bytes("a"),
        title: "t".into(),
        command: Some(command.into()),
        unparsed: false,
    }
}

fn record(memory: &mut Memory, entries: &[Entry], report: &OpenReport) -> Changes {
    let ticket = memory.begin_reading().unwrap();
    memory
        .record(&Reading {
            ticket,
            engine: "0",
            packs: &[],
            rules: "r",
            entries,
            report,
        })
        .unwrap()
}

fn paths(list: &[RelPath]) -> Vec<String> {
    list.iter().map(RelPath::escaped).collect()
}

#[test]
fn remembers_after_reopening_and_shows_what_changed() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/projects/one");
    let report = OpenReport {
        autorun: vec![hook("make")],
        ..OpenReport::default()
    };

    let mut memory = Memory::open(data.path(), root).unwrap();
    let id = memory.project.id.clone();
    let first = record(&mut memory, &[file("a", "1"), file("b", "1")], &report);
    assert!(first.first_time && first.added.is_empty() && first.new_autorun.is_empty());
    drop(memory);

    let mut memory = Memory::open(data.path(), root).unwrap();
    assert_eq!(memory.project.id, id);
    let same = record(&mut memory, &[file("a", "1"), file("b", "1")], &report);
    assert!(!same.first_time);
    assert!(same.added.is_empty() && same.changed.is_empty() && same.removed.is_empty());
    assert!(
        same.new_autorun.is_empty() && same.changed_autorun.is_empty() && same.removed_autorun == 0
    );

    let next = record(&mut memory, &[file("a", "2"), file("c", "1")], &report);
    assert_eq!(paths(&next.added), ["c"]);
    assert_eq!(paths(&next.changed), ["a"]);
    assert_eq!(paths(&next.removed), ["b"]);
    assert_eq!(
        next.changed_autorun.len(),
        1,
        "the file that starts it was edited"
    );

    let other = OpenReport {
        autorun: vec![hook("curl")],
        ..OpenReport::default()
    };
    let changed = record(&mut memory, &[file("a", "2"), file("c", "1")], &other);
    assert_eq!(changed.new_autorun.len(), 1);
    assert_eq!(changed.removed_autorun, 1);

    let elsewhere = Memory::open(data.path(), Path::new("/projects/two")).unwrap();
    assert_ne!(elsewhere.project.id, id);
}

#[test]
fn what_could_not_be_looked_at_is_not_reported_as_removed() {
    let data = TempDir::new().unwrap();
    let mut memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    let complete = OpenReport::default();
    record(&mut memory, &[file("d/x", "1"), file("e", "1")], &complete);

    let mut closed = file("d", "0");
    closed.kind = EntryKind::Directory;
    closed.sha256 = None;
    closed.status = Status::NotEntered;
    let partial = record(&mut memory, &[closed], &complete);
    assert_eq!(partial.not_seen, 1);
    assert_eq!(paths(&partial.removed), ["e"]);

    let stopped = OpenReport {
        limits: vec![Limit {
            what: "max_entries".into(),
            detail: String::new(),
        }],
        ..OpenReport::default()
    };
    let cut = record(&mut memory, &[], &stopped);
    assert!(cut.removed.is_empty());
    assert_eq!(cut.not_seen, 2);
}

#[test]
fn the_data_folder_is_private() {
    let parent = TempDir::new().unwrap();
    let data = parent.path().join("new/data");
    Memory::open(&data, Path::new("/p")).unwrap();
    assert_eq!(fs::metadata(&data).unwrap().permissions().mode() & 0o077, 0);
}

#[test]
fn a_session_left_open_writes_nothing_after_a_newer_engine_moved_the_memory() {
    let data = TempDir::new().unwrap();
    let mut memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    let started = start(&mut memory, &run(1, RunStatus::Complete));
    let since = memory.mark().unwrap();
    let ticket = memory.begin_reading().unwrap();
    let database = data
        .path()
        .join("projects")
        .join(&memory.project.id)
        .join("project.db");
    rusqlite::Connection::open(&database)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();

    let finished = memory.record_run(
        started,
        &run(1, RunStatus::Complete),
        &[found("a")],
        &[],
        &|_| false,
    );
    assert!(
        matches!(finished, Err(StoreError::TooNew { found: 99, .. })),
        "{finished:?}"
    );
    assert!(matches!(
        memory.start_run(&run(2, RunStatus::Complete), since),
        Err(StoreError::TooNew { .. })
    ));
    let report = OpenReport::default();
    let reading = Reading {
        ticket,
        engine: "0",
        packs: &[],
        rules: "r",
        entries: &[],
        report: &report,
    };
    assert!(matches!(
        memory.record(&reading),
        Err(StoreError::TooNew { .. })
    ));
}

#[test]
fn memory_from_a_newer_engine_is_left_alone() {
    let data = TempDir::new().unwrap();
    Memory::open(data.path(), Path::new("/p")).unwrap();
    let registry = data.path().join("registry.db");
    rusqlite::Connection::open(&registry)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();

    let error = Memory::open(data.path(), Path::new("/p")).unwrap_err();
    assert!(
        matches!(error, StoreError::TooNew { found: 99, .. }),
        "{error}"
    );
}

/// One run from start to finish, with nothing else in between.
fn whole(
    memory: &mut Memory,
    check: &Check,
    observations: &[Observation],
    suppressions: &[Suppression],
    drops: &dyn Fn(&Reported) -> bool,
) -> FindingChanges {
    let started = start(memory, check);
    memory
        .record_run(started, check, observations, suppressions, drops)
        .unwrap()
}

fn start(memory: &mut Memory, check: &Check) -> Started {
    let since = memory.mark().unwrap();
    memory.start_run(check, since).unwrap()
}

fn run(started: i64, status: RunStatus) -> Check {
    Check {
        module: "m".into(),
        module_version: Some(1),
        image: Some("i".into()),
        fingerprint: "f".into(),
        input_digest: "d".into(),
        started_ms: started,
        duration_ms: Some(1),
        status,
        category: None,
        exit_code: None,
        reason: (status != RunStatus::Complete).then(|| "why".to_owned()),
        files: Some(1),
        left_out: 0,
        all_read: false,
    }
}

fn found(rule: &str) -> Observation {
    Observation {
        finding: Finding {
            module: "m".into(),
            rule: rule.into(),
            title: "t".into(),
            severity: Severity::Low,
            path: RelPath::from_bytes("a"),
            line: None,
            message: None,
        },
        file_sha256: Some("1".into()),
        anchor: None,
    }
}

fn rules(memory: &Memory) -> Vec<(String, bool)> {
    memory
        .reported("m")
        .unwrap()
        .into_iter()
        .map(|r| (r.observation.finding.rule, r.confirmed))
        .collect()
}

fn named(rule: &str, confirmed: bool) -> (String, bool) {
    (rule.to_owned(), confirmed)
}

fn all(_: &Reported) -> bool {
    true
}

fn none(_: &Reported) -> bool {
    false
}

#[test]
fn a_result_stays_until_a_run_that_examined_it_drops_it() {
    let data = TempDir::new().unwrap();
    let mut memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    assert!(memory.last_check("m").unwrap().is_none());

    let first = whole(
        &mut memory,
        &run(1, RunStatus::Complete),
        &[found("one"), found("two")],
        &[],
        &all,
    );
    assert_eq!((first.new, first.gone), (2, 0));

    let failed = whole(
        &mut memory,
        &run(2, RunStatus::Failed),
        &[found("noise")],
        &[],
        &all,
    );
    assert_eq!((failed.new, failed.gone), (0, 0));
    assert_eq!(rules(&memory), [named("one", true), named("two", true)]);
    assert_eq!(
        memory.last_check("m").unwrap().unwrap().status,
        RunStatus::Failed
    );

    let partial = whole(
        &mut memory,
        &run(3, RunStatus::Partial),
        &[found("three")],
        &[],
        &none,
    );
    assert_eq!((partial.new, partial.gone, partial.kept), (1, 0, 2));
    assert_eq!(
        rules(&memory),
        [
            named("one", false),
            named("three", true),
            named("two", false)
        ]
    );

    let only_one = |r: &Reported| r.observation.finding.rule == "one";
    let next = whole(
        &mut memory,
        &run(4, RunStatus::Partial),
        &[found("two")],
        &[],
        &only_one,
    );
    assert_eq!((next.gone, next.kept), (1, 1));
    assert_eq!(rules(&memory), [named("three", false), named("two", true)]);

    // What was dropped can come back.
    let again = whole(
        &mut memory,
        &run(5, RunStatus::Complete),
        &[found("one")],
        &[],
        &all,
    );
    assert_eq!((again.new, again.gone), (1, 2));
    drop(memory);
    let memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    assert_eq!(rules(&memory), [named("one", true)]);
}

fn note(path: &str) -> Suppression {
    Suppression {
        module: "m".into(),
        path: RelPath::from_bytes(path),
        what: "w".into(),
    }
}

/// A run told apart from another in the history by how many files it was given.
fn run_of(started: i64, files: u64) -> Check {
    Check {
        files: Some(files),
        ..run(started, RunStatus::Complete)
    }
}

fn reopened(data: &TempDir) -> Memory {
    Memory::open(data.path(), Path::new("/p")).unwrap()
}

fn rows_in_history(data: &TempDir, memory: &Memory) -> i64 {
    let database = data
        .path()
        .join("projects")
        .join(&memory.project.id)
        .join("project.db");
    rusqlite::Connection::open(database)
        .unwrap()
        .query_row("SELECT count(*) FROM run", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn two_runs_of_the_same_millisecond_end_alike_in_either_order_of_finishing() {
    for first_finishes_first in [true, false] {
        let data = TempDir::new().unwrap();
        let mut memory = reopened(&data);
        let (one, two) = (run_of(10, 1), run_of(10, 2));
        let first = start(&mut memory, &one);
        let second = start(&mut memory, &two);
        let mut finish = |first_one: bool| {
            let (started, check, rule, path) = match first_one {
                true => (first, &one, "first saw", "f"),
                false => (second, &two, "second saw", "s"),
            };
            memory
                .record_run(started, check, &[found(rule)], &[note(path)], &all)
                .unwrap();
        };
        finish(first_finishes_first);
        finish(!first_finishes_first);
        drop(memory);

        // The one that started later is what the module says now.
        let memory = reopened(&data);
        assert_eq!(
            rules(&memory),
            [named("first saw", false), named("second saw", true)],
            "{first_finishes_first}"
        );
        assert_eq!(memory.suppressions("m").unwrap(), [note("s")]);
        assert_eq!(memory.last_check("m").unwrap().unwrap().files, Some(2));
        assert_eq!(rows_in_history(&data, &memory), 2);
    }
}

#[test]
fn a_clock_that_goes_back_does_not_make_the_newest_run_old() {
    let data = TempDir::new().unwrap();
    let mut memory = reopened(&data);
    whole(
        &mut memory,
        &run_of(1000, 1),
        &[found("old")],
        &[note("o")],
        &all,
    );

    let next = whole(
        &mut memory,
        &run_of(500, 2),
        &[found("new")],
        &[note("n")],
        &all,
    );

    assert_eq!((next.new, next.gone), (1, 1));
    drop(memory);
    let memory = reopened(&data);
    assert_eq!(rules(&memory), [named("new", true)]);
    assert_eq!(memory.suppressions("m").unwrap(), [note("n")]);
    assert_eq!(memory.last_check("m").unwrap().unwrap().files, Some(2));
}

#[test]
fn a_run_drops_nothing_recorded_after_it_began() {
    let data = TempDir::new().unwrap();
    let mut memory = reopened(&data);
    whole(&mut memory, &run_of(1, 1), &[found("seen")], &[], &all);
    let (older, newer) = (run_of(2, 2), run_of(3, 3));
    let first = start(&mut memory, &older);
    let second = start(&mut memory, &newer);

    // The newer one no longer sees what was there before both.
    let dropped = memory
        .record_run(second, &newer, &[], &[note("n")], &all)
        .unwrap();
    assert_eq!(dropped.gone, 1);
    // The older one, finishing late, saw it: it comes back to be confirmed, and
    // what the newer one said still stands.
    let late = memory
        .record_run(
            first,
            &older,
            &[found("seen"), found("late")],
            &[note("o")],
            &all,
        )
        .unwrap();

    assert_eq!(late.gone, 0);
    drop(memory);
    let mut memory = reopened(&data);
    assert_eq!(rules(&memory), [named("late", false), named("seen", false)]);
    assert_eq!(memory.suppressions("m").unwrap(), [note("n")]);
    assert_eq!(memory.last_check("m").unwrap().unwrap().files, Some(3));
    // A run that begins after both settles it.
    let settled = whole(&mut memory, &run_of(4, 4), &[], &[], &all);
    assert_eq!(settled.gone, 2);
    assert!(rules(&memory).is_empty());
}

#[test]
fn a_sighting_recorded_meanwhile_protects_a_result() {
    let data = TempDir::new().unwrap();
    let mut memory = reopened(&data);
    let (slow, seen, overlapping) = (run_of(1, 1), run_of(2, 2), run_of(3, 3));
    let first = start(&mut memory, &slow);
    whole(&mut memory, &seen, &[found("x")], &[], &all);
    let third = start(&mut memory, &overlapping);
    // The slow run started before all of them and records its sighting now.
    memory
        .record_run(first, &slow, &[found("x")], &[], &all)
        .unwrap();

    let after = memory
        .record_run(third, &overlapping, &[], &[], &all)
        .unwrap();

    assert_eq!(after.gone, 0);
    assert_eq!(rules(&memory), [named("x", false)]);
}

#[test]
fn a_run_that_dies_beside_another_leaves_its_trace_and_takes_nothing() {
    let data = TempDir::new().unwrap();
    let mut memory = reopened(&data);
    let (finishes, dies) = (run_of(1, 1), run_of(2, 2));
    let first = start(&mut memory, &finishes);
    let _never_recorded = start(&mut memory, &dies);
    memory
        .record_run(first, &finishes, &[found("x")], &[note("n")], &all)
        .unwrap();
    drop(memory);

    let mut memory = reopened(&data);
    assert_eq!(rules(&memory), [named("x", true)]);
    assert_eq!(memory.suppressions("m").unwrap(), [note("n")]);
    // The newest run has no result, so no coverage is taken from the one before.
    let last = memory.last_check("m").unwrap().unwrap();
    assert_eq!(last.status, RunStatus::Failed);
    assert_eq!(last.category.as_deref(), Some("interrupted"));
    // One row for each run, finished or not.
    whole(&mut memory, &run_of(3, 3), &[found("x")], &[], &all);
    assert_eq!(rows_in_history(&data, &memory), 3);
    assert_eq!(memory.last_check("m").unwrap().unwrap().files, Some(3));
}

#[test]
fn a_write_that_fails_halfway_leaves_the_previous_reading() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/p");
    let report = OpenReport::default();
    let mut memory = Memory::open(data.path(), root).unwrap();
    record(&mut memory, &[file("a", "1")], &report);
    let database = data
        .path()
        .join("projects")
        .join(&memory.project.id)
        .join("project.db");
    let break_it = rusqlite::Connection::open(&database).unwrap();
    break_it
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON entry WHEN NEW.path = CAST('c' AS BLOB)
             BEGIN SELECT RAISE(ABORT, 'no space'); END;",
        )
        .unwrap();

    let entries = [file("a", "2"), file("b", "1"), file("c", "1")];
    let ticket = memory.begin_reading().unwrap();
    let failed = memory.record(&Reading {
        ticket,
        engine: "0",
        packs: &[],
        rules: "r",
        entries: &entries,
        report: &report,
    });
    assert!(failed.is_err());
    break_it.execute_batch("DROP TRIGGER full").unwrap();

    let after = record(&mut memory, &[file("a", "1")], &report);
    assert!(
        after.added.is_empty() && after.changed.is_empty() && after.removed.is_empty(),
        "{after:?}"
    );
    let ok: String = break_it
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
}

#[test]
fn an_unreadable_file_keeps_what_was_last_seen() {
    let data = TempDir::new().unwrap();
    let mut memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    let report = OpenReport::default();
    record(&mut memory, &[file("a", "1")], &report);
    let mut closed = file("a", "1");
    closed.sha256 = None;
    closed.status = Status::Unreadable;
    let partial = record(&mut memory, &[closed], &report);
    assert_eq!((partial.changed.len(), partial.not_seen), (0, 1));

    assert!(
        record(&mut memory, &[file("a", "1")], &report)
            .changed
            .is_empty()
    );
    record(&mut memory, &[closed_entry("a")], &report);
    assert_eq!(
        paths(&record(&mut memory, &[file("a", "2")], &report).changed),
        ["a"]
    );
}

fn closed_entry(path: &str) -> Entry {
    let mut entry = file(path, "0");
    entry.sha256 = None;
    entry.status = Status::Unreadable;
    entry
}

#[test]
fn a_change_of_rules_is_said() {
    let data = TempDir::new().unwrap();
    let mut memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    let report = OpenReport::default();
    record(&mut memory, &[], &report);
    let ticket = memory.begin_reading().unwrap();
    let next = memory.record(&Reading {
        ticket,
        engine: "0",
        packs: &[],
        rules: "other",
        entries: &[],
        report: &report,
    });
    assert!(next.unwrap().rules_changed);
}

/// What is remembered after several changes equals what a memory that only saw
/// the last state would hold.
#[test]
fn incremental_memory_matches_a_fresh_one() {
    let states: [&[(&str, &str)]; 5] = [
        &[("a", "1"), ("b", "1"), ("c/d", "1")],
        &[("a", "2"), ("c/d", "1"), ("e", "1")],
        &[],
        &[("b", "3"), ("a", "2")],
        &[("a", "2"), ("b", "3"), ("z", "9")],
    ];
    let report = OpenReport::default();
    let current = |data: &Path, memory: &Memory| -> Vec<(Vec<u8>, String)> {
        let database = data
            .join("projects")
            .join(&memory.project.id)
            .join("project.db");
        let connection = rusqlite::Connection::open(database).unwrap();
        let mut statement = connection
            .prepare("SELECT path, sha256 FROM entry WHERE gone_reading IS NULL ORDER BY path")
            .unwrap();
        let rows = statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    let (long, fresh) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let mut incremental = Memory::open(long.path(), Path::new("/p")).unwrap();
    for state in states {
        let mut entries: Vec<Entry> = state.iter().map(|(p, s)| file(p, s)).collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        record(&mut incremental, &entries, &report);
    }
    let mut once = Memory::open(fresh.path(), Path::new("/p")).unwrap();
    let last: Vec<Entry> = states[4].iter().map(|(p, s)| file(p, s)).collect();
    record(&mut once, &last, &report);
    assert_eq!(
        current(long.path(), &incremental),
        current(fresh.path(), &once)
    );
}

#[test]
fn database_files_are_private_even_in_an_open_folder() {
    let data = TempDir::new().unwrap();
    fs::set_permissions(data.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let mut memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    record(&mut memory, &[file("a", "1")], &OpenReport::default());
    let project = data.path().join("projects").join(&memory.project.id);
    for dir in [data.path(), &project] {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                let mode = entry.metadata().unwrap().permissions().mode();
                assert_eq!(mode & 0o077, 0, "{}", entry.path().display());
            }
        }
    }
}

/// The format of the first version of this work, with made-up content.
const FIRST_FORMAT: &str = "
CREATE TABLE reading (id INTEGER PRIMARY KEY, at INTEGER NOT NULL, engine TEXT NOT NULL,
    packs TEXT NOT NULL, entries INTEGER NOT NULL, complete INTEGER NOT NULL);
CREATE TABLE entry (path BLOB PRIMARY KEY, kind TEXT NOT NULL, size INTEGER NOT NULL, sha256 TEXT,
    link_target BLOB, status TEXT NOT NULL, language TEXT, zone TEXT, origin TEXT NOT NULL,
    first_reading INTEGER NOT NULL, last_reading INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE autorun (rule TEXT NOT NULL, path BLOB NOT NULL, command TEXT, unparsed INTEGER NOT NULL);
CREATE TABLE run (id INTEGER PRIMARY KEY, module TEXT NOT NULL, module_version INTEGER NOT NULL,
    image TEXT NOT NULL, input_digest TEXT NOT NULL, at INTEGER NOT NULL, ok INTEGER NOT NULL,
    error TEXT, left_out INTEGER NOT NULL);
CREATE TABLE finding (module TEXT NOT NULL, rule TEXT NOT NULL, path BLOB NOT NULL, line INTEGER NOT NULL,
    title TEXT NOT NULL, severity TEXT NOT NULL, message TEXT, file_sha256 TEXT, detail TEXT NOT NULL,
    origin TEXT NOT NULL, first_run INTEGER NOT NULL,
    PRIMARY KEY (module, rule, path, line, detail)) WITHOUT ROWID;
CREATE TABLE suppression (module TEXT NOT NULL, path BLOB NOT NULL, what TEXT NOT NULL);
INSERT INTO reading VALUES (1, 100, '0', 'base@1', 1, 1);
INSERT INTO entry VALUES (CAST('a' AS BLOB), 'file', 1, '1', NULL, 'read', NULL, NULL, 'code', 1, 1);
INSERT INTO run VALUES (1, 'm', 1, 'i', 'd', 100, 1, NULL, 0);
INSERT INTO run VALUES (2, 'm', 1, 'i', 'd', 200, 1, NULL, 3);
INSERT INTO run VALUES (3, 'm', 1, 'i', 'd', 300, 0, 'DIAGNOSTIC-MARKER', 0);
INSERT INTO finding VALUES ('m', 'r', CAST('a' AS BLOB), 0, 'key __TOKEN__', 'low', 'saw __TOKEN__',
    '1', 'saw __TOKEN__', 'tool', 1);
INSERT INTO suppression VALUES ('m', CAST('a' AS BLOB), 'w');
PRAGMA user_version = 2;
";

#[test]
fn an_older_memory_is_brought_forward_without_inventing_anything() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/p");
    let memory = Memory::open(data.path(), root).unwrap();
    let folder = data.path().join("projects").join(&memory.project.id);
    drop(memory);
    for name in ["project.db", "project.db-wal", "project.db-shm"] {
        let _ = fs::remove_file(folder.join(name));
    }
    // Built at run time, so that no file of the repository looks like a secret.
    let token = format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4");
    let database = folder.join("project.db");
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(&FIRST_FORMAT.replace("__TOKEN__", &token))
        .unwrap();

    let mut memory = Memory::open(data.path(), root).unwrap();

    let last = memory.last_check("m").unwrap().unwrap();
    assert_eq!(
        (last.status, last.category.as_deref()),
        (RunStatus::Failed, Some("unknown"))
    );
    assert!(!last.reason.unwrap().contains("MARKER"));
    assert_eq!(
        (last.module_version, last.image.as_deref()),
        (Some(1), Some("i")),
        "kept for tracing"
    );
    let reported = memory.reported("m").unwrap();
    assert_eq!(reported.len(), 1);
    assert!(reported[0].confirmed && reported[0].fingerprint.is_empty());
    assert_eq!(memory.suppressions("m").unwrap().len(), 1);
    let changes = record(&mut memory, &[file("a", "1")], &OpenReport::default());
    assert!(
        !changes.first_time && !changes.rules_changed && changes.added.is_empty(),
        "{changes:?}"
    );
    drop(memory);

    // Neither the old diagnostic nor the unfiltered text is left in any file.
    for entry in fs::read_dir(&folder).unwrap() {
        let content = fs::read(entry.unwrap().path()).unwrap();
        for marker in [token.as_bytes(), b"DIAGNOSTIC-MARKER"] {
            assert!(!content.windows(marker.len()).any(|w| w == marker));
        }
    }
    let connection = rusqlite::Connection::open(&database).unwrap();
    let count = |sql: &str| {
        connection
            .query_row(sql, [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(count("SELECT count(*) FROM run"), 3);
    assert_eq!(
        count("SELECT count(*) FROM observation"),
        2,
        "first and last sighting"
    );
    assert_eq!(
        count("SELECT count(*) FROM run WHERE status = 'complete'"),
        0
    );
}

#[test]
fn a_newer_database_is_refused_before_anything_changes() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/p");
    let memory = Memory::open(data.path(), root).unwrap();
    let database = data
        .path()
        .join("projects")
        .join(&memory.project.id)
        .join("project.db");
    drop(memory);
    let connection = rusqlite::Connection::open(&database).unwrap();
    let _: String = connection
        .query_row("PRAGMA journal_mode = delete", [], |r| r.get(0))
        .unwrap();
    connection.pragma_update(None, "user_version", 99).unwrap();
    drop(connection);
    let before = fs::read(&database).unwrap();

    assert!(matches!(
        Memory::open(data.path(), root),
        Err(StoreError::TooNew { found: 99, .. })
    ));
    assert_eq!(fs::read(&database).unwrap(), before);
}

#[test]
fn sessions_opening_the_same_new_project_together_agree() {
    let data = TempDir::new().unwrap();
    let ids: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let mut memory = Memory::open(data.path(), Path::new("/p")).unwrap();
                    record(&mut memory, &[file("a", "1")], &OpenReport::default());
                    whole(
                        &mut memory,
                        &run(1, RunStatus::Complete),
                        &[found("r")],
                        &[],
                        &all,
                    );
                    memory.project.id
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    assert!(ids.iter().all(|id| *id == ids[0]));
    let memory = Memory::open(data.path(), Path::new("/p")).unwrap();
    assert_eq!(rules(&memory), [named("r", true)]);
}

/// What identifies a project today is its resolved path and nothing else. These
/// are the consequences, so that a change of policy is a change of this test.
#[test]
fn a_project_is_known_by_its_path_alone() {
    let data = TempDir::new().unwrap();
    let open = |path: &str| Memory::open(data.path(), Path::new(path)).unwrap();
    let mut memory = open("/srv/shop");
    whole(
        &mut memory,
        &run(1, RunStatus::Complete),
        &[found("r")],
        &[],
        &all,
    );
    let id = memory.project.id.clone();
    drop(memory);

    // Renamed or moved, it is a new project: nothing is carried over.
    let moved = open("/srv/shop-v2");
    assert_ne!(moved.project.id, id);
    assert!(rules(&moved).is_empty());
    // Two copies are two projects.
    assert_ne!(open("/srv/backup/shop").project.id, moved.project.id);
    // Whatever is put at the old path, another project or a restored copy, takes
    // the old memory. Nothing is erased on the way.
    let back = open("/srv/shop");
    assert_eq!(back.project.id, id);
    assert_eq!(rules(&back), [named("r", true)]);
}

/// Older SQLite can corrupt a database that several connections use.
#[test]
fn the_bundled_database_is_new_enough() {
    assert!(rusqlite::version_number() >= 3_051_003);
}

#[test]
fn a_migration_that_stops_halfway_changes_nothing() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/p");
    let memory = Memory::open(data.path(), root).unwrap();
    let folder = data.path().join("projects").join(&memory.project.id);
    drop(memory);
    for name in ["project.db", "project.db-wal", "project.db-shm"] {
        let _ = fs::remove_file(folder.join(name));
    }
    let database = folder.join("project.db");
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .execute_batch(&FIRST_FORMAT.replace("__TOKEN__", "made-up"))
        .unwrap();
    // In the way of a table that is made after others have already changed.
    connection
        .execute_batch("CREATE TABLE observation (x)")
        .unwrap();
    let shape = || {
        let mut statement = connection
            .prepare("SELECT sql FROM sqlite_master ORDER BY name")
            .unwrap();
        let tables: Vec<Option<String>> = statement
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        (tables, version)
    };
    let before = shape();

    assert!(Memory::open(data.path(), root).is_err());
    assert_eq!(shape(), before);

    // Once the obstacle is gone, the same memory moves forward whole.
    connection.execute_batch("DROP TABLE observation").unwrap();
    let memory = Memory::open(data.path(), root).unwrap();
    assert_eq!(memory.reported("m").unwrap().len(), 1);
}

#[test]
fn a_reader_never_sees_half_of_what_is_being_written() {
    let data = TempDir::new().unwrap();
    let mut writer = Memory::open(data.path(), Path::new("/p")).unwrap();
    let batch =
        |run: u32| -> Vec<Observation> { (0..200).map(|n| found(&format!("{run}-{n}"))).collect() };
    whole(
        &mut writer,
        &run(1, RunStatus::Complete),
        &batch(1),
        &[],
        &all,
    );
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let memory = Memory::open(data.path(), Path::new("/p")).unwrap();
            let mut reads = 0;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                let seen: std::collections::BTreeSet<String> = rules(&memory)
                    .iter()
                    .map(|(rule, _)| rule.split('-').next().unwrap().to_owned())
                    .collect();
                // Each run replaces the whole batch of the one before.
                assert_eq!(seen.len(), 1, "{seen:?}");
                assert_eq!(memory.reported("m").unwrap().len(), 200);
                reads += 1;
            }
            reads
        });
        for n in 2..=30 {
            whole(
                &mut writer,
                &run(i64::from(n), RunStatus::Complete),
                &batch(n),
                &[],
                &all,
            );
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(reader.join().unwrap() > 0);
    });
}

#[test]
fn a_newer_run_that_fails_keeps_the_older_results_and_says_it_failed() {
    let data = TempDir::new().unwrap();
    let mut memory = reopened(&data);
    let (older, newer) = (run(1, RunStatus::Partial), run(2, RunStatus::Failed));
    let first = start(&mut memory, &older);
    let second = start(&mut memory, &newer);
    memory.record_run(second, &newer, &[], &[], &all).unwrap();
    memory
        .record_run(first, &older, &[found("x")], &[note("n")], &all)
        .unwrap();
    drop(memory);

    let memory = reopened(&data);
    // What is shown comes from the run that answered, and coverage from the
    // one that started last.
    assert_eq!(rules(&memory), [named("x", true)]);
    assert_eq!(memory.suppressions("m").unwrap(), [note("n")]);
    assert_eq!(
        memory.last_check("m").unwrap().unwrap().status,
        RunStatus::Failed
    );
}

/// The state kept beside the history says what the history says.
fn assert_kept_is_history(memory: &Memory, step: i64) {
    assert_eq!(
        format!("{:?}", memory.reported("m").unwrap()),
        format!("{:?}", memory.replayed("m").unwrap()),
        "step {step}"
    );
}

/// The counts a run answers with are the difference between what memory showed
/// before it and after it, however runs overlap, fail or drop results.
#[test]
fn what_a_run_says_changed_is_what_changed() {
    let data = TempDir::new().unwrap();
    let mut memory = reopened(&data);
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut roll = |upto: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % upto
    };
    let mut pending: Vec<(Started, Check)> = Vec::new();
    let mut finished = 0;
    for step in 0_i64..600 {
        if pending.is_empty() || (pending.len() < 3 && roll(3) == 0) {
            let status = match roll(4) {
                0 => RunStatus::Failed,
                1 => RunStatus::Partial,
                _ => RunStatus::Complete,
            };
            let check = run(step, status);
            pending.push((start(&mut memory, &check), check));
            continue;
        }
        let at = usize::try_from(roll(pending.len() as u64)).unwrap();
        let (started, check) = pending.remove(at);
        let seen: Vec<Observation> = ["a", "b", "c", "d", "e"]
            .iter()
            .filter(|_| check.status != RunStatus::Failed && roll(3) == 0)
            .map(|r| {
                let mut o = found(r);
                // Which sighting is shown has to show.
                o.file_sha256 = Some(step.to_string());
                o
            })
            .collect();
        let drops = if roll(2) == 0 { all } else { none };
        let before = rules(&memory);

        let changes = memory
            .record_run(started, &check, &seen, &[], &drops)
            .unwrap();

        let after = rules(&memory);
        let names = |list: &[(String, bool)]| -> Vec<String> {
            list.iter().map(|(name, _)| name.clone()).collect()
        };
        let (was, is) = (names(&before), names(&after));
        let count = |n: usize| n as u64;
        assert_eq!(
            (changes.new, changes.gone, changes.kept),
            (
                count(is.iter().filter(|n| !was.contains(n)).count()),
                count(was.iter().filter(|n| !is.contains(n)).count()),
                count(after.iter().filter(|(_, confirmed)| !confirmed).count()),
            ),
            "step {step}: {before:?} -> {after:?}"
        );
        assert_kept_is_history(&memory, step);
        finished += 1;
    }
    assert!(finished > 200, "{finished}");
}

/// The test runs itself again as a writer and kills it without warning.
const WRITER: &str = "RUSTCRY_TEST_WRITE_UNTIL_KILLED";

#[test]
fn a_writer_killed_at_any_moment_leaves_memory_whole() {
    if let Some(data) = std::env::var_os(WRITER) {
        let mut memory = Memory::open(Path::new(&data), Path::new("/p")).unwrap();
        let seen: Vec<Observation> = (0..200).map(|n| found(&format!("r{n}"))).collect();
        let mut step = 0;
        loop {
            step += 1;
            whole(
                &mut memory,
                &run(step, RunStatus::Complete),
                &seen,
                &[note("n")],
                &all,
            );
        }
    }
    let data = TempDir::new().unwrap();
    let project = Memory::open(data.path(), Path::new("/p")).unwrap().project;
    let database = data
        .path()
        .join("projects")
        .join(project.id)
        .join("project.db");
    let count = |sql: &str| -> i64 {
        rusqlite::Connection::open(&database)
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    };

    let whole_runs = "SELECT count(*) FROM run WHERE status = 'complete'";
    for round in 0..25 {
        let before = count(whole_runs);
        let mut writer = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_writer_killed_at_any_moment_leaves_memory_whole",
            ])
            .env(WRITER, data.path())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Waits until it is writing, and then stops it a little later each time.
        while count(whole_runs) == before {
            // A writer that died on its own would be waited for for ever.
            assert!(writer.try_wait().unwrap().is_none(), "the writer stopped");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        std::thread::sleep(std::time::Duration::from_micros(700 * round));
        writer.kill().unwrap();
        writer.wait().unwrap();

        let memory = Memory::open(data.path(), Path::new("/p")).unwrap();
        assert_eq!(rules(&memory).len(), 200, "round {round}");
        assert_eq!(memory.suppressions("m").unwrap(), [note("n")]);
        assert_eq!(
            count("SELECT count(*) FROM pragma_integrity_check WHERE integrity_check <> 'ok'"),
            0
        );
        assert_eq!(count("SELECT count(*) FROM pragma_foreign_key_check"), 0);
        // A run is stored with all it saw, or it is the one that was announced.
        assert_eq!(
            count(
                "SELECT count(*) FROM run r WHERE r.status = 'complete'
                 AND (SELECT count(*) FROM observation o WHERE o.run = r.id) <> 200"
            ),
            0,
            "round {round}"
        );
    }
}

#[test]
fn a_reading_that_began_earlier_does_not_replace_a_newer_one() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/p");
    let report = OpenReport::default();
    let mut memory = Memory::open(data.path(), root).unwrap();
    record(&mut memory, &[file("a", "1")], &report);
    let mut other = Memory::open(data.path(), root).unwrap();
    let older = memory.begin_reading().unwrap();
    let newer = other.begin_reading().unwrap();
    let read = |memory: &mut Memory, ticket, sha| {
        memory
            .record(&Reading {
                ticket,
                engine: "0",
                packs: &[],
                rules: "r",
                entries: &[file("a", sha)],
                report: &report,
            })
            .unwrap()
    };
    read(&mut other, newer, "3");
    read(&mut memory, older, "2");

    let next = record(&mut memory, &[file("a", "3")], &report);
    assert!(next.changed.is_empty(), "{:?}", paths(&next.changed));
}

/// Runs of `results` results each, some of which fall as later runs stop seeing
/// them.
fn some_history(data: &Path, runs: i64, results: i64) -> (PathBuf, Vec<String>) {
    let mut memory = Memory::open(data, Path::new("/p")).unwrap();
    for n in 1..=runs {
        let seen: Vec<Observation> = (n..n + results).map(|r| found(&format!("r{r}"))).collect();
        whole(
            &mut memory,
            &run(n, RunStatus::Complete),
            &seen,
            &[note("n")],
            &all,
        );
    }
    let folder = data.join("projects").join(&memory.project.id);
    let shown = vec![format!("{:?}", memory.reported("m").unwrap())];
    assert_kept_is_history(&memory, runs);
    (folder, shown)
}

/// Takes a database back to the format before the current state was kept.
fn as_format_4(database: &Path) {
    rusqlite::Connection::open(database)
        .unwrap()
        .execute_batch(
            "DROP TABLE standing; DROP INDEX suppression_by_run;
             ALTER TABLE observation DROP COLUMN around;
             ALTER TABLE observation DROP COLUMN line;
             ALTER TABLE observation RENAME COLUMN place TO line;
             ALTER TABLE dropped RENAME COLUMN place TO line;
             DROP TABLE secret; DROP TABLE decision;
             DROP TABLE record; DROP TABLE about; DROP TABLE closed;
             DROP TABLE change; DROP TABLE source; DROP TABLE fact;
             DROP TABLE choice; DROP TABLE ruling; DROP TABLE reviewed;
             DROP TABLE talk; DROP TABLE message; DROP TABLE seen; DROP TABLE opinion;
             ALTER TABLE run DROP COLUMN all_read;
             PRAGMA user_version = 4;",
        )
        .unwrap();
}

fn format_of(database: &Path) -> i64 {
    rusqlite::Connection::open(database)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

/// Opens the memory, which brings it forward, and says what it shows.
fn shown_by(data: &Path) -> Vec<String> {
    let memory = Memory::open(data, Path::new("/p")).unwrap();
    assert_kept_is_history(&memory, 0);
    vec![format!("{:?}", memory.reported("m").unwrap())]
}

#[test]
fn a_copy_is_kept_before_the_format_changes_and_it_restores() {
    let data = TempDir::new().unwrap();
    let (folder, shown) = some_history(data.path(), 20, 10);
    let database = folder.join("project.db");
    let copy = folder.join("project.db.before");
    let latest = format_of(&database);
    as_format_4(&database);

    assert_eq!(shown_by(data.path()), shown);
    assert_eq!(format_of(&database), latest);
    assert_eq!(format_of(&copy), 4);
    assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o077, 0);

    // Restoring is putting the copy back in the place of the database.
    for name in ["project.db-wal", "project.db-shm"] {
        let _ = fs::remove_file(folder.join(name));
    }
    fs::copy(&copy, &database).unwrap();
    assert_eq!(shown_by(data.path()), shown);
}

/// The test runs itself again to bring a memory forward, and is killed.
const MIGRATOR: &str = "RUSTCRY_TEST_MIGRATE_UNTIL_KILLED";

#[test]
fn a_migration_killed_at_any_moment_leaves_memory_whole() {
    if let Some(data) = std::env::var_os(MIGRATOR) {
        Memory::open(Path::new(&data), Path::new("/p")).unwrap();
        return;
    }
    let data = TempDir::new().unwrap();
    let (folder, shown) = some_history(data.path(), 100, 200);
    let database = folder.join("project.db");
    let latest = format_of(&database);
    let (mut stopped_before_the_end, mut finished) = (0, 0);
    for millis in [2, 5, 10, 20, 35, 50, 75, 100, 150, 250, 400, 700] {
        as_format_4(&database);
        let mut migrator = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_migration_killed_at_any_moment_leaves_memory_whole",
            ])
            .env(MIGRATOR, data.path())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(millis));
        let _ = migrator.kill();
        migrator.wait().unwrap();

        let left = format_of(&database);
        assert!(left == 4 || left == latest, "{left}");
        stopped_before_the_end += u32::from(left == 4);
        finished += u32::from(left != 4);
        assert_eq!(shown_by(data.path()), shown, "killed after {millis} ms");
    }
    assert!(stopped_before_the_end > 0, "no kill came before the end");
    // Without this, a child that never migrated anything would pass.
    assert!(finished > 0, "no migration ran to its end");
}

#[test]
fn a_memory_in_use_is_not_deleted() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/p");
    let memory = Memory::open(data.path(), root).unwrap();
    assert!(matches!(
        Memory::forget(data.path(), root),
        Err(StoreError::InUse)
    ));
    let id = memory.project.id.clone();
    drop(memory);

    assert_eq!(Memory::forget(data.path(), root).unwrap().unwrap().id, id);
    assert!(!data.path().join("projects").join(&id).exists());
    assert!(Memory::kept(data.path(), root).unwrap().is_none());
    assert_ne!(Memory::open(data.path(), root).unwrap().project.id, id);
}

#[test]
fn a_forgotten_folder_stays_in_no_copy_of_an_older_registry() {
    let data = TempDir::new().unwrap();
    let root = Path::new("/made-up/forgotten-folder");
    drop(Memory::open(data.path(), root).unwrap());
    // As the registry was before deleting was possible.
    rusqlite::Connection::open(data.path().join("registry.db"))
        .unwrap()
        .execute_batch(
            "DROP TABLE forgotten; DROP TABLE moved; ALTER TABLE project DROP COLUMN dev;
             ALTER TABLE project DROP COLUMN ino; PRAGMA user_version = 1;",
        )
        .unwrap();

    Memory::forget(data.path(), root).unwrap().unwrap();

    for entry in fs::read_dir(data.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let content = fs::read(&path).unwrap();
            let name = b"forgotten-folder";
            assert!(
                !content.windows(name.len()).any(|w| w == name),
                "{}",
                path.display()
            );
        }
    }
}

#[test]
fn facts_say_what_differs_and_a_file_read_in_part_removes_nothing() {
    use rustcry_core::fact::{Fact, FactKind, FileFacts};

    let data = TempDir::new().unwrap();
    let mut memory = Memory::open(data.path(), Path::new("/made-up/facts")).unwrap();
    let path = RelPath::from_bytes("a.py");
    let file = |names: &[(&str, &str)], complete| FileFacts {
        path: path.clone(),
        sha256: "s".into(),
        complete,
        facts: names
            .iter()
            .map(|(name, block)| {
                let fact = Fact {
                    kind: FactKind::Function,
                    name: (*name).into(),
                    path: path.clone(),
                    line: 1,
                    end_line: 2,
                };
                (fact, (*block).into())
            })
            .collect(),
    };
    let told = |changes: Vec<rustcry_core::fact::FactChange>| {
        changes
            .into_iter()
            .map(|c| format!("{} {}", c.what, c.name))
            .collect::<Vec<_>>()
    };
    // The first reading has nothing to differ from.
    let first = file(&[("kept", "1"), ("edited", "1"), ("dropped", "1")], true);
    let changes = memory.replace_facts("m", "r", &[first], &[]).unwrap();
    assert!(changes.is_empty());

    let next = file(&[("kept", "1"), ("edited", "2"), ("new", "1")], true);
    let changes = memory.replace_facts("m", "r", &[next], &[]).unwrap();
    assert_eq!(
        told(changes),
        ["changed edited", "added new", "removed dropped"]
    );

    // Not read whole: what is missing may still be there.
    let cut = file(&[("kept", "1")], false);
    let changes = memory.replace_facts("m", "r", &[cut], &[]).unwrap();
    assert!(changes.is_empty());
    assert!(!memory.fact_sources("m").unwrap()[&path].complete);
    // Read whole again, what the part did not show was never new.
    let whole = file(&[("kept", "1"), ("edited", "2"), ("new", "1")], true);
    let changes = memory.replace_facts("m", "r", &[whole], &[]).unwrap();
    assert!(changes.is_empty(), "{:?}", told(changes));
    let cut = file(&[("kept", "1")], false);
    memory.replace_facts("m", "r", &[cut], &[]).unwrap();

    let changes = memory
        .replace_facts("m", "r", &[], std::slice::from_ref(&path))
        .unwrap();
    assert_eq!(told(changes), ["removed kept"]);
    assert!(memory.facts("m").unwrap().is_empty());
}

#[test]
fn a_folder_with_conversations_is_not_replaced_by_a_moved_memory() {
    let data = TempDir::new().unwrap();
    let here = TempDir::new().unwrap();
    let gone = here.path().join("gone");
    drop(Memory::open(data.path(), &gone).unwrap());
    let mut memory = Memory::open(data.path(), here.path()).unwrap();
    memory.start_talk(1).unwrap();
    drop(memory);
    let moved = Memory::move_to(data.path(), &gone, here.path(), true);
    assert!(matches!(moved, Err(rustcry_store::StoreError::HasOwnWork)));
}

#[test]
fn memory_left_readable_by_others_is_closed_again() {
    let data = TempDir::new().unwrap();
    Memory::open(data.path(), Path::new("/p")).unwrap();
    let projects = data.path().join("projects");
    let folder = fs::read_dir(projects)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let file = folder.join("project.db");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    Memory::open(data.path(), Path::new("/p")).unwrap();
    for path in [folder, file] {
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
    }
}
