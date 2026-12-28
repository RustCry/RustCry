//! Where a piece of information came from.

use serde::{Deserialize, Serialize};

/// The source of a record. Only [`Origin::Person`] may create rules, scope or
/// authorizations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Said by the owner of the project.
    Person,
    /// Read from the project's files.
    Code,
    /// Reported by an external tool.
    Tool,
    /// Returned by a system under analysis.
    Target,
    /// Written by an AI.
    Ai,
    /// Brought in from a file made elsewhere.
    Imported,
}

impl Origin {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Code => "code",
            Self::Tool => "tool",
            Self::Target => "target",
            Self::Ai => "ai",
            Self::Imported => "imported",
        }
    }
}
