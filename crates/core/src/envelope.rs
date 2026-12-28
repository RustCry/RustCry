//! The JSON wrapper used by every client, and the process exit codes.

use crate::SCHEMA_VERSION;
use serde::Serialize;

/// Meaning of the process exit code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ExitCode {
    /// The command ran.
    Ok = 0,
    /// The command ran and found flaws.
    Findings = 1,
    /// The command failed.
    Error = 2,
    /// A person has to authorize first.
    NeedsAuthorization = 3,
}

/// A failure, with a stable code for scripts.
#[derive(Clone, Debug, Serialize)]
pub struct ErrorInfo {
    /// Stable identifier, such as `not_a_directory`.
    pub code: String,
    /// Explanation for people.
    pub message: String,
}

/// The single shape of every `--json` answer.
#[derive(Clone, Debug, Serialize)]
pub struct Envelope<T: Serialize> {
    /// Version of this format.
    pub schema: u32,
    /// Command that produced the answer.
    pub command: String,
    /// Whether it worked.
    pub ok: bool,
    /// The result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    /// The failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
}

impl<T: Serialize> Envelope<T> {
    /// A successful answer.
    pub fn success(command: &str, data: T) -> Self {
        Self {
            schema: SCHEMA_VERSION,
            command: command.to_owned(),
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    /// An answer where part of the work failed: what is valid is kept, and it
    /// is not a success.
    pub fn partial(command: &str, data: T, code: &str, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: Some(data),
            ..Self::failure(command, code, message)
        }
    }

    /// A failed answer.
    pub fn failure(command: &str, code: &str, message: impl Into<String>) -> Self {
        Self {
            schema: SCHEMA_VERSION,
            command: command.to_owned(),
            ok: false,
            data: None,
            error: Some(ErrorInfo {
                code: code.to_owned(),
                message: message.into(),
            }),
        }
    }
}
