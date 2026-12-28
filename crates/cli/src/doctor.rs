//! `rustcry doctor`.

use crate::{Failure, emit};
use rustcry_core::{envelope::ExitCode, text::sanitize};
use rustcry_engine::{Encryption, Engine, Machine, ToolState};
use std::fmt::Write as _;

pub fn run(engine: &Engine, json: bool) -> Result<ExitCode, Failure> {
    emit(json, "doctor", engine.doctor(), text)?;
    Ok(ExitCode::Ok)
}

pub(crate) fn text(machine: &Machine) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    for tool in &machine.tools {
        let version = tool.version.as_deref().map(sanitize).unwrap_or_default();
        let state = match tool.state {
            ToolState::Working => version,
            ToolState::Found => format!("{version} (not tried)"),
            ToolState::NotAnswering => "found, but does not work".to_owned(),
            ToolState::NotFound => "not found".to_owned(),
        };
        let _ = writeln!(out, "{:<8} {state}  [{}]", tool.name, tool.used_for);
        if tool.rootless == Some(false) {
            let _ = writeln!(
                out,
                "         it runs as administrator: rooms are safer without it"
            );
        }
    }
    match (machine.memory_total_mib, machine.memory_available_mib) {
        (Some(total), Some(free)) => {
            let _ = writeln!(out, "memory   {free} MiB free of {total} MiB");
        }
        _ => {
            let _ = writeln!(out, "memory   could not be read");
        }
    }
    let disk = match machine.disk_encryption {
        Encryption::Encrypted => "on an encrypted disk",
        // A drive that encrypts itself cannot be seen from here.
        Encryption::NotEncrypted => {
            "no encryption was found under it: encrypting the disk is advised"
        }
        Encryption::Unknown => "could not tell whether its disk is encrypted",
    };
    let _ = writeln!(out, "data     {} ({disk})", sanitize(&machine.data_dir));
    let _ = writeln!(
        out,
        "\nA closed room lowers the risk of running a tool; it is not a virtual machine."
    );
    out
}
