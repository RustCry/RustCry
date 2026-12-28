//! The engine as a library: everything a client can ask of it.
//!
//! It receives paths and options explicitly and gives back data and typed
//! errors. It decides what a result means; a client only shows it. It knows
//! nothing of terminals, windows or assistants.

mod ai_read;
mod ai_view;
mod check;
mod conversations;
mod decisions;
mod doctor;
mod excerpt;
mod forget;
mod index;
mod modules;
mod notes;
mod opinions;
mod query;
mod reading;
mod status;
mod suspicions;
mod watch;

pub use ai_read::{AiBrief, AiFile, AiFinding, AiMatch, AiSearch, AiSymbol, View, Withheld};
pub use check::{Detail, Listed, ModuleResult, Rejection, Report, Verdict};
pub use conversations::NewMessage;
pub use decisions::{Decision, Decisions, NewDecision, Step};
pub use doctor::{Encryption, Machine, Tool, ToolState};
pub use excerpt::{Excerpt, HIDDEN, HIDDEN_CHANGED, SourceLine};
pub use forget::{Forgetting, Moving};
pub use index::{Indexed, Reader};
pub use modules::{ModuleInfo, ModuleRequest};
pub use notes::{About, AboutState, LastRun, NewNote, Note, Results, Resume, Since};
pub use opinions::{Opinion, Reading};
pub use query::{Affected, Certainty, Definition, Impact, Known, Mention, Use};
pub use reading::{MapView, OpenView, Remembered};
pub use rustcry_core::fact::{Fact, FactChange, FactKind};
pub use rustcry_core::finding::Severity;
pub use rustcry_core::history::Elsewhere;
pub use rustcry_core::map::{Coverage, State};
pub use rustcry_core::record::{Channel, DecisionState, Kind, Role};
pub use rustcry_core::text::Labels;
pub use rustcry_modules::Source;
pub use rustcry_modules::{Explain, Passport};
pub use rustcry_store::{Message, Talk};
pub use status::{Described, NextStep, Status};
pub use suspicions::{AI_MODULE, Confidence, Said, Suspicion, said};
pub use watch::{Progress, Watch};

use std::path::{Path, PathBuf};

/// Why a request could not be served.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// A suspicion whose file did not change is not read again.
    #[error("the file of this suspicion did not change: it stands as it is")]
    Unchanged,
    /// A suspicion about a line that was never given to the AI.
    #[error("that line was not read: read it before suspecting something about it")]
    NotSeen,
    /// There is nowhere to keep the engine's data.
    #[error(transparent)]
    DataDir(rustcry_store::StoreError),
    /// The memory of a project could not be used.
    #[error(transparent)]
    Memory(#[from] rustcry_store::StoreError),
    /// The folder could not be opened.
    #[error(transparent)]
    Intake(#[from] rustcry_intake::IntakeError),
    /// A folder of packs that was asked for is not there.
    #[error("there is no folder of packs at {}", .0.display())]
    NoPackFolder(PathBuf),
    /// A rule pack was rejected.
    #[error(transparent)]
    Rules(#[from] rustcry_intake::rules::RuleError),
    /// A module file was rejected.
    #[error(transparent)]
    Modules(#[from] rustcry_modules::ModuleError),
    /// The content of this file does not go to the AI.
    #[error(transparent)]
    Withheld(#[from] ai_read::Withheld),
    /// The file is not the one that was shown to be approved.
    #[error("the module {0} changed since it was shown; look at it again")]
    ModuleChanged(String),
    /// A project could bring its own modules and approvals with it.
    #[error("the data folder of the engine is inside this project; set RUSTCRY_HOME elsewhere")]
    DataInProject,
    /// Rejecting, approving and closing are the person's to do.
    #[error("only a person can decide that")]
    ByThePerson,
    /// No module has the name asked for.
    #[error("no module is called {0}")]
    UnknownModule(String),
    /// A rejection needs a reason, so that it can be judged later.
    #[error("say why it is rejected")]
    EmptyReason,
    /// Only what was rejected can be opened again.
    #[error("the finding {0} is not rejected")]
    NotRejected(String),
    /// A record has to say something.
    #[error("write what there is to keep")]
    EmptyNote,
    /// Cutting it would lose what was asked to be kept.
    #[error("too long to keep: at most {0}")]
    TooLong(&'static str),
    /// Nothing in the project answers to that.
    #[error("nothing in this project is called {0}")]
    NotFound(String),
    /// No decision has that name.
    #[error("no decision is named {0}")]
    UnknownDecision(String),
    /// A rejected or replaced decision does not change.
    #[error("the decision {0} is {1}; write a new one instead")]
    DecisionOver(String, &'static str),
    /// No conversation has that name.
    #[error("no conversation is named {0}")]
    UnknownConversation(String),
    /// Nothing was ever asked about the folder, or all of it was deleted.
    #[error("no conversation is kept about this folder")]
    NoConversation,
    /// No open record has that name.
    #[error("no open record is named {0} (a decision is not closed: reject or replace it)")]
    UnknownNote(String),
    /// A note can only be about what is in the project.
    #[error("not a file or folder of this project: {}", .0.display())]
    NotInProject(PathBuf),
    /// A memory can only be given to a folder.
    #[error("not a folder: {}", .0.display())]
    NotAFolder(PathBuf),
    /// That module reads how the project is made; it does not look for flaws.
    #[error("{0} reads the structure of a project: rustcry check")]
    NotAChecker(String),
    /// There is no memory of that folder.
    #[error("nothing is remembered of that folder")]
    NothingRemembered,
    /// No single finding has that id.
    #[error("no single finding has the id {0}")]
    UnknownFinding(String),
    /// Running tools needs a container engine.
    #[error("Podman was not found")]
    NoContainerEngine,
    /// The person asked a running operation to stop.
    #[error("cancelled; what had already finished is kept")]
    Cancelled,
    /// Podman is there and does not work.
    #[error(transparent)]
    ContainerEngine(rustcry_rooms::RoomError),
    /// A tool has to be downloaded first, which the person has to ask for.
    #[error(
        "no tool is installed; see `rustcry modules` and `rustcry modules install <name>` ({})",
        .0.join("; ")
    )]
    NeedsInstall(Vec<String>),
    /// A download failed.
    #[error("{0}")]
    Download(rustcry_modules::RunError),
}

impl EngineError {
    /// Stable identifier of the kind of failure.
    pub fn code(&self) -> &'static str {
        match self {
            Self::DataDir(_) => "data_dir",
            Self::Memory(rustcry_store::StoreError::InUse) => "in_use",
            Self::Memory(rustcry_store::StoreError::StillThere) => "still_there",
            Self::Memory(rustcry_store::StoreError::HasOwnWork) => "has_own_work",
            Self::Memory(_) => "memory",
            Self::Intake(rustcry_intake::IntakeError::NotADirectory(_)) => "not_a_directory",
            Self::Intake(_) => "unreadable",
            Self::Rules(_) | Self::NoPackFolder(_) => "rules",
            Self::Modules(_) => "modules",
            Self::UnknownModule(_) => "unknown_module",
            Self::UnknownFinding(_) => "unknown_finding",
            Self::Unchanged => "unchanged",
            Self::NotSeen => "not_seen",
            Self::NothingRemembered => "nothing_remembered",
            Self::NotAChecker(_) => "not_a_checker",
            Self::EmptyNote => "empty_note",
            Self::TooLong(_) => "too_long",
            Self::UnknownNote(_) => "unknown_note",
            Self::UnknownConversation(_) | Self::NoConversation => "unknown_conversation",
            Self::UnknownDecision(_) => "unknown_decision",
            Self::DecisionOver(..) => "decision_over",
            Self::NotFound(_) => "not_found",
            Self::NotInProject(_) => "not_in_project",
            Self::NotAFolder(_) => "not_a_directory",
            Self::EmptyReason => "empty_reason",
            Self::ByThePerson => "by_the_person",
            Self::Withheld(_) => "withheld",
            Self::ModuleChanged(_) => "module_changed",
            Self::DataInProject => "data_in_project",
            Self::NotRejected(_) => "not_rejected",
            Self::NoContainerEngine => "no_container_engine",
            Self::Cancelled => "cancelled",
            Self::ContainerEngine(_) => "container_engine",
            Self::NeedsInstall(_) => "needs_install",
            Self::Download(_) => "download",
        }
    }
}

/// The engine, bound to the folder where it keeps its data.
#[derive(Clone, Debug)]
pub struct Engine {
    data: PathBuf,
    packs: Vec<PathBuf>,
    /// Memory of the room of each tool, in MiB; zero leaves what it asks for.
    tool_memory: u32,
}

impl Engine {
    /// An engine that keeps its data in `data` and reads extra rule packs from
    /// `packs`. Neither is ever taken from an analysed folder.
    pub fn new(data: PathBuf, packs: Vec<PathBuf>) -> Self {
        Self {
            data,
            packs,
            tool_memory: 0,
        }
    }

    /// The person chose how much memory each tool gets.
    #[must_use]
    pub fn with_tool_memory(mut self, mib: u32) -> Self {
        self.tool_memory = mib;
        self
    }

    /// An engine with the data folder the environment names.
    pub fn from_environment(packs: Vec<PathBuf>) -> Result<Self, EngineError> {
        Ok(Self::new(
            rustcry_store::data_dir().map_err(EngineError::DataDir)?,
            packs,
        ))
    }

    /// The folder where the engine keeps its data.
    pub fn data_dir(&self) -> &Path {
        &self.data
    }
}
