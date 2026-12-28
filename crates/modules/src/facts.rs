//! Running a module that reads how a project is made, not what is wrong in it.

use crate::{
    Module,
    anchor::Lines,
    run::{RunError, ended_well, in_room},
    sarif,
};
use rustcry_core::{
    fact::{Fact, FactKind, FileFacts},
    inventory::Entry,
    path::RelPath,
    text::redact,
};
use rustcry_rooms::Podman;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    os::unix::ffi::OsStrExt,
    path::Path,
};

/// Longest name kept: it is text of the project.
const NAME_CHARS: usize = 200;

/// What a module read.
#[derive(Debug)]
pub struct FactsRun {
    /// Every file it was given, with what it states.
    pub files: Vec<FileFacts>,
    /// Files of the project it was not given, counted by reason.
    pub why_left_out: Vec<String>,
    /// Why this does not cover everything it was given.
    pub incomplete: Vec<String>,
}

/// The kind a rule name stands for: `function-x` reads functions.
fn kind_of(rule: &str) -> Option<FactKind> {
    let name = rule.rsplit('.').next()?;
    FactKind::from_name(name.split('-').next()?)
}

/// Runs `module` on a controlled copy of the files in `entries`.
pub fn read_facts(
    podman: &Podman,
    module: &Module,
    root: &Path,
    entries: &[Entry],
    data: &Path,
    key: &[u8],
) -> Result<FactsRun, RunError> {
    let ran = in_room(podman, module, root, entries, data)?;
    ended_well(module, &ran.outcome)?;
    let report = sarif::places(&ran.outcome.stdout, &ran.staged.hashes, &ran.staged.renamed)?;
    // Without saying which files, nothing it read can be taken as whole.
    let whole = !report.unfinished;

    let mut by_file: BTreeMap<RelPath, Vec<sarif::Place>> = BTreeMap::new();
    for place in report.places {
        by_file.entry(place.path.clone()).or_default().push(place);
    }
    let copies: BTreeMap<&RelPath, &RelPath> = ran
        .staged
        .renamed
        .iter()
        .map(|(copy, original)| (original, copy))
        .collect();
    let mut files = Vec::new();
    for (path, sha256) in &ran.staged.hashes {
        let mut facts = Vec::new();
        let places = by_file.remove(path).unwrap_or_default();
        let name = copies.get(path).copied().unwrap_or(path);
        let content = if places.is_empty() {
            Vec::new()
        } else {
            fs::read(ran.files.join(OsStr::from_bytes(name.as_bytes())))?
        };
        let lines = Lines::of(&content);
        let mut seen = BTreeSet::new();
        for place in places {
            let Some(kind) = kind_of(&place.rule) else {
                continue;
            };
            // A name can be the text of an address, password and all.
            let name: String = redact(&place.message).chars().take(NAME_CHARS).collect();
            // Two patterns can see the same thing.
            if name.is_empty() || !seen.insert((kind, name.clone(), place.line)) {
                continue;
            }
            let block = lines.block(place.line, place.end_line, key);
            facts.push((
                Fact {
                    kind,
                    name,
                    path: path.clone(),
                    line: place.line,
                    end_line: place.end_line,
                },
                block,
            ));
        }
        files.push(FileFacts {
            path: path.clone(),
            sha256: sha256.clone(),
            complete: whole && !report.troubled.contains(path),
            facts,
        });
    }
    let mut incomplete = report.incomplete;
    if !report.troubled.is_empty() {
        incomplete.push(format!(
            "{} file(s) could not be read whole",
            report.troubled.len()
        ));
    }
    Ok(FactsRun {
        files,
        why_left_out: ran
            .staged
            .left_out
            .iter()
            .map(|(why, n)| format!("{n} {why}"))
            .collect(),
        incomplete,
    })
}
