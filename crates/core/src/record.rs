//! What a person keeps about a project.

use serde::Serialize;

/// What a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// What the work is for. The latest one stands.
    Goal,
    /// Something worth remembering.
    Note,
    /// Something left to do.
    Todo,
    /// Something not known yet.
    Question,
    /// How something works, in the person's words.
    Explanation,
    /// Something decided. It is approved, rejected or replaced, not closed.
    Decision,
    /// What the project is: who uses it, who may do what, what is sensitive.
    /// The latest one of the person stands; one of the AI is a draft.
    Profile,
}

impl Kind {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Goal => "goal",
            Self::Note => "note",
            Self::Todo => "todo",
            Self::Question => "question",
            Self::Explanation => "explanation",
            Self::Decision => "decision",
            Self::Profile => "profile",
        }
    }

    /// Reads the stored name.
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Goal,
            Self::Note,
            Self::Todo,
            Self::Question,
            Self::Explanation,
            Self::Decision,
            Self::Profile,
        ]
        .into_iter()
        .find(|k| k.as_str() == name)
    }
}

/// How something reached the engine. This is what was observed, not who wrote
/// it: authorship is never verified, and a program can act as a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Standard input was a terminal.
    Terminal,
    /// It was not: a script or another program.
    Program,
    /// The AI the person talks to inside the console. The engine sets this
    /// itself: a program cannot claim it, and it never counts as the person.
    Ai,
}

impl Channel {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Program => "program",
            Self::Ai => "ai",
        }
    }

    /// Reads the stored name. Anything else counts as a program.
    pub fn from_name(name: &str) -> Self {
        match name {
            "terminal" => Self::Terminal,
            "ai" => Self::Ai,
            _ => Self::Program,
        }
    }
}

/// What a message of a conversation with the AI is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// What the person asked, as it was sent.
    Question,
    /// What the engine gave the AI when it used a tool.
    ToolResult,
    /// What the AI answered.
    Answer,
    /// Earlier questions and answers, sent again to go on with a conversation.
    Earlier,
}

impl Role {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::ToolResult => "tool_result",
            Self::Answer => "answer",
            Self::Earlier => "earlier",
        }
    }

    /// Reads the stored name. Anything else counts as what was sent by a tool,
    /// which is never taken as the person's.
    pub fn from_name(name: &str) -> Self {
        match name {
            "question" => Self::Question,
            "answer" => Self::Answer,
            "earlier" => Self::Earlier,
            _ => Self::ToolResult,
        }
    }
}

/// Where a decision stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionState {
    /// Written down, and not in force.
    Proposed,
    /// In force.
    Approved,
    /// Turned down.
    Rejected,
    /// Another one took its place.
    Superseded,
}

impl DecisionState {
    /// The name used in JSON and in storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Superseded => "superseded",
        }
    }

    /// Reads the stored name. Anything else is not in force.
    pub fn from_name(name: &str) -> Self {
        [Self::Approved, Self::Rejected, Self::Superseded]
            .into_iter()
            .find(|s| s.as_str() == name)
            .unwrap_or(Self::Proposed)
    }

    /// It no longer counts and cannot change.
    pub fn is_over(self) -> bool {
        matches!(self, Self::Rejected | Self::Superseded)
    }
}
