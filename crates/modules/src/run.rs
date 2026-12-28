//! Installing and running a module.

use crate::{
    Install, Module,
    anchor::Lines,
    sarif::{self, ReportError},
    workspace::{self, Workspace, private_file},
};
use rustcry_core::{
    finding::Anchor,
    finding::{Finding, Observation, RunStatus, Suppression},
    inventory::Entry,
    path::RelPath,
    text::hex,
};
use rustcry_intake::{Handling, Staged};
use rustcry_rooms::{Download, Outcome, Podman, Room, RoomError};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::{self, File},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Why a module produced no result. No result is never the same as nothing
/// found. The messages hold nothing the tool wrote: its output may repeat what
/// it found.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The copy of the project could not be prepared.
    #[error("cannot prepare the files: {0}")]
    Io(#[from] std::io::Error),
    /// The room failed.
    #[error(transparent)]
    Room(#[from] RoomError),
    /// The container engine could not run the tool.
    #[error("the room could not run the tool (code {0})")]
    NotStarted(i32),
    /// The system stopped the tool.
    #[error("the tool was stopped, usually because it reached its memory limit")]
    Killed,
    /// The tool ended with an error.
    #[error("the tool failed with code {code} and wrote {stderr_bytes} bytes of error text")]
    Failed {
        /// Exit code, or -1 when there is none.
        code: i32,
        /// Size of its error output, which is not kept.
        stderr_bytes: usize,
    },
    /// The tool's report could not be used.
    #[error(transparent)]
    Report(#[from] ReportError),
    /// The module has no program for this kind of machine.
    #[error("this module has no program for a {0} machine")]
    Unsupported(&'static str),
    /// The exit code says something was found and the report does not.
    #[error("the tool says it found something, but its report is empty")]
    Contradiction,
    /// A download failed. What it wrote is not repeated: it can hold the
    /// address and password of a proxy.
    #[error("the download failed with code {code} and wrote {stderr_bytes} bytes of error text")]
    Download {
        /// Exit code, or -1 when there is none.
        code: i32,
        /// Size of its error output, which is not kept.
        stderr_bytes: usize,
    },
}

impl RunError {
    /// Stable name of the kind of failure. It is what gets remembered, never
    /// text written by a tool.
    pub fn category(&self) -> &'static str {
        match self {
            Self::Io(_) => "files",
            Self::Room(RoomError::TimedOut(_)) => "timed_out",
            Self::Room(RoomError::TooMuchOutput(_)) => "too_much_output",
            Self::Room(RoomError::Cancelled) => "cancelled",
            Self::Room(RoomError::Pull { .. }) => "download",
            Self::Room(_) | Self::NotStarted(_) => "room",
            Self::Killed => "killed",
            Self::Failed { .. } => "tool_failed",
            Self::Report(_) | Self::Contradiction => "bad_report",
            Self::Download { .. } => "download",
            Self::Unsupported(_) => "unsupported",
        }
    }

    /// Exit code of the tool, when that is what failed.
    pub fn exit_code(&self) -> Option<i32> {
        match self {
            Self::NotStarted(code) | Self::Failed { code, .. } => Some(*code),
            Self::Killed => Some(137),
            _ => None,
        }
    }
}

/// The result of a run that produced something usable.
#[derive(Debug)]
pub struct Run {
    /// What the tool reported.
    pub observations: Vec<Observation>,
    /// What in the project asked the tool to look away.
    pub suppressions: Vec<Suppression>,
    /// Files the tool was given.
    pub files: u64,
    /// Files of the project it was not given.
    pub left_out: u64,
    /// Those files, counted by reason.
    pub why_left_out: Vec<String>,
    /// Files that changed between being listed and being copied.
    pub changed: u64,
    /// The files it was given and examined, with their content.
    pub given: BTreeMap<RelPath, String>,
    /// Files it was given and says it could not read whole.
    pub troubled: u64,
    /// Why the result does not cover everything it was given.
    pub incomplete: Vec<String>,
    /// The tool did not end as it should: it says it did not finish, or its
    /// exit code and its report disagree.
    pub unfinished: bool,
    /// Fingerprint of the module, rules and data that ran.
    pub fingerprint: String,
}

impl Run {
    /// Whether the result can replace earlier ones.
    pub fn status(&self) -> RunStatus {
        if self.incomplete.is_empty() {
            RunStatus::Complete
        } else {
            RunStatus::Partial
        }
    }
}

pub(crate) fn work_dir(data: &Path) -> PathBuf {
    data.join("work")
}

fn record(data: &Path, module: &Module) -> PathBuf {
    data.join("installed").join(module.data_name())
}

/// A file kept beside the records. No module name starts with a dot, so it can
/// never be the record of another module.
fn beside(data: &Path, module: &Module, what: &str) -> PathBuf {
    data.join("installed")
        .join(format!(".{}.{what}", module.data_name()))
}

/// The file held while a module's data is read or written.
fn lock_file(data: &Path, module: &Module) -> PathBuf {
    beside(data, module, "lock")
}

/// Where the record of a download is written before it replaces the last one.
fn next_record(data: &Path, module: &Module) -> PathBuf {
    beside(data, module, "new")
}

/// Held while a module's data is read (shared) or written (exclusive).
fn module_lock(data: &Path, module: &Module) -> std::io::Result<File> {
    let dir = data.join("installed");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    private_file(&lock_file(data, module))
}

fn install_record(module: &Module) -> String {
    let install = module.install.as_ref();
    format!(
        "{} {} {:?}",
        module.data_version(),
        module.data_image(),
        install.map(|i| (&i.image, &i.args, &i.env))
    )
}

/// The record of a finished download holds, one to a line, what was installed,
/// when, the volume that holds it, and a fingerprint of what is in it.
fn record_line(data: &Path, module: &Module, line: usize) -> Option<String> {
    fs::read_to_string(record(data, module))
        .ok()?
        .lines()
        .nth(line)
        .map(str::to_owned)
}

/// Identifies the downloaded data: by what it holds, or else by when it was
/// downloaded, or nothing.
fn data_stamp(data: &Path, module: &Module) -> String {
    record_line(data, module, 3)
        .filter(|digest| !digest.is_empty())
        .or_else(|| record_line(data, module, 1))
        .unwrap_or_default()
}

/// Whether this data folder gave out the name, for this module at any version.
fn owns(data: &Path, module: &Module, volume: &str) -> bool {
    let Some(owner) = module
        .volume(data)
        .and_then(|base| base.rsplit('-').next().map(str::to_owned))
    else {
        return false;
    };
    let turn = volume
        .strip_suffix("-a")
        .or_else(|| volume.strip_suffix("-b"));
    volume.starts_with(&format!("rustcry-{}-", module.data_name()))
        && turn.unwrap_or(volume).ends_with(&owner)
}

/// The volume that holds the data in use. Only the names this data folder gives
/// out are accepted, so that a copied folder never touches the original's data.
fn installed_volume(data: &Path, module: &Module) -> Option<String> {
    let base = module.volume(data)?;
    // Without a record, nothing is in use.
    record_line(data, module, 0)?;
    // A record from before volumes were named in it used the plain name.
    let named = record_line(data, module, 2).unwrap_or_else(|| base.clone());
    [format!("{base}-a"), format!("{base}-b"), base]
        .contains(&named)
        .then_some(named)
}

/// The fingerprint a run of this module would have now.
pub fn fingerprint(data: &Path, module: &Module) -> String {
    module.fingerprint(&data_stamp(data, module))
}

/// When the module's data was downloaded, in seconds since 1970.
pub fn data_date(data: &Path, module: &Module) -> Option<i64> {
    record_line(data, module, 1)?
        .parse::<i64>()
        .ok()
        .map(|millis| millis / 1000)
}

/// What keeps the module from running without using the network, or nothing.
/// An error means that it could not be told.
pub fn missing(
    podman: &Podman,
    module: &Module,
    data: &Path,
) -> Result<Option<&'static str>, RoomError> {
    if !module.runs_here() {
        return Ok(Some("its program is for another kind of machine"));
    }
    if !podman.has_image(&module.tool.image)? {
        return Ok(Some("its image is not here"));
    }
    if module.install.is_none() {
        return Ok(None);
    }
    let Some(volume) = installed_volume(data, module) else {
        return Ok(Some("its data was never downloaded"));
    };
    if record_line(data, module, 0).as_deref() != Some(&install_record(module)) {
        return Ok(Some("its data is of another version of the module"));
    }
    if !podman.has_volume(&volume)? {
        return Ok(Some("the volume that held its data is gone"));
    }
    Ok(None)
}

/// Whether the module can run without using the network.
pub fn is_installed(podman: &Podman, module: &Module, data: &Path) -> Result<bool, RoomError> {
    Ok(missing(podman, module, data)?.is_none())
}

/// Removes copies and rooms left by runs that were interrupted.
pub fn cleanup(data: &Path) -> u64 {
    workspace::cleanup(&work_dir(data), Podman::find().as_ref())
}

/// Writes the files the module declares, readable by the tool's user.
pub(crate) fn write_files(folder: &Path, module: &Module) -> std::io::Result<()> {
    fs::DirBuilder::new().mode(0o755).create(folder)?;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o755))?;
    for (name, content) in &module.files {
        let file = folder.join(name);
        fs::write(&file, content)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

/// A fingerprint of the files in a volume, so that the same data downloaded
/// again is taken as the same. It is read in a closed room with the image that
/// downloaded it. Nothing when that image cannot tell, or the data holds
/// anything but files and folders.
fn content_digest(podman: &Podman, install: &Install, volume: &str, room: &str) -> Option<String> {
    const LIST: &str = "cd /data || exit 1
[ -z \"$(find . ! -type f ! -type d)\" ] || exit 1
find . -type f | LC_ALL=C sort | while IFS= read -r file; do sha256sum \"$file\" || exit 1; done";
    let args = ["sh", "-c", LIST].map(str::to_owned);
    let outcome = podman
        .run(&Room {
            name: room,
            image: &install.image,
            args: &args,
            mounts: &[],
            data: Some(volume),
            env: &[],
            tmp_mib: 16,
            tmp_exec: false,
            memory_mib: install.memory_mib,
            processes: 64,
            cpus: 2,
            timeout: Duration::from_secs(install.timeout_seconds),
            max_output: 16 << 20,
        })
        .ok()?;
    (outcome.code == Some(0) && !outcome.stdout.is_empty())
        .then(|| hex(&Sha256::digest(&outcome.stdout)))
}

/// Downloads the image and data of a module. This is the only step that uses
/// the network, and it never sees a project.
pub fn install(podman: &Podman, module: &Module, data: &Path) -> Result<(), RunError> {
    if !module.runs_here() {
        return Err(RunError::Unsupported(std::env::consts::ARCH));
    }
    // An image named by digest that is here already is the one asked for.
    let have = |image: &str| {
        if podman.has_image(image)? {
            Ok(())
        } else {
            podman.pull(image)
        }
    };
    have(&module.tool.image)?;
    // The name of the data volume comes from where the data folder really is,
    // which can only be told once it exists.
    fs::create_dir_all(data)?;
    let (Some(install), Some(base)) = (&module.install, module.volume(data)) else {
        return Ok(());
    };
    have(&install.image)?;
    let lock = module_lock(data, module)?;
    lock.lock()?;
    // Two names take turns: the data in use stays as it is until the new data
    // is whole, so a download that fails or is stopped loses nothing.
    let old = installed_volume(data, module);
    // Data of an earlier version of this module, from this folder, goes too.
    let replaced = record_line(data, module, 2)
        .filter(|named| owns(data, module, named) && old.as_ref() != Some(named));
    let first = format!("{base}-a");
    let volume = if old.as_ref() == Some(&first) {
        format!("{base}-b")
    } else {
        first
    };
    // What a stopped download left behind.
    podman.remove_volume(&volume);
    let workspace = Workspace::create(&work_dir(data))?;
    let settings = workspace.path.join("module");
    write_files(&settings, module)?;
    let env: Vec<(String, String)> = install.env.clone().into_iter().collect();
    let fetched = podman.fetch(&Download {
        name: &workspace.room,
        image: &install.image,
        args: &install.args,
        env: &env,
        settings: Some(&settings),
        volume: &volume,
        memory_mib: install.memory_mib,
        timeout: Duration::from_secs(install.timeout_seconds),
    });
    let failed = match fetched {
        Ok(outcome)
            if outcome.code.is_some_and(|c| install.ok_codes.contains(&c))
                && !(module.tool.errors_on_stderr && !outcome.stderr.is_empty()) =>
        {
            None
        }
        Ok(outcome) => Some(RunError::Download {
            code: outcome.code.unwrap_or(-1),
            stderr_bytes: outcome.stderr.len(),
        }),
        Err(e) => Some(e.into()),
    };
    if let Some(error) = failed {
        podman.remove_volume(&volume);
        return Err(error);
    }
    let digest = content_digest(podman, install, &volume, &workspace.room).unwrap_or_default();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    // Written whole beside it and moved over: never half a record.
    let next = next_record(data, module);
    fs::write(
        &next,
        format!("{}\n{stamp}\n{volume}\n{digest}\n", install_record(module)),
    )?;
    fs::rename(&next, record(data, module))?;
    for stale in [old, replaced].into_iter().flatten() {
        if stale != volume {
            podman.remove_volume(&stale);
        }
    }
    Ok(())
}

/// Whether the exit code says something was found. A code the module does not
/// accept is a run without a result, whatever the report says.
pub(crate) fn ended_well(module: &Module, outcome: &Outcome) -> Result<bool, RunError> {
    let code = outcome.code.unwrap_or(-1);
    let found = module.tool.found_codes.contains(&code);
    if found || module.tool.ok_codes.contains(&code) {
        return Ok(found);
    }
    Err(match code {
        125..=127 => RunError::NotStarted(code),
        137 => RunError::Killed,
        _ => RunError::Failed {
            code,
            stderr_bytes: outcome.stderr.len(),
        },
    })
}

/// A tool that ran on a copy of the project. The copy lasts as long as this.
pub(crate) struct InRoom {
    pub outcome: Outcome,
    pub staged: Staged,
    /// The copy the tool saw.
    pub files: PathBuf,
    pub fingerprint: String,
    _workspace: Workspace,
    _lock: File,
}

/// Copies `entries` and runs the module's tool on the copy, in a closed room.
pub(crate) fn in_room(
    podman: &Podman,
    module: &Module,
    root: &Path,
    entries: &[Entry],
    data: &Path,
) -> Result<InRoom, RunError> {
    let lock = module_lock(data, module)?;
    lock.lock_shared()?;
    // Read under the lock, so that it names the data the tool will use.
    let fingerprint = fingerprint(data, module);
    let workspace = Workspace::create(&work_dir(data))?;
    let files = workspace.path.join("work");
    let settings = workspace.path.join("module");
    let input = &module.input;
    let staged = rustcry_intake::stage(
        root,
        entries,
        &files,
        Handling {
            obeys: &input.obeys,
            skips: &input.skips,
            markers: &input.markers,
            max_file_bytes: input.max_file_mib.map(|m| u64::from(m) << 20),
            max_total_bytes: None,
        },
    )?;
    write_files(&settings, module)?;

    // Read under the lock: it names the data that stays until this run ends.
    let volume = installed_volume(data, module);
    let env: Vec<(String, String)> = module.tool.env.clone().into_iter().collect();
    let outcome = podman.run(&Room {
        name: &workspace.room,
        image: &module.tool.image,
        args: &module.tool.args,
        mounts: &[(&files, "/work"), (&settings, "/module")],
        data: volume.as_deref(),
        env: &env,
        tmp_mib: module.tool.tmp_mib,
        tmp_exec: module.tool.tmp_exec,
        memory_mib: module.limits.memory_mib,
        processes: module.limits.processes.min(crate::manifest::MOST_PROCESSES),
        cpus: 2,
        timeout: Duration::from_secs(module.limits.timeout_seconds),
        max_output: 64 << 20,
    })?;

    Ok(InRoom {
        outcome,
        staged,
        files,
        fingerprint,
        _workspace: workspace,
        _lock: lock,
    })
}

/// Runs `module` on a controlled copy of the project. `data` is the engine's
/// own folder.
pub fn run(
    podman: &Podman,
    module: &Module,
    root: &Path,
    entries: &[Entry],
    data: &Path,
    key: &[u8],
) -> Result<Run, RunError> {
    let InRoom {
        outcome,
        staged,
        files,
        fingerprint,
        _workspace,
        _lock,
    } = in_room(podman, module, root, entries, data)?;

    let found = ended_well(module, &outcome)?;
    let options = sarif::Options {
        module: &module.name,
        severity: module.severity,
        keep_messages: module.keep_messages,
        title_from_message: module.title_from_message,
        omits_empty_results: module.omits_empty_results,
        given: &staged.hashes,
        renamed: &staged.renamed,
    };
    let mut parsed = sarif::parse(&outcome.stdout, &options)?;
    let passed = passed_over(&module.tool.skips_said, &outcome.stderr, &staged);
    parsed.troubled.extend(passed.files);
    let mut incomplete = parsed.incomplete;
    if passed.unnamed {
        incomplete.push("the tool passed over a part of the files".to_owned());
    }
    let mut unfinished = parsed.unfinished;
    // The text is not kept: it can quote the project.
    let complained = module.tool.errors_on_stderr && !outcome.stderr.is_empty();
    if found && parsed.findings.is_empty() {
        return Err(RunError::Contradiction);
    }
    if !found && !module.tool.found_codes.is_empty() && !parsed.findings.is_empty() {
        incomplete.push("the exit code and the report disagree".to_owned());
        unfinished = true;
    }
    if complained {
        incomplete.push("the tool wrote errors: a part may not have been looked at".to_owned());
        unfinished = true;
    }

    let observations = anchored(parsed.findings, &files, &staged, key);
    // What it could not read was not examined: nothing known of it is dropped.
    let mut given = staged.hashes.clone();
    given.retain(|path, _| !parsed.troubled.contains(path));
    let suppression = |path, what: String| Suppression {
        module: module.name.clone(),
        path,
        what,
    };
    let mut suppressions: Vec<Suppression> = staged
        .neutralized
        .iter()
        .map(|path| {
            suppression(
                path.clone(),
                "a settings file of the tool; it was not obeyed".into(),
            )
        })
        .collect();
    suppressions.extend(staged.marked.iter().map(|(path, marker)| {
        suppression(
            path.clone(),
            format!("a \"{marker}\" comment; it was not obeyed"),
        )
    }));
    Ok(Run {
        observations,
        suppressions,
        files: staged.files,
        left_out: staged.missing(),
        why_left_out: staged
            .left_out
            .iter()
            .map(|(why, n)| format!("{n} {why}"))
            .collect(),
        changed: staged.changed,
        incomplete,
        unfinished,
        given,
        troubled: parsed.troubled.len() as u64,
        fingerprint,
    })
}

/// What a tool said it did not look at.
#[derive(Debug, Default, PartialEq, Eq)]
struct PassedOver {
    files: BTreeSet<RelPath>,
    /// Something of it could not be told apart.
    unnamed: bool,
}

fn passed_over(phrases: &[String], said: &str, staged: &Staged) -> PassedOver {
    let mut passed = PassedOver::default();
    for line in said.lines() {
        if !phrases.iter().any(|p| line.contains(p.as_str())) {
            continue;
        }
        let named = line
            .split_once("path=")
            .and_then(|(_, rest)| rest.trim().trim_matches('"').strip_prefix("/work/"))
            .unwrap_or_default();
        // Inside an archive the name goes on after a `!`, and a file may have
        // one in its own name: every file it can be is taken as passed over.
        let ends = named.match_indices('!').map(|(at, _)| at);
        let mut found = false;
        for end in ends.chain([named.len()]) {
            let name =
                RelPath::from_bytes(named.get(..end).unwrap_or_default().as_bytes().to_vec());
            let path = staged.renamed.get(&name).cloned().unwrap_or(name);
            if staged.hashes.contains_key(&path) {
                passed.files.insert(path);
                found = true;
            }
        }
        passed.unnamed |= !found;
    }
    // Only the end of it is kept: warnings may have been lost.
    if !phrases.is_empty() && said.len() >= rustcry_rooms::ERRORS_KEPT {
        passed.unnamed = true;
    }
    passed
}

/// Each finding with the file and line the tool saw, read from its copy.
fn anchored(findings: Vec<Finding>, files: &Path, staged: &Staged, key: &[u8]) -> Vec<Observation> {
    // The name in the copy of each file that was given another one.
    let copies: BTreeMap<&RelPath, &RelPath> = staged
        .renamed
        .iter()
        .map(|(copy, original)| (original, copy))
        .collect();
    // One file in memory at a time, however many results there are.
    let mut by_file: BTreeMap<&RelPath, Vec<(usize, u32)>> = BTreeMap::new();
    for (at, finding) in findings.iter().enumerate() {
        if let Some(line) = finding.line {
            by_file.entry(&finding.path).or_default().push((at, line));
        }
    }
    let mut anchors: Vec<Option<Anchor>> = findings.iter().map(|_| None).collect();
    for (path, wanted) in by_file {
        let name = copies.get(path).copied().unwrap_or(path);
        let file = files.join(OsStr::from_bytes(name.as_bytes()));
        let Ok(content) = fs::read(file) else {
            continue;
        };
        let lines = Lines::of(&content);
        for (at, line) in wanted {
            if let Some(anchor) = anchors.get_mut(at) {
                *anchor = lines.anchor(line, key);
            }
        }
    }
    findings
        .into_iter()
        .zip(anchors)
        .map(|(finding, anchor)| Observation {
            file_sha256: staged.hashes.get(&finding.path).cloned(),
            finding,
            anchor,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_the_tool_says_it_passed_over_is_not_taken_as_examined() {
        let path = |p: &str| RelPath::from_bytes(p.as_bytes().to_vec());
        let mut staged = Staged::default();
        for name in ["a b/n5.zip", "enc.zip", "old.png"] {
            staged.hashes.insert(path(name), "0".repeat(64));
        }
        staged
            .renamed
            .insert(path("rustcry-flat/1.rustcry-renamed"), path("old.png"));
        let phrases = vec!["skipping ".to_owned(), "could not read".to_owned()];
        // The lines the tool writes, without its colours.
        let said = "5:18PM WRN skipping archive: exceeds max archive depth max_archive_depth=4 path=/work/a b/n5.zip!n4.zip
             5:18PM ERR could not read file error=\"zip: not a valid zip file\" path=/work/enc.zip!../plain.env
             5:18PM WRN skipping file path=\"/work/rustcry-flat/1.rustcry-renamed\"
             5:18PM WRN leaks found: 1\n";
        let passed = passed_over(&phrases, said, &staged);
        assert_eq!(
            passed.files,
            BTreeSet::from([path("a b/n5.zip"), path("enc.zip"), path("old.png")])
        );
        assert!(!passed.unnamed);
        // Nor is a warning that may have been lost.
        let long = "x".repeat(rustcry_rooms::ERRORS_KEPT);
        assert!(passed_over(&phrases, &long, &staged).unnamed);
        // A `!` can be part of a name.
        staged.hashes.insert(path("data"), "0".repeat(64));
        staged.hashes.insert(path("data!copy.zip"), "0".repeat(64));
        let both = passed_over(
            &phrases,
            "WRN skipping file path=/work/data!copy.zip\n",
            &staged,
        );
        assert_eq!(
            both.files,
            BTreeSet::from([path("data"), path("data!copy.zip")])
        );
        // One that cannot be told apart is not let pass.
        assert!(passed_over(&phrases, "WRN skipping something\n", &staged).unnamed);
        assert_eq!(passed_over(&[], said, &staged), PassedOver::default());
    }

    #[test]
    fn no_two_modules_share_a_file() {
        let data = std::path::Path::new("/data");
        let module = crate::builtin().unwrap().into_iter().next().unwrap();
        let mut all = std::collections::BTreeSet::new();
        let names = ["a", "a.b", "a.c", "a.lock", "a.new"];
        for name in names {
            let mut module = module.clone();
            module.name = name.to_owned();
            all.extend([
                super::record(data, &module),
                super::lock_file(data, &module),
                super::next_record(data, &module),
            ]);
        }
        assert_eq!(all.len(), names.len() * 3);
    }

    #[test]
    fn built_in_modules_are_valid_and_fingerprinted() {
        let modules = crate::builtin().unwrap();
        assert!(!modules.is_empty());
        for module in &modules {
            assert!(
                module.passport.is_some()
                    && (module.explain.is_some() || module.produces == crate::Produces::Facts),
                "{}",
                module.name
            );
            let mut edited = module.clone();
            edited.files.insert("rules.extra".into(), "x".into());
            assert_ne!(
                edited.fingerprint(""),
                module.fingerprint(""),
                "a rule file changes it"
            );
            assert_ne!(
                module.fingerprint("1"),
                module.fingerprint("2"),
                "new data changes it"
            );
            assert_eq!(module.fingerprint("1"), module.clone().fingerprint("1"));
        }
    }
}
