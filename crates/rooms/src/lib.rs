//! Closed rooms: running an external tool where it cannot harm the machine.
//!
//! A room has no network, a read-only file system, no privileges, an
//! unprivileged user and bounded memory, processes and time. It sees only what
//! is mounted into it, read-only. Images are named by digest, and nothing is
//! ever downloaded while a tool looks at a project.
//!
//! Tools that need data, such as a database of known flaws, get it beforehand
//! with [`Podman::fetch`]: that room has the network and cannot be given a
//! project.

use std::{
    env,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// Label put on every container the engine starts.
pub const LABEL: &str = "org.rustcry.room";

/// Extra time given to the container engine after the room's own time limit.
const GRACE: Duration = Duration::from_secs(30);

/// Why a room could not be used.
#[derive(Debug, thiserror::Error)]
pub enum RoomError {
    /// The image is not named by its digest.
    #[error("image must be pinned by digest: {0}")]
    NotPinned(String),
    /// A host path cannot be expressed as a mount.
    #[error("a path or name cannot be mounted")]
    BadMount(PathBuf),
    /// Podman is there and does not work.
    #[error("Podman could not answer (code {0}); `podman info` shows why")]
    Unusable(i32),
    /// Podman runs with administrator rights.
    #[error("Podman runs as administrator; run rustcry without sudo")]
    Administrator,
    /// An image could not be downloaded. What Podman wrote is not repeated.
    #[error("the image could not be downloaded (code {code}, {stderr_bytes} bytes of error text)")]
    Pull {
        /// Exit code, or -1 when there is none.
        code: i32,
        /// Size of its error output.
        stderr_bytes: usize,
    },
    /// The person asked it to stop.
    #[error("cancelled before it finished")]
    Cancelled,
    /// The container engine could not be started.
    #[error("cannot run the container engine: {0}")]
    Io(#[from] std::io::Error),
    /// The tool did not finish in time and was stopped.
    #[error("stopped after {0} seconds")]
    TimedOut(u64),
    /// The tool wrote more than allowed.
    #[error("the tool wrote more than {0} bytes")]
    TooMuchOutput(u64),
}

/// What to run and what it may use.
#[derive(Clone, Debug)]
pub struct Room<'a> {
    /// Container name, from [`new_name`]. The caller can record it, to remove
    /// the room if this process dies.
    pub name: &'a str,
    /// Image reference ending in `@sha256:…`.
    pub image: &'a str,
    /// Arguments given to the image. They are never read by a shell.
    pub args: &'a [String],
    /// Host folders, mounted read-only at the given place.
    pub mounts: &'a [(&'a Path, &'a str)],
    /// Volume of downloaded data, mounted read-only at `/data`.
    pub data: Option<&'a str>,
    /// Environment variables of the tool.
    pub env: &'a [(String, String)],
    /// Size of the scratch folder `/tmp`.
    pub tmp_mib: u32,
    /// Whether programs may run from `/tmp`; some tools unpack themselves.
    pub tmp_exec: bool,
    /// Memory limit, without extra swap.
    pub memory_mib: u32,
    /// Most processes.
    pub processes: u32,
    /// Processor cores.
    pub cpus: u32,
    /// Time limit.
    pub timeout: Duration,
    /// Most bytes accepted on standard output.
    pub max_output: u64,
}

/// What to download for a tool. There is deliberately no way to mount a
/// project here.
#[derive(Clone, Debug)]
pub struct Download<'a> {
    /// Container name, from [`new_name`], recorded by the caller as for
    /// [`Room::name`].
    pub name: &'a str,
    /// Image reference ending in `@sha256:…`.
    pub image: &'a str,
    /// Arguments given to the image.
    pub args: &'a [String],
    /// Environment variables.
    pub env: &'a [(String, String)],
    /// The engine's own files for the tool, mounted read-only at `/module`.
    pub settings: Option<&'a Path>,
    /// Volume that receives the data at `/data`.
    pub volume: &'a str,
    /// Memory limit.
    pub memory_mib: u32,
    /// Time limit.
    pub timeout: Duration,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Work,
    Download,
}

/// How much of the end of standard error is kept.
pub const ERRORS_KEPT: usize = 8 * 1024;

/// What a finished room produced.
#[derive(Debug)]
pub struct Outcome {
    /// Exit code of the tool. 137 usually means the memory limit was reached.
    pub code: Option<i32>,
    /// Standard output.
    pub stdout: Vec<u8>,
    /// The end of standard error. Untrusted text.
    pub stderr: String,
}

/// A name no other room has.
pub fn new_name() -> String {
    format!("rustcry-{}", uuid::Uuid::new_v4().simple())
}

/// Whether the reference names an image by its content.
pub fn is_pinned(image: &str) -> bool {
    !image.starts_with('-')
        && image.split_once("@sha256:").is_some_and(|(name, digest)| {
            !name.is_empty() && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

fn is_room_name(name: &str) -> bool {
    name.strip_prefix("rustcry-")
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Names that cannot be taken for options or host paths.
fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// The Podman program of this machine.
#[derive(Clone, Debug)]
pub struct Podman {
    program: PathBuf,
    stop: Option<Arc<AtomicBool>>,
}

impl Podman {
    /// Looks for Podman in the absolute entries of `PATH`.
    pub fn find() -> Option<Self> {
        env::split_paths(&env::var_os("PATH")?)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("podman"))
            .find(|file| file.is_file())
            .map(|program| Self {
                program,
                stop: None,
            })
    }

    /// Rooms of this one are removed as soon as `stop` is set.
    #[must_use]
    pub fn stopping(mut self, stop: Arc<AtomicBool>) -> Self {
        self.stop = Some(stop);
        self
    }

    fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|s| s.load(Ordering::SeqCst))
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.current_dir("/").stdin(Stdio::null());
        command
    }

    /// Fails unless Podman says it runs without administrator rights. The rooms
    /// are only as closed as this makes them, so nothing else is taken as yes.
    pub fn require_rootless(&self) -> Result<(), RoomError> {
        let output = self
            .command()
            .args(["info", "--format", "{{.Host.Security.Rootless}}"])
            .stderr(Stdio::null())
            .output()?;
        match (output.status.code(), output.stdout.trim_ascii()) {
            (Some(0), b"true") => Ok(()),
            (Some(0), b"false") => Err(RoomError::Administrator),
            (code, _) => Err(RoomError::Unusable(code.unwrap_or(-1))),
        }
    }

    /// Whether the image is already on this machine. An error means that it
    /// could not be told, which is not the same as no.
    pub fn has_image(&self, image: &str) -> Result<bool, RoomError> {
        Ok(is_pinned(image) && self.exists("image", image)?)
    }

    /// Asks Podman whether something exists. Nothing it writes is passed on:
    /// its errors can hold the address and password of a proxy.
    fn exists(&self, kind: &str, name: &str) -> Result<bool, RoomError> {
        let status = self
            .command()
            .args([kind, "exists", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        match status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            code => Err(RoomError::Unusable(code.unwrap_or(-1))),
        }
    }

    /// Downloads an image. This uses the network, so only call it when the
    /// person asked for it.
    pub fn pull(&self, image: &str) -> Result<(), RoomError> {
        if !is_pinned(image) {
            return Err(RoomError::NotPinned(image.to_owned()));
        }
        let mut command = self.command();
        command.args(["pull", "--quiet", image]);
        let pulled = bounded(command, PULL_LIMIT)?;
        match pulled.status {
            Some(status) if status.success() => Ok(()),
            status => Err(RoomError::Pull {
                code: status.and_then(|s| s.code()).unwrap_or(-1),
                stderr_bytes: pulled.stderr.len(),
            }),
        }
    }

    /// Whether a data volume exists. An error means that it could not be told.
    pub fn has_volume(&self, volume: &str) -> Result<bool, RoomError> {
        Ok(is_plain(volume) && self.exists("volume", volume)?)
    }

    /// Removes a data volume that is no longer used. Best effort: one that a
    /// room still holds stays.
    pub fn remove_volume(&self, volume: &str) {
        if is_plain(volume) && volume.starts_with("rustcry-") {
            let _ = self
                .command()
                .args(["volume", "rm", volume])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    /// Runs a tool with the network and a writable `/data` volume, to download
    /// what it needs. `room.mounts` must hold only the engine's own files:
    /// this is why the method takes a [`Download`] and not a project.
    pub fn fetch(&self, download: &Download<'_>) -> Result<Outcome, RoomError> {
        let mounts: Vec<(&Path, &str)> = download
            .settings
            .map(|s| (s, "/module"))
            .into_iter()
            .collect();
        let room = Room {
            name: download.name,
            image: download.image,
            args: download.args,
            mounts: &mounts,
            data: Some(download.volume),
            env: download.env,
            tmp_mib: 512,
            tmp_exec: false,
            memory_mib: download.memory_mib,
            processes: 256,
            cpus: 2,
            timeout: download.timeout,
            max_output: 16 << 20,
        };
        self.execute(&room, Purpose::Download)
    }

    /// Runs one tool in a new closed room and removes the room.
    pub fn run(&self, room: &Room<'_>) -> Result<Outcome, RoomError> {
        self.execute(room, Purpose::Work)
    }

    /// The arguments that close the room.
    fn arguments(room: &Room<'_>, name: &str, purpose: Purpose) -> Result<Vec<String>, RoomError> {
        if !is_pinned(room.image) {
            return Err(RoomError::NotPinned(room.image.to_owned()));
        }
        let memory = format!("{}m", room.memory_mib);
        let mut args: Vec<String> = [
            "run",
            "--rm",
            "--pull=never",
            "--read-only",
            "--read-only-tmpfs=false",
            // An image must not add writable places of its own.
            "--image-volume=ignore",
            "--cap-drop=all",
            "--security-opt=no-new-privileges",
            "--user=65534:65534",
            "--http-proxy=false",
            "--no-hosts",
            "--hostname=room",
            // Output is never copied into the system's logs.
            "--log-driver=none",
            "--env=HOME=/tmp",
        ]
        .map(str::to_owned)
        .to_vec();
        let exec = if room.tmp_exec { "exec" } else { "noexec" };
        args.extend([
            format!(
                "--network={}",
                if purpose == Purpose::Download {
                    "private"
                } else {
                    "none"
                }
            ),
            format!("--tmpfs=/tmp:rw,{exec},size={}m", room.tmp_mib),
            format!("--name={name}"),
            format!("--label={LABEL}={name}"),
            format!("--memory={memory}"),
            format!("--memory-swap={memory}"),
            format!("--pids-limit={}", room.processes),
            format!("--cpus={}", room.cpus),
            format!("--timeout={}", room.timeout.as_secs().max(1)),
        ]);
        for (host, guest) in room.mounts {
            // A comma would add options to the mount.
            let source = host
                .to_str()
                .filter(|s| host.is_absolute() && !s.contains(','))
                .ok_or_else(|| RoomError::BadMount(host.to_path_buf()))?;
            args.push(format!("--mount=type=bind,src={source},dst={guest},ro"));
        }
        if let Some(volume) = room.data {
            if !is_plain(volume) {
                return Err(RoomError::BadMount(PathBuf::from(volume)));
            }
            // `U` gives the volume to the unprivileged user while it is filled.
            let mode = if purpose == Purpose::Download {
                "U"
            } else {
                "ro"
            };
            args.push(format!("--volume={volume}:/data:{mode}"));
        }
        for (key, value) in room.env {
            args.push(format!("--env={key}={value}"));
        }
        args.push(room.image.to_owned());
        args.extend_from_slice(room.args);
        Ok(args)
    }

    fn execute(&self, room: &Room<'_>, purpose: Purpose) -> Result<Outcome, RoomError> {
        let name = room.name;
        if !is_room_name(name) {
            return Err(RoomError::BadMount(PathBuf::from(name)));
        }
        let args = Self::arguments(room, name, purpose)?;
        if self.stopped() {
            return Err(RoomError::Cancelled);
        }
        let started = Instant::now();
        let child = self
            .command()
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let max = room.max_output;
        let limit = room.timeout + GRACE;
        let Watched {
            status,
            stdout,
            overflow,
            stderr,
        } = watched(
            child,
            limit,
            max,
            || self.stopped(),
            || {
                self.remove(name);
            },
        )?;

        if self.stopped() {
            self.remove(name);
            return Err(RoomError::Cancelled);
        }
        let code = status.and_then(|s| s.code());
        // The container engine reports its own time limit as a failure.
        if status.is_none() || (code != Some(0) && started.elapsed() >= room.timeout) {
            self.remove(name);
            return Err(RoomError::TimedOut(room.timeout.as_secs()));
        }
        if overflow {
            return Err(RoomError::TooMuchOutput(max));
        }
        Ok(Outcome {
            code,
            stdout,
            stderr,
        })
    }

    /// Removes one room by its exact name. Names that are not rooms of the
    /// engine are refused, so no other container is ever touched.
    ///
    /// Says whether it is known to be gone. A room that was never there counts.
    pub fn remove(&self, name: &str) -> bool {
        if !is_room_name(name) {
            return true;
        }
        let mut command = self.command();
        // By label, so that a container of someone else with the same name is
        // left alone.
        command.args(["rm", "--force", &format!("--filter=label={LABEL}={name}")]);
        bounded(command, REMOVE_LIMIT)
            .is_ok_and(|removed| removed.status.is_some_and(|s| s.success()))
    }
}

/// How long a download may take before it is given up.
const PULL_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// How long removing a room may take.
const REMOVE_LIMIT: Duration = Duration::from_secs(60);

/// Runs a program of the system for no longer than `limit`, keeping a bounded
/// part of what it writes.
fn bounded(mut command: Command, limit: Duration) -> std::io::Result<Watched> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    watched(child, limit, 64 * 1024, || false, || {})
}

/// What a program says of itself, when it ends well within `limit`.
#[must_use]
pub fn answer_of(program: &Path, args: &[&str], limit: Duration) -> Option<Vec<u8>> {
    let mut command = Command::new(program);
    command.args(args).current_dir("/");
    let done = bounded(command, limit).ok()?;
    done.status?.success().then_some(done.stdout)
}

/// What a child process did.
struct Watched {
    /// Nothing when it was stopped here.
    status: Option<ExitStatus>,
    stdout: Vec<u8>,
    /// Whether it wrote more than was kept.
    overflow: bool,
    stderr: String,
}

/// Waits for a child, keeping a bounded part of what it writes, and stops it
/// when `stop` is set or `limit` passes. `remove` takes away what outlives the
/// process; it is called before and after the child is killed, for it may have
/// been made in between.
fn watched(
    mut child: Child,
    limit: Duration,
    max: u64,
    stopped: impl Fn() -> bool,
    remove: impl Fn(),
) -> std::io::Result<Watched> {
    let started = Instant::now();
    let out = child
        .stdout
        .take()
        .map(|pipe| thread::spawn(move || read_head(pipe, max)));
    let err = child
        .stderr
        .take()
        .map(|pipe| thread::spawn(move || read_tail(pipe)));
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if stopped() || started.elapsed() > limit {
            remove();
            // The process may already be gone.
            let _ = child.kill();
            let _ = child.wait();
            remove();
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let (stdout, overflow) = out.and_then(|t| t.join().ok()).unwrap_or_default();
    let stderr = err.and_then(|t| t.join().ok()).unwrap_or_default();
    Ok(Watched {
        status,
        stdout,
        overflow,
        stderr,
    })
}

/// Keeps the first `max` bytes and drains the rest, so the tool never blocks.
fn read_head(mut pipe: impl Read, max: u64) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    // A read error leaves what was received, which the parser then rejects.
    let _ = pipe.by_ref().take(max).read_to_end(&mut kept);
    let rest = std::io::copy(&mut pipe, &mut std::io::sink()).unwrap_or(0);
    (kept, rest > 0)
}

/// Keeps the last few kilobytes of a stream.
fn read_tail(mut pipe: impl Read) -> String {
    let mut tail = Vec::new();
    let mut buffer = [0_u8; 4096];
    while let Ok(n) = pipe.read(&mut buffer) {
        if n == 0 {
            break;
        }
        tail.extend_from_slice(buffer.get(..n).unwrap_or_default());
        let extra = tail.len().saturating_sub(ERRORS_KEPT);
        tail.drain(..extra);
    }
    String::from_utf8_lossy(&tail).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_asked_to_stop_is_never_started() {
        let asked = Arc::new(AtomicBool::new(true));
        let podman = Podman {
            program: "/nonexistent/podman".into(),
            stop: None,
        }
        .stopping(asked);
        let args = Vec::new();
        let name = new_name();
        let room = Room {
            name: &name,
            ..room(IMAGE, &args, &[])
        };
        let outcome = podman.run(&room);
        assert!(matches!(outcome, Err(RoomError::Cancelled)), "{outcome:?}");
    }

    const IMAGE: &str =
        "example.com/tool@sha256:0000000000000000000000000000000000000000000000000000000000000000";

    fn room<'a>(image: &'a str, args: &'a [String], mounts: &'a [(&'a Path, &'a str)]) -> Room<'a> {
        Room {
            name: "n",
            image,
            args,
            mounts,
            data: None,
            env: &[],
            tmp_mib: 16,
            tmp_exec: false,
            memory_mib: 64,
            processes: 8,
            cpus: 1,
            timeout: Duration::from_secs(5),
            max_output: 10,
        }
    }

    #[test]
    fn only_pinned_images() {
        assert!(is_pinned(IMAGE));
        for bad in [
            "alpine",
            "alpine:3",
            "x@sha256:12",
            "--privileged@sha256:0000000000000000000000000000000000000000000000000000000000000000",
        ] {
            assert!(!is_pinned(bad), "{bad}");
        }
    }

    #[test]
    fn the_room_is_closed_and_project_text_cannot_open_it() {
        let args = vec!["--network=host".to_owned()];
        let built = Podman::arguments(
            &room(IMAGE, &args, &[(Path::new("/a b"), "/work")]),
            "n",
            Purpose::Work,
        )
        .unwrap();
        let image = built.iter().position(|a| a == IMAGE).unwrap();
        let (options, tool) = built.split_at(image);
        assert!(options.contains(&"--network=none".to_owned()));
        assert!(options.contains(&"--mount=type=bind,src=/a b,dst=/work,ro".to_owned()));
        // Whatever follows the image goes to the tool, not to Podman.
        assert_eq!(tool, [IMAGE, "--network=host"]);

        for bad in ["/a,rw", "relative"] {
            let mounts = [(Path::new(bad), "/work")];
            assert!(
                Podman::arguments(&room(IMAGE, &[], &mounts), "n", Purpose::Work).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_data_volume_is_never_a_host_path() {
        for bad in ["/etc", "../x", "-v", "a:b"] {
            let mut room = room(IMAGE, &[], &[]);
            room.data = Some(bad);
            assert!(
                Podman::arguments(&room, "n", Purpose::Work).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_rooms_of_the_engine_are_removed() {
        assert!(is_room_name(&new_name()));
        for other in ["db", "rustcry-", "rustcry-../x", "rustcry-web", "-a"] {
            assert!(!is_room_name(other), "{other}");
        }
    }

    #[test]
    fn output_is_bounded() {
        assert_eq!(
            read_head(&b"0123456789abc"[..], 10),
            (b"0123456789".to_vec(), true)
        );
        assert_eq!(read_head(&b"ok"[..], 10), (b"ok".to_vec(), false));
    }
}
