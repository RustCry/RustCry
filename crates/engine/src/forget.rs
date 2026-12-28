//! Deleting what is remembered of a folder.

use crate::{Engine, EngineError};
use rustcry_store::Memory;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// What was, or would be, deleted.
#[derive(Debug, Serialize)]
pub struct Forgetting {
    /// Path of the folder.
    pub root: String,
    /// Identifier of its memory.
    pub project: String,
    /// Times the folder was read.
    pub readings: u64,
    /// Times a tool ran on it.
    pub runs: u64,
    /// Goals, notes and other records.
    pub records: u64,
    /// Conversations with the AI.
    pub conversations: u64,
    /// False when the memory was damaged, and the counts say nothing.
    pub readable: bool,
    /// Whether it was deleted. Without the person's confirmation it is not.
    pub forgotten: bool,
}

impl Engine {
    /// Whether anything is remembered of a folder. The folder is not read and
    /// nothing is created.
    pub fn remembers(&self, path: &Path) -> Result<bool, EngineError> {
        let root = path
            .canonicalize()
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| PathBuf::from(path));
        Ok(Memory::kept(&self.data, &root)?.is_some())
    }

    /// Deletes what is remembered of a folder, only when `confirmed`. The folder
    /// may be gone already. Nothing in it is touched.
    pub fn forget(&self, path: &Path, confirmed: bool) -> Result<Forgetting, EngineError> {
        let root = path
            .canonicalize()
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| PathBuf::from(path));
        let kept = if confirmed {
            Memory::forget(&self.data, &root)?
        } else {
            Memory::kept(&self.data, &root)?
        };
        let kept = kept.ok_or(EngineError::NothingRemembered)?;
        Ok(Forgetting {
            root: root.to_string_lossy().into_owned(),
            project: kept.id,
            readings: kept.readings,
            runs: kept.runs,
            records: kept.records,
            conversations: kept.conversations,
            readable: kept.readable,
            forgotten: confirmed,
        })
    }
}

/// What moving a memory to the folder it is now would do, or did.
#[derive(Debug, Serialize)]
pub struct Moving {
    /// Where the folder was.
    pub from: String,
    /// Where it is.
    pub to: String,
    /// Times it was read before.
    pub readings: u64,
    /// Times a tool ran on it.
    pub runs: u64,
    /// Goals, notes and other records.
    pub records: u64,
    /// Conversations with the AI.
    pub conversations: u64,
    /// Readings of the new folder that the older memory takes the place of.
    pub replaced_readings: u64,
    /// Whether it was done. Without the person's confirmation it is not.
    pub done: bool,
}

impl Engine {
    /// Takes the memory of the folder that was at `from` to the one at `to`,
    /// only when `confirmed`. Nothing in either folder is touched.
    pub fn move_memory(
        &self,
        from: &Path,
        to: &Path,
        confirmed: bool,
    ) -> Result<Moving, EngineError> {
        let to = to
            .canonicalize()
            .ok()
            .filter(|t| t.is_dir())
            .ok_or_else(|| EngineError::NotAFolder(to.to_path_buf()))?;
        let from = std::path::absolute(from).unwrap_or_else(|_| PathBuf::from(from));
        let found = Memory::move_to(&self.data, &from, &to, confirmed)?
            .ok_or(EngineError::NothingRemembered)?;
        Ok(Moving {
            from: from.to_string_lossy().into_owned(),
            to: to.to_string_lossy().into_owned(),
            readings: found.kept.readings,
            runs: found.kept.runs,
            records: found.kept.records,
            conversations: found.kept.conversations,
            replaced_readings: found.replaced_readings,
            done: confirmed,
        })
    }
}
