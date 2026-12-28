//! Reads a project folder as data.
//!
//! Nothing inside the folder is ever executed, not even version control: the
//! configuration of a project can start programs. Symbolic links are recorded
//! and never followed. What can be learned about a technology comes from rule
//! packs, not from this code.

mod autorun;
mod declared;
mod gitconfig;
mod inventory;
mod jsonc;
pub mod rules;
mod stage;
mod walk;

pub use inventory::{Opened, open};
pub use stage::{Handling, Staged, input_digest, stage};
pub use walk::{Limits, read_inside};

use std::path::PathBuf;

/// Why a folder could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum IntakeError {
    /// The path is missing or is not a directory.
    #[error("not a directory: {0}")]
    NotADirectory(PathBuf),
    /// The root folder itself could not be read.
    #[error("cannot read {path}: {source}")]
    Root {
        /// The folder.
        path: PathBuf,
        /// The system error.
        source: std::io::Error,
    },
}
