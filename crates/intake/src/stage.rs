//! A controlled copy of a project, which is all an external tool gets to see.
//!
//! Only regular files that were read are copied. Links, pipes and devices never
//! reach the copy. Files a tool would obey, or would skip on its own because of
//! their name, are renamed so that they are still examined. The copy is
//! fingerprinted while it is written: results belong to what was copied, even
//! if the project changes afterwards.

use crate::walk;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use rustcry_core::{
    inventory::{Entry, EntryKind, Status},
    path::RelPath,
    text::hex,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::{Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
};

/// Added to the name of a file the tool must not recognise.
const SUFFIX: &str = ".rustcry-renamed";

/// Where a file goes when its own place or name cannot be used in the copy.
const FLAT: &str = "rustcry-flat";

/// Longest file name and path that the system takes, in bytes.
const NAME_MAX: usize = 255;
const PATH_MAX: usize = 4_095;

/// What a tool would otherwise do with the project.
#[derive(Clone, Copy, Debug, Default)]
pub struct Handling<'a> {
    /// Names of files the tool would obey, such as its settings. Renaming them
    /// is reported.
    pub obeys: &'a [String],
    /// Names of files the tool skips on its own, or whole paths when the
    /// pattern has a `/`.
    pub skips: &'a [String],
    /// Comments the tool would obey.
    pub markers: &'a [String],
    /// Files above this size are not given to the tool and count as left out.
    pub max_file_bytes: Option<u64>,
    /// The copy stops growing here. Without it, at what a listing may read: the
    /// files can have grown since they were listed.
    pub max_total_bytes: Option<u64>,
}

/// What the copy holds and what was left out of it.
#[derive(Debug, Default)]
pub struct Staged {
    /// Files copied.
    pub files: u64,
    /// Files of the project that are not in the copy, by reason.
    pub left_out: BTreeMap<&'static str, u64>,
    /// Files whose content differs from when the folder was listed. The copy
    /// holds what they became.
    pub changed: u64,
    /// Settings files that were renamed so they cannot be obeyed.
    pub neutralized: Vec<RelPath>,
    /// Files holding a comment that asks the tool to look away, with the
    /// comment found.
    pub marked: Vec<(RelPath, String)>,
    /// Fingerprint of each file as copied.
    pub hashes: BTreeMap<RelPath, String>,
    /// Renamed files: the name in the copy and the name in the project.
    pub renamed: BTreeMap<RelPath, RelPath>,
}

impl Staged {
    /// Files of the project that are not in the copy.
    pub fn missing(&self) -> u64 {
        self.left_out.values().sum()
    }

    fn leave_out(&mut self, why: &'static str) {
        *self.left_out.entry(why).or_default() += 1;
    }

    /// Fingerprint of everything that was copied.
    pub fn digest(&self) -> String {
        digest_of(self.hashes.iter().map(|(path, sha)| (path, sha.as_str())))
    }
}

/// Fingerprint of what a tool would be given if the project were copied now.
pub fn input_digest(entries: &[Entry]) -> String {
    let files: BTreeMap<&RelPath, &str> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && e.status == Status::Read)
        .map(|e| (&e.path, e.sha256.as_deref().unwrap_or_default()))
        .collect();
    digest_of(files.into_iter())
}

fn digest_of<'a>(files: impl Iterator<Item = (&'a RelPath, &'a str)>) -> String {
    let mut hasher = Sha256::new();
    for (path, sha) in files {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(sha);
        hasher.update([0]);
    }
    hex(&hasher.finalize())
}

fn name_set(patterns: &[String]) -> std::io::Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(pattern)
            .case_insensitive(true)
            .build()
            .map_err(std::io::Error::other)?;
        set.add(glob);
    }
    set.build().map_err(std::io::Error::other)
}

/// Copies into `destination`, which must not exist yet.
pub fn stage(
    root: &Path,
    entries: &[Entry],
    destination: &Path,
    handling: Handling<'_>,
) -> std::io::Result<Staged> {
    let obeys = name_set(handling.obeys)?;
    let (places, names): (Vec<String>, Vec<String>) = handling
        .skips
        .iter()
        .cloned()
        .partition(|pattern| pattern.contains('/'));
    let skips = name_set(&names)?;
    let skipped_places = name_set(&places)?;
    let mut staged = Staged::default();
    let mut taken: BTreeSet<RelPath> = entries.iter().map(|e| e.path.clone()).collect();
    let total_limit = handling
        .max_total_bytes
        .unwrap_or(walk::Limits::default().max_read_bytes);
    let mut total = 0_u64;
    make_dir(destination)?;
    for entry in entries.iter().filter(|e| e.kind == EntryKind::File) {
        let limit = handling
            .max_file_bytes
            .unwrap_or(u64::MAX)
            .min(walk::Limits::default().max_file_bytes);
        if entry.status != Status::Read {
            staged.leave_out(match entry.zone {
                Some(_) => "in folders of libraries or tools, which are not looked into",
                None => "not read when the folder was listed",
            });
            continue;
        }
        if entry.size > limit {
            staged.leave_out(TOO_LARGE);
            continue;
        }
        // One byte past the limit shows that the file grew, and it is then left
        // out rather than cut.
        let read = || {
            let mut content = Vec::new();
            walk::open_inside(root, entry.path.as_bytes())?
                .take(limit + 1)
                .read_to_end(&mut content)?;
            Ok(content)
        };
        let (content, changed) = match settled(read, entry.sha256.as_deref()) {
            Ok(read) => read,
            Err(why) => {
                staged.leave_out(why);
                continue;
            }
        };
        if content.len() as u64 > limit {
            staged.leave_out(TOO_LARGE);
            continue;
        }
        let after = total.saturating_add(content.len() as u64);
        if after > total_limit {
            staged.leave_out("past the total size limit of the copy");
            continue;
        }
        total = after;
        staged.changed += u64::from(changed);
        let name = OsStr::from_bytes(entry.path.name());
        let obeyed = obeys.is_match(name);
        let mut relative = entry.path.clone();
        // A suffix would keep the old name inside the new one, and some of the
        // tools' own lists match a name anywhere in a path.
        if obeyed
            || skips.is_match(name)
            || skipped_places.is_match(OsStr::from_bytes(entry.path.as_bytes()))
        {
            relative = flat_name(&mut taken);
        }
        // A project can hold names and folders deeper than the copy can take.
        let length = destination.as_os_str().len() + 1 + relative.as_bytes().len();
        if relative.name().len() > NAME_MAX || length > PATH_MAX {
            relative = flat_name(&mut taken);
        }
        // One file that cannot be written must not leave the whole project
        // unexamined.
        if write(destination, &relative, &content).is_err() {
            staged.leave_out("could not be written into the copy");
            continue;
        }
        if relative != entry.path {
            staged.renamed.insert(relative, entry.path.clone());
            if obeyed {
                staged.neutralized.push(entry.path.clone());
            }
        }
        for marker in handling.markers {
            if content
                .windows(marker.len().max(1))
                .any(|w| w == marker.as_bytes())
            {
                staged.marked.push((entry.path.clone(), marker.clone()));
            }
        }
        staged
            .hashes
            .insert(entry.path.clone(), hex(&Sha256::digest(&content)));
        staged.files += 1;
    }
    Ok(staged)
}

fn write(destination: &Path, relative: &RelPath, content: &[u8]) -> std::io::Result<()> {
    let target = destination.join(OsStr::from_bytes(relative.as_bytes()));
    if let Some(parent) = target.parent() {
        make_dirs(destination, parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&target)?;
    file.write_all(content)?;
    // The tool runs as another user, whatever the umask is.
    file.set_permissions(fs::Permissions::from_mode(0o644))
}

/// A short name no file of the project has, apart from the rest of the copy.
fn flat_name(taken: &mut BTreeSet<RelPath>) -> RelPath {
    let mut number = 1_u32;
    loop {
        let name = RelPath::from_bytes(format!("{FLAT}/{number}{SUFFIX}").into_bytes());
        if taken.insert(name.clone()) {
            return name;
        }
        number += 1;
    }
}

const TOO_LARGE: &str = "larger than the size limit";

/// The content of a file that may have changed since it was listed with the
/// fingerprint `listed`, and whether it did. A changed file is read once more:
/// if it is still moving there is no version of it to speak of.
fn settled(
    mut read: impl FnMut() -> std::io::Result<Vec<u8>>,
    listed: Option<&str>,
) -> Result<(Vec<u8>, bool), &'static str> {
    let mut read = || read().map_err(|_| "could not be opened again");
    let content = read()?;
    if Some(hex(&Sha256::digest(&content)).as_str()) == listed {
        return Ok((content, false));
    }
    if read()? != content {
        return Err("changing while it was copied");
    }
    Ok((content, true))
}

fn make_dir(path: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new().mode(0o755).create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

fn make_dirs(base: &Path, path: &Path) -> std::io::Result<()> {
    if path == base || path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        make_dirs(base, parent)?;
    }
    make_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_keeps_changing_is_not_taken() {
        let listed = hex(&Sha256::digest(b"a"));
        let versions = |all: &[&str]| {
            let mut all: Vec<Vec<u8>> = all.iter().rev().map(|v| v.as_bytes().to_vec()).collect();
            move || Ok(all.pop().unwrap_or_default())
        };
        assert_eq!(
            settled(versions(&["a"]), Some(&listed)),
            Ok((b"a".to_vec(), false))
        );
        assert_eq!(
            settled(versions(&["b", "b"]), Some(&listed)),
            Ok((b"b".to_vec(), true))
        );
        assert!(settled(versions(&["b", "c"]), Some(&listed)).is_err());
        assert!(settled(|| Err(std::io::ErrorKind::NotFound.into()), Some(&listed)).is_err());
    }
}
