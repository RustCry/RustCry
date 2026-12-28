//! What this machine offers the engine.

use crate::Engine;
use serde::Serialize;
use std::{
    env, fs,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// A program the engine may use.
#[derive(Debug, Serialize)]
pub struct Tool {
    /// Program name.
    pub name: &'static str,
    /// What the engine uses it for.
    pub used_for: &'static str,
    /// Where it was found.
    pub path: Option<String>,
    /// What it answered when asked its version.
    pub version: Option<String>,
    /// How much is known about it.
    pub state: ToolState,
    /// For a container engine that works: whether it runs without
    /// administrator rights.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rootless: Option<bool>,
}

/// How much is known about a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    /// It is not in `PATH`.
    NotFound,
    /// It is there and did not do what was asked of it.
    NotAnswering,
    /// It says its version. Whether it works was not tried.
    Found,
    /// What the engine needs from it was tried and answered.
    Working,
}

/// Whether the disk under the data folder is encrypted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Encryption {
    /// An encrypted layer was found under the folder.
    Encrypted,
    /// The folder is on a plain disk partition.
    NotEncrypted,
    /// It could not be told, for example for a network or layered file system.
    Unknown,
}

/// The state of the machine.
#[derive(Debug, Serialize)]
pub struct Machine {
    /// Programs the engine may use.
    pub tools: Vec<Tool>,
    /// Physical memory.
    pub memory_total_mib: Option<u64>,
    /// Memory free for new programs.
    pub memory_available_mib: Option<u64>,
    /// Where the engine keeps its data.
    pub data_dir: String,
    /// Encryption of the disk that holds it.
    pub disk_encryption: Encryption,
}

/// How long a program may take to say what it is.
const ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Finds a program in `PATH`. Relative entries are skipped, so a program placed
/// in the current folder is never picked up.
fn find_program(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())
}

fn version_of(path: &Path) -> Option<String> {
    let out = rustcry_rooms::answer_of(path, &["--version"], ANSWER_LIMIT)?;
    let text = String::from_utf8_lossy(&out);
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    Some(line.trim().chars().take(100).collect())
}

/// Whether the container engine works, and then whether it runs without
/// administrator rights. A version answer alone does not show it.
fn rootless(path: &Path) -> Option<bool> {
    let args = ["info", "--format", "{{.Host.Security.Rootless}}"];
    let out = rustcry_rooms::answer_of(path, &args, ANSWER_LIMIT)?;
    Some(out.starts_with(b"true"))
}

fn memory(field: &str) -> Option<u64> {
    let info = fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find(|l| l.starts_with(field))?;
    Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? / 1024)
}

/// Looks for an encryption layer under a block device. What could not be read
/// never counts as "there is none".
fn layers(device: &Path, depth: u8) -> Encryption {
    if depth > 8 || !device.exists() {
        return Encryption::Unknown;
    }
    let told = match fs::read_to_string(device.join("dm/uuid")) {
        Ok(id) if id.starts_with("CRYPT-") => return Encryption::Encrypted,
        Ok(_) => true,
        // Only mapped devices have one.
        Err(e) => e.kind() == ErrorKind::NotFound,
    };
    let below: std::io::Result<Vec<PathBuf>> = match fs::read_dir(device.join("slaves")) {
        Ok(dir) => dir.map(|entry| entry.map(|e| e.path())).collect(),
        // A partition has nothing below it; any other error leaves it unknown.
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    };
    let Ok(mut below) = below else {
        return Encryption::Unknown;
    };
    // A partition is as protected as the device it is part of.
    if below.is_empty() && device.join("partition").exists() {
        let Ok(real) = device.canonicalize() else {
            return Encryption::Unknown;
        };
        let Some(whole) = real.parent() else {
            return Encryption::Unknown;
        };
        below.push(whole.to_path_buf());
    }
    let found: Vec<Encryption> = below.iter().map(|d| layers(d, depth + 1)).collect();
    // All parts have to be encrypted for the whole to be.
    let under = if found.is_empty() || found.contains(&Encryption::NotEncrypted) {
        Encryption::NotEncrypted
    } else if found.iter().all(|e| *e == Encryption::Encrypted) {
        Encryption::Encrypted
    } else {
        Encryption::Unknown
    };
    match under {
        // This layer, which could not be read, may be the encrypted one.
        Encryption::NotEncrypted if !told => Encryption::Unknown,
        other => other,
    }
}

/// The device number of the nearest part of the path that exists.
fn device_of(folder: &Path) -> Option<u64> {
    for part in folder.ancestors() {
        match fs::metadata(part) {
            Ok(meta) => return Some(meta.dev()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            // A folder above may be on another disk: it says nothing about this one.
            Err(_) => return None,
        }
    }
    None
}

fn encryption(folder: &Path) -> Encryption {
    let Some(device) = device_of(folder) else {
        return Encryption::Unknown;
    };
    let major = ((device >> 8) & 0xfff) | ((device >> 32) & !0xfff);
    let minor = (device & 0xff) | ((device >> 12) & !0xff);
    layers(Path::new(&format!("/sys/dev/block/{major}:{minor}")), 0)
}

impl Engine {
    /// Looks at the machine.
    pub fn doctor(&self) -> Machine {
        let tools = [
            ("podman", "closed rooms for tools"),
            ("docker", "not supported yet; rooms need Podman"),
            ("git", "not used to read projects"),
        ]
        .into_iter()
        .map(|(name, used_for)| {
            let path = find_program(name);
            let version = path.as_ref().and_then(|p| version_of(p));
            // Only what the engine uses is tried.
            let rootless = path
                .as_ref()
                .filter(|_| name == "podman")
                .and_then(|p| rootless(p));
            let state = match (&path, &version) {
                (None, _) => ToolState::NotFound,
                (Some(_), _) if rootless.is_some() => ToolState::Working,
                (Some(_), None) => ToolState::NotAnswering,
                (Some(_), Some(_)) if name == "podman" => ToolState::NotAnswering,
                (Some(_), Some(_)) => ToolState::Found,
            };
            Tool {
                name,
                used_for,
                path: path.map(|p| p.to_string_lossy().into_owned()),
                version,
                state,
                rootless,
            }
        })
        .collect();
        Machine {
            tools,
            memory_total_mib: memory("MemTotal:"),
            memory_available_mib: memory("MemAvailable:"),
            data_dir: self.data.to_string_lossy().into_owned(),
            disk_encryption: encryption(&self.data),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn device(root: &Path, name: &str, uuid: Option<&str>, below: &[&str]) -> PathBuf {
        let device = root.join(name);
        fs::create_dir_all(device.join("slaves")).unwrap();
        if let Some(uuid) = uuid {
            fs::create_dir_all(device.join("dm")).unwrap();
            fs::write(device.join("dm/uuid"), uuid).unwrap();
        }
        for other in below {
            symlink(root.join(other), device.join("slaves").join(other)).unwrap();
        }
        device
    }

    #[test]
    fn a_disk_is_called_unencrypted_only_when_every_layer_was_read() {
        let made = tempfile::TempDir::new().unwrap();
        let root = made.path();
        let plain = device(root, "plain", None, &[]);
        let locked = device(root, "locked", Some("CRYPT-LUKS2-x"), &["plain"]);
        let over = device(root, "over", Some("LVM-x"), &["locked"]);
        let mixed = device(root, "mixed", Some("LVM-x"), &["locked", "plain"]);
        assert_eq!(layers(&plain, 0), Encryption::NotEncrypted);
        assert_eq!(layers(&locked, 0), Encryption::Encrypted);
        assert_eq!(layers(&over, 0), Encryption::Encrypted);
        assert_eq!(layers(&mixed, 0), Encryption::NotEncrypted);

        // The name of a layer cannot be read: it may be the encrypted one.
        let mute = device(root, "mute", None, &["plain"]);
        fs::create_dir_all(mute.join("dm/uuid")).unwrap();
        assert_eq!(layers(&mute, 0), Encryption::Unknown);
        // What is below cannot be listed.
        let closed = root.join("closed");
        fs::create_dir(&closed).unwrap();
        fs::write(closed.join("slaves"), "").unwrap();
        assert_eq!(layers(&closed, 0), Encryption::Unknown);
        // A layer below is gone.
        let broken = device(root, "broken", Some("LVM-x"), &["gone"]);
        assert_eq!(layers(&broken, 0), Encryption::Unknown);
        assert_eq!(layers(&root.join("absent"), 0), Encryption::Unknown);
    }

    #[test]
    fn a_partition_is_as_protected_as_the_device_it_is_part_of() {
        let made = tempfile::TempDir::new().unwrap();
        let root = made.path();
        device(root, "plain", None, &[]);
        let whole = device(root, "whole", Some("CRYPT-x"), &["plain"]);
        let part = whole.join("part1");
        fs::create_dir(&part).unwrap();
        fs::write(part.join("partition"), "1").unwrap();
        assert_eq!(layers(&part, 0), Encryption::Encrypted);
    }

    #[test]
    fn a_folder_that_cannot_be_looked_at_says_nothing_of_the_one_above() {
        let made = tempfile::TempDir::new().unwrap();
        fs::write(made.path().join("file"), "").unwrap();
        assert!(device_of(&made.path().join("not/yet/there")).is_some());
        assert_eq!(device_of(&made.path().join("file/inside")), None);
    }
}
