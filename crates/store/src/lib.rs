//! Where the engine keeps what it knows. Never inside the analysed folder.
//!
//! One small registry maps folders to project identifiers, and each project has
//! its own database, so that the memory of one project can be moved or deleted
//! without touching the others.

mod checks;
mod decisions;
mod facts;
mod memory;
mod notes;
mod opinions;
mod outline;
mod seen;
pub use opinions::StoredOpinion;
mod talks;

pub use checks::{Check, Decision, FindingChanges, Mark, Reported, Started, detail};
pub use decisions::{DecisionText, Refused, Ruling, StoredDecision};
pub use facts::FactSource;
pub use memory::{Kept, Memory, Move, Project, Reading, Ticket};
pub use notes::{Differences, Record};
pub use outline::{database_outline, is_database};
pub use talks::{Message, Talk};

use std::{env, path::PathBuf};

/// Environment variable that replaces the data folder.
pub const HOME_VARIABLE: &str = "RUSTCRY_HOME";

/// Why memory could not be used.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Neither the override nor a home folder is set to an absolute path.
    #[error("no data folder: set {HOME_VARIABLE} to an absolute path")]
    NoDataFolder,
    /// The data folder could not be created or read.
    #[error("cannot use the data folder: {0}")]
    Io(#[from] std::io::Error),
    /// The database failed.
    #[error("memory database: {0}")]
    Database(#[from] rusqlite::Error),
    /// The folder whose memory was asked to move is still where it was.
    #[error("that folder is still there; its memory stays with it")]
    StillThere,
    /// Moving a memory there would lose what that folder already has.
    #[error(
        "this folder already has its own notes, tool results or conversations; joining two memories is not supported"
    )]
    HasOwnWork,
    /// Another session has this memory open.
    #[error("another session is using this memory; try again when it ends")]
    InUse,
    /// The database was written by a newer engine and is left untouched.
    #[error(
        "memory was written by a newer version of the engine (format {found}, supported {supported})"
    )]
    TooNew {
        /// Format found in the file.
        found: i64,
        /// Newest format this engine knows.
        supported: i64,
    },
}

/// The engine's data folder: `$RUSTCRY_HOME`, else `$XDG_DATA_HOME/rustcry`,
/// else `~/.local/share/rustcry`. Relative values are never used, so that a
/// project cannot become the data folder. One in `RUSTCRY_HOME` is refused:
/// who set it must not find the usual memory written in its place.
pub fn data_dir() -> Result<PathBuf, StoreError> {
    let absolute = |name: &str| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let asked = env::var_os(HOME_VARIABLE).filter(|v| !v.is_empty());
    if asked.is_some_and(|v| !std::path::Path::new(&v).is_absolute()) {
        return Err(StoreError::NoDataFolder);
    }
    absolute(HOME_VARIABLE)
        .or_else(|| absolute("XDG_DATA_HOME").map(|p| p.join("rustcry")))
        .or_else(|| absolute("HOME").map(|p| p.join(".local/share/rustcry")))
        .ok_or(StoreError::NoDataFolder)
}
