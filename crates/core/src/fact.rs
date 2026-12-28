//! What a project is made of, as read from its files. Facts are not flaws.

use crate::path::RelPath;
use serde::Serialize;

/// What a fact is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    /// A function or method.
    Function,
    /// A class or module of a language.
    Class,
    /// A structure, interface or trait.
    Type,
    /// Something a file says it uses.
    Import,
}

impl FactKind {
    /// Every kind, in the order they are listed.
    pub const ALL: [Self; 4] = [Self::Function, Self::Class, Self::Type, Self::Import];

    /// The name used in JSON, in rule names and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Class => "class",
            Self::Type => "type",
            Self::Import => "import",
        }
    }

    /// Reads that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == name)
    }
}

/// Something a file states. It is written there; what it means is not claimed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fact {
    /// What it is.
    pub kind: FactKind,
    /// Its name, or what is used. Text of the project.
    pub name: String,
    /// The file that states it.
    pub path: RelPath,
    /// First line, from 1.
    pub line: u32,
    /// Last line.
    pub end_line: u32,
}

/// The facts of one file, as last read.
#[derive(Clone, Debug)]
pub struct FileFacts {
    /// The file.
    pub path: RelPath,
    /// Fingerprint of the content that was read.
    pub sha256: String,
    /// False when the tool could not read all of it.
    pub complete: bool,
    /// Each fact with a keyed fingerprint of its lines.
    pub facts: Vec<(Fact, String)>,
}

/// Something that differs from the reading of a file before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FactChange {
    /// What it is.
    pub kind: FactKind,
    /// Its name.
    pub name: String,
    /// The file.
    pub path: RelPath,
    /// `added`, `changed` or `removed`.
    pub what: &'static str,
}
