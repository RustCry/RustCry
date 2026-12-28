//! Shared types of the RustCry engine.
//!
//! This crate never touches the disk, the network or the screen. Every other
//! crate depends on it, and it depends on none of them.

pub mod envelope;
pub mod fact;
pub mod finding;
pub mod gaps;
pub mod history;
pub mod inventory;
pub mod map;
pub mod origin;
pub mod path;
pub mod record;
pub mod report;
pub mod resolve;
pub mod text;

/// Version of the data exchanged between the engine and its clients.
pub const SCHEMA_VERSION: u32 = 1;
