//! Private working folders, and cleaning up after a process that died.
//!
//! A run keeps a locked file in its folder while it lives. The system drops the
//! lock when the process ends, however it ends, so a folder that can be locked
//! belongs to nobody: its room is removed and its copy of the project deleted.

use rustcry_rooms::{Podman, new_name};
use std::{
    fs::{self, File},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

const LOCK: &str = "lock";
const ROOM: &str = "room";
/// Age after which a folder that was never set up is removed.
const UNFINISHED: Duration = Duration::from_secs(3600);

fn private_dir(path: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// Creates a file only its owner can read.
pub(crate) fn private_file(path: &Path) -> std::io::Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
}

/// A folder that is removed when the run ends.
pub(crate) struct Workspace {
    pub path: PathBuf,
    /// Name of the only room this run may start.
    pub room: String,
    _lock: File,
}

impl Workspace {
    pub fn create(parent: &Path) -> std::io::Result<Self> {
        private_dir(parent)?;
        let room = new_name();
        let id = uuid::Uuid::new_v4().simple().to_string();
        // Set up under another name, so a cleanup never sees it half made.
        let new = parent.join(format!("new-{id}"));
        fs::DirBuilder::new().mode(0o700).create(&new)?;
        let lock = private_file(&new.join(LOCK))?;
        lock.lock()?;
        fs::write(new.join(ROOM), &room)?;
        let path = parent.join(id);
        fs::rename(&new, &path)?;
        Ok(Self {
            path,
            room,
            _lock: lock,
        })
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Nothing to do if it fails: the folder stays private and the next
        // cleanup tries again.
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Removes what dead runs left in `parent`. Returns how many folders.
pub(crate) fn cleanup(parent: &Path, podman: Option<&Podman>) -> u64 {
    let Ok(entries) = fs::read_dir(parent) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with("new-") {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > UNFINISHED));
            if old && fs::remove_dir_all(&path).is_ok() {
                removed += 1;
            }
            continue;
        }
        let Ok(lock) = File::options().read(true).write(true).open(path.join(LOCK)) else {
            continue;
        };
        if lock.try_lock().is_err() {
            continue; // Its run is alive.
        }
        // The folder holds the only record of the room's name: while the room
        // may still be there, both stay for the next time.
        match fs::read_to_string(path.join(ROOM)) {
            Ok(room) if !podman.is_some_and(|p| p.remove(room.trim())) => continue,
            Ok(_) => {}
            // No name was written, so no room was made.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => continue,
        }
        if fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_of_dead_runs_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let alive = Workspace::create(dir.path()).unwrap();
        fs::write(alive.path.join("copy"), "data").unwrap();
        // A run that died: its folder stays, without anyone holding the lock.
        let dead = dir.path().join("dead");
        fs::create_dir(&dead).unwrap();
        fs::write(dead.join(LOCK), "").unwrap();
        fs::write(dead.join("copy"), "data").unwrap();

        assert_eq!(cleanup(dir.path(), None), 1);
        assert!(!dead.exists());
        assert!(alive.path.join("copy").exists());
        assert_eq!(cleanup(dir.path(), None), 0, "cleaning twice is harmless");

        // With nothing to ask whether its room is gone, the name is kept.
        let unsure = dir.path().join("unsure");
        fs::create_dir(&unsure).unwrap();
        fs::write(unsure.join(LOCK), "").unwrap();
        fs::write(unsure.join(ROOM), "rustcry-made-up").unwrap();
        assert_eq!(cleanup(dir.path(), None), 0);
        assert!(unsure.join(ROOM).exists());

        let path = alive.path.clone();
        drop(alive);
        assert!(!path.exists());
    }
}
