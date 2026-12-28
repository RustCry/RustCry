//! Building the inventory of a folder.

use crate::{
    IntakeError, autorun, declared,
    rules::{Format, Language, RuleSet, ZoneContent},
    walk::{self, BlockedBy, Found, Limits},
};
use rustcry_core::{
    inventory::{Entry, EntryKind, Status},
    map::{Declared, Part},
    path::RelPath,
    report::{AutoRun, Limit, OpenReport, Trigger},
    resolve::ResolveRule,
    text::hex,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    io::Read,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

/// Largest file parsed by an auto-run rule.
const RULE_FILE_BYTES: u64 = 1 << 20;
/// Most bytes kept in memory for auto-run rules.
const RULE_TOTAL_BYTES: usize = 64 << 20;
/// Bytes inspected to decide whether a file is text.
const SNIFF_BYTES: usize = 8000;

/// The result of [`open`].
#[derive(Debug)]
pub struct Opened {
    /// The folder, resolved.
    pub root: PathBuf,
    /// Every entry seen, in path order.
    pub entries: Vec<Entry>,
    /// The summary.
    pub report: OpenReport,
    /// What the settings files of the project declare.
    pub declarations: Vec<Declared>,
    /// Settings files of that kind that could not be read.
    pub undeclared: Vec<RelPath>,
    /// How the files name what they use, from the packs.
    pub resolve: Vec<ResolveRule>,
    /// Parts of the project recognised by the packs.
    pub parts: Vec<Part>,
}

/// A file that some auto-run rule asked about.
struct Candidate {
    path: RelPath,
    rules: Vec<usize>,
    content: Option<Vec<u8>>,
}

/// Reads the folder at `root` without executing anything in it.
///
/// `engine_data` is the engine's own folder, left out if it lies inside.
pub fn open(
    root: &Path,
    rules: &RuleSet,
    limits: &Limits,
    engine_data: Option<&Path>,
) -> Result<Opened, IntakeError> {
    let root = root
        .canonicalize()
        .map_err(|_| IntakeError::NotADirectory(root.to_owned()))?;
    if !root.is_dir() {
        return Err(IntakeError::NotADirectory(root));
    }
    let skip = engine_data
        .and_then(|d| std::fs::metadata(d).ok())
        .map(|m| (m.dev(), m.ino()));

    let mut entries: Vec<Entry> = Vec::new();
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut declarations: Vec<Declared> = Vec::new();
    let mut undeclared: Vec<RelPath> = Vec::new();
    let mut read_total = 0_u64;
    let mut kept_total = 0_usize;
    let mut extra_limits: BTreeSet<&'static str> = BTreeSet::new();
    let mut blocked: Vec<(RelPath, BlockedBy)> = Vec::new();

    let mut visit = |found: Found<'_>| {
        let path = Path::new(OsStr::from_bytes(found.path.as_bytes()));
        let zone = rules.zones.iter().find(|z| z.matches(path));
        let listed_only = zone.is_some_and(|z| z.content == ZoneContent::List);
        let size = u64::try_from(found.stat.st_size).unwrap_or(0);
        let mut entry = Entry {
            path: found.path.clone(),
            kind: found.kind,
            size,
            sha256: None,
            status: match found.kind {
                EntryKind::File if listed_only => Status::Listed,
                EntryKind::File => Status::Unreadable,
                EntryKind::Directory => Status::Listed,
                EntryKind::Symlink | EntryKind::Special => Status::NotOpened,
            },
            language: None,
            zone: zone.map(|z| z.name.clone()),
            binary: false,
            executable: found.kind == EntryKind::File && found.stat.st_mode & 0o111 != 0,
            link_target: found.link_target,
        };

        // Which auto-run rules care about this file or link.
        let wanted: Vec<usize> = rules
            .autorun
            .iter()
            .enumerate()
            .filter(|(_, r)| entry.kind != EntryKind::Directory && (!listed_only || r.everywhere))
            .filter(|(_, r)| r.files.is_match(path))
            .filter(|(_, r)| {
                let name = found.path.name();
                r.exclude_suffix
                    .as_ref()
                    .is_none_or(|s| !name.ends_with(s.as_bytes()))
            })
            .map(|(i, _)| i)
            .collect();

        // Settings of third-party and generated code are not the project's.
        let manifests: Vec<usize> = rules
            .manifests
            .iter()
            .enumerate()
            .filter(|_| entry.kind == EntryKind::File && zone.is_none())
            .filter(|(_, r)| r.files.is_match(path))
            .map(|(i, _)| i)
            .collect();

        let mut content = None;
        if entry.kind == EntryKind::File {
            entry.language =
                guess_by_name(&rules.languages, found.path.name()).map(|l| l.name.clone());
            let needed = !manifests.is_empty()
                || wanted.iter().any(|i| {
                    rules
                        .autorun
                        .get(*i)
                        .is_some_and(|r| r.format != Format::Exists)
                });
            if !listed_only || needed {
                if size > limits.max_file_bytes {
                    entry.status = Status::TooLarge;
                } else if read_total.saturating_add(size) > limits.max_read_bytes {
                    entry.status = Status::Listed;
                    extra_limits.insert("max_read_bytes");
                } else {
                    let keep = needed && size <= RULE_FILE_BYTES && kept_total < RULE_TOTAL_BYTES;
                    match walk::open_file(found.parent, found.name)
                        .and_then(|f| read(f, limits, keep))
                    {
                        Ok(data) => {
                            read_total = read_total.saturating_add(data.len);
                            entry.status = Status::Read;
                            entry.sha256 = Some(data.sha256);
                            entry.binary = data.head.contains(&0);
                            if entry.language.is_none() && !entry.binary {
                                entry.language = guess_by_first_line(&rules.languages, &data.head)
                                    .map(|l| l.name.clone());
                            }
                            content = data.content;
                            kept_total += content.as_ref().map_or(0, Vec::len);
                        }
                        Err(_) => entry.status = Status::Unreadable,
                    }
                }
            }
        }
        for rule in manifests.iter().filter_map(|i| rules.manifests.get(*i)) {
            match content
                .as_deref()
                .and_then(|c| declared::read(rule, &found.path, c))
            {
                Some((read, whole)) => {
                    declarations.extend(read);
                    if !whole {
                        undeclared.push(found.path.clone());
                    }
                }
                None => undeclared.push(found.path.clone()),
            }
        }
        if !wanted.is_empty() {
            candidates.push(Candidate {
                path: found.path,
                rules: wanted,
                content,
            });
        }
        entries.push(entry);
    };
    let walked = walk::walk(&root, limits, skip, &mut visit, &mut |path, why| {
        blocked.push((path.clone(), why))
    })
    .map_err(|source| IntakeError::Root {
        path: root.clone(),
        source,
    })?;

    let mut report_limits = walked.limits;
    report_limits.extend(extra_limits.into_iter().map(|what| Limit {
        what: what.into(),
        detail: "the read budget ran out; some files were only listed".into(),
    }));
    mark_blocked(&mut entries, &blocked, &mut report_limits);
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let autorun = find_autorun(rules, &candidates, &entries);
    let report = summarise(&entries, autorun, report_limits);
    let parts = find_parts(rules, &entries);
    declarations.sort();
    declarations.dedup();
    undeclared.sort();
    undeclared.dedup();
    Ok(Opened {
        root,
        entries,
        report,
        parts,
        declarations,
        undeclared,
        resolve: rules.resolve.clone(),
    })
}

/// Files of the project itself that a pack recognises.
fn find_parts(rules: &RuleSet, entries: &[Entry]) -> Vec<Part> {
    let mut parts = Vec::new();
    for entry in entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && e.zone.is_none())
    {
        let path = Path::new(OsStr::from_bytes(entry.path.as_bytes()));
        parts.extend(
            rules
                .parts
                .iter()
                .filter(|r| r.files.is_match(path))
                .map(|r| Part {
                    kind: r.kind.clone(),
                    label: r.label.clone(),
                    path: entry.path.clone(),
                }),
        );
    }
    parts
}

fn mark_blocked(entries: &mut [Entry], blocked: &[(RelPath, BlockedBy)], limits: &mut Vec<Limit>) {
    let mut reasons = BTreeMap::new();
    for (path, why) in blocked {
        if let Some(entry) = entries.iter_mut().find(|e| e.path == *path) {
            entry.status = Status::NotEntered;
        }
        let (what, detail) = match why {
            BlockedBy::Access if path.as_bytes().is_empty() => (
                "unreadable_root",
                "the folder lists names that cannot be inspected",
            ),
            BlockedBy::Access => ("unreadable_folder", "a folder could not be read"),
            BlockedBy::Depth => ("max_depth", "a folder is too deep to enter"),
            BlockedBy::OtherFileSystem => ("other_file_system", "a mounted folder was not entered"),
        };
        reasons
            .entry(what)
            .or_insert_with(|| format!("{detail}: {}", path.escaped()));
    }
    limits.extend(reasons.into_iter().map(|(what, detail)| Limit {
        what: what.into(),
        detail,
    }));
}

fn find_autorun(rules: &RuleSet, candidates: &[Candidate], entries: &[Entry]) -> Vec<AutoRun> {
    let paths: BTreeSet<&RelPath> = entries.iter().map(|e| &e.path).collect();
    let mut found = Vec::new();
    for candidate in candidates {
        for rule in candidate.rules.iter().filter_map(|i| rules.autorun.get(*i)) {
            if let Some(sibling) = &rule.requires_sibling
                && !paths.contains(&sibling_of(&candidate.path, sibling))
            {
                continue;
            }
            found.extend(autorun::evaluate(
                rule,
                &candidate.path,
                candidate.content.as_deref(),
            ));
        }
    }
    // A link in place of a folder that rules look into hides what is behind it.
    for entry in entries.iter().filter(|e| e.kind == EntryKind::Symlink) {
        let name = String::from_utf8_lossy(entry.path.name());
        let place = Path::new(OsStr::from_bytes(entry.path.as_bytes()));
        if rules.sensitive_dirs.contains(name.as_ref())
            || rules.sensitive_places.iter().any(|p| p.is_match(place))
        {
            found.push(AutoRun {
                rule: "link.sensitive-folder".into(),
                trigger: Trigger::Open,
                path: entry.path.clone(),
                title:
                    "A link stands where settings that start programs live; check where it points"
                        .into(),
                command: entry
                    .link_target
                    .as_ref()
                    .map(|t| rustcry_core::text::redact(&t.escaped())),
                unparsed: true,
            });
        }
    }
    found.sort_by(|a, b| {
        (a.trigger, &a.path, &a.rule, &a.command).cmp(&(b.trigger, &b.path, &b.rule, &b.command))
    });
    found
}

fn sibling_of(path: &RelPath, name: &str) -> RelPath {
    let bytes = path.as_bytes();
    let parent = bytes
        .iter()
        .rposition(|b| *b == b'/')
        .and_then(|at| bytes.get(..at))
        .unwrap_or_default();
    RelPath::from_bytes(parent).join(name.as_bytes())
}

struct Data {
    len: u64,
    sha256: String,
    head: Vec<u8>,
    content: Option<Vec<u8>>,
}

/// Hashes a file in one pass. Reading stops at the size limit even if the file
/// grows while it is read.
fn read(file: std::fs::File, limits: &Limits, keep: bool) -> std::io::Result<Data> {
    let mut reader = file.take(limits.max_file_bytes.saturating_add(1));
    let mut hasher = Sha256::new();
    let mut head = Vec::new();
    let mut content = keep.then(Vec::new);
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut len = 0_u64;
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        len += n as u64;
        if len > limits.max_file_bytes {
            return Err(std::io::Error::other("file grew past the limit"));
        }
        let chunk = buffer.get(..n).unwrap_or_default();
        hasher.update(chunk);
        let room = SNIFF_BYTES.saturating_sub(head.len());
        head.extend_from_slice(chunk.get(..room.min(n)).unwrap_or_default());
        if let Some(content) = &mut content {
            content.extend_from_slice(chunk);
        }
    }
    let sha256 = hex(&hasher.finalize());
    Ok(Data {
        len,
        sha256,
        head,
        content,
    })
}

fn guess_by_name<'a>(languages: &'a [Language], name: &[u8]) -> Option<&'a Language> {
    let name = std::str::from_utf8(name).ok()?;
    let extension = name
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, e)| e.to_ascii_lowercase());
    languages
        .iter()
        .find(|l| l.filenames.iter().any(|f| f == name))
        .or_else(|| extension.and_then(|e| languages.iter().find(|l| l.extensions.contains(&e))))
}

fn guess_by_first_line<'a>(languages: &'a [Language], head: &[u8]) -> Option<&'a Language> {
    let line = head.split(|b| *b == b'\n').next()?.strip_prefix(b"#!")?;
    let words = std::str::from_utf8(line).ok()?.split_whitespace();
    // `#!/usr/bin/env name` or `#!/bin/name`.
    let program = words
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .find(|w| *w != "env" && !w.starts_with('-') && !w.contains('='))?;
    let program = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    languages
        .iter()
        .find(|l| l.interpreters.iter().any(|i| i == program))
}

fn summarise(entries: &[Entry], autorun: Vec<AutoRun>, limits: Vec<Limit>) -> OpenReport {
    let mut report = OpenReport {
        autorun,
        limits,
        ..OpenReport::default()
    };
    let totals = &mut report.totals;
    for entry in entries {
        totals.entries += 1;
        match entry.kind {
            EntryKind::File => {
                totals.files += 1;
                totals.bytes = totals.bytes.saturating_add(entry.size);
            }
            EntryKind::Directory => totals.directories += 1,
            EntryKind::Symlink => totals.symlinks += 1,
            EntryKind::Special => totals.special += 1,
        }
        *totals.by_status.entry(entry.status).or_default() += 1;
        if let Some(zone) = &entry.zone {
            *report.zones.entry(zone.clone()).or_default() += 1;
        } else if let Some(language) = &entry.language {
            *report.languages.entry(language.clone()).or_default() += 1;
        }
    }
    report
}
