//! What a folder contains, without any opinion about it.

use crate::path::RelPath;
use serde::Serialize;

/// The type of a directory entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// A regular file.
    File,
    /// A directory.
    Directory,
    /// A symbolic link. It is recorded and never followed.
    Symlink,
    /// A socket, pipe or device. It is never opened.
    Special,
}

impl EntryKind {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
            Self::Symlink => "symlink",
            Self::Special => "special",
        }
    }
}

/// How far the engine got with an entry. Every entry has exactly one status,
/// so nothing is silently left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Content read and fingerprinted.
    Read,
    /// Listed only: it belongs to a zone whose content is not analysed.
    Listed,
    /// Listed only: larger than the size limit.
    TooLarge,
    /// The operating system refused access, or the read failed.
    Unreadable,
    /// Not a regular file or directory, or a link.
    NotOpened,
    /// A directory on another file system or past the depth limit.
    NotEntered,
}

impl Status {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Listed => "listed",
            Self::TooLarge => "too_large",
            Self::Unreadable => "unreadable",
            Self::NotOpened => "not_opened",
            Self::NotEntered => "not_entered",
        }
    }
}

/// One entry of the project folder.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    /// Path relative to the project root.
    pub path: RelPath,
    /// Entry type.
    pub kind: EntryKind,
    /// Size in bytes, as reported by the file system.
    pub size: u64,
    /// SHA-256 of the content, in hexadecimal, when it was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// How far the engine got.
    pub status: Status,
    /// Language guessed from the name or first line. A guess, not a fact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Name of the zone rule that matched, such as third-party code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// The content is not text.
    pub binary: bool,
    /// The file has an execute bit.
    pub executable: bool,
    /// Where a symbolic link points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_target: Option<RelPath>,
}
