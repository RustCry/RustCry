//! External tools as modules.
//!
//! A module is a data file that says which image to run, with which arguments
//! and limits, and what the project could use to silence it. The engine
//! imposes all of that: nothing in the analysed project configures a tool.
//! Tools report in SARIF, so adding one needs no code.

mod anchor;
mod facts;
mod manifest;
mod run;
mod sarif;
mod workspace;

pub use facts::{FactsRun, read_facts};
pub use manifest::{
    Explain, Folder, Install, Module, ModuleError, Passport, Produces, Rejected, Source, builtin,
    link_tools, load_dir,
};
pub use run::{
    Run, RunError, cleanup, data_date, fingerprint, install, is_installed, missing, run,
};
pub use sarif::ReportError;
