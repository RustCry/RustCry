//! Attempts to get out of a room. They need Podman and a small image:
//! `podman pull docker.io/library/alpine@sha256:…` (see `IMAGE`), then
//! `cargo test -p rustcry-rooms -- --ignored`.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

use rustcry_rooms::{Podman, Room, RoomError};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};

const IMAGE: &str = "docker.io/library/alpine@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f";

fn shell(
    script: &str,
    mounts: &[(&Path, &str)],
    seconds: u64,
) -> Result<rustcry_rooms::Outcome, RoomError> {
    let podman = Podman::find().unwrap();
    assert!(
        podman.has_image(IMAGE).unwrap(),
        "pull the test image first"
    );
    let args = ["sh", "-c", script].map(str::to_owned);
    podman.run(&Room {
        name: &rustcry_rooms::new_name(),
        image: IMAGE,
        args: &args,
        mounts,
        data: None,
        env: &[],
        tmp_mib: 16,
        tmp_exec: false,
        memory_mib: 64,
        processes: 32,
        cpus: 1,
        timeout: Duration::from_secs(seconds),
        max_output: 4096,
    })
}

fn text(script: &str, mounts: &[(&Path, &str)]) -> String {
    String::from_utf8(shell(script, mounts, 60).unwrap().stdout).unwrap()
}

#[test]
#[ignore = "needs Podman and the test image"]
fn no_network_no_privileges_no_writing() {
    let work = tempfile::tempdir().unwrap();
    fs::set_permissions(work.path(), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(work.path().join("f"), "data").unwrap();
    let out = text(
        "id -u; grep -E '^(CapEff|NoNewPrivs):' /proc/self/status; ls /sys/class/net;\
         touch /work/x 2>/dev/null || echo work-ro; touch /usr/x 2>/dev/null || echo root-ro; cat /work/f",
        &[(work.path(), "/work")],
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        [
            "65534",
            "CapEff:\t0000000000000000",
            "NoNewPrivs:\t1",
            "lo",
            "work-ro",
            "root-ro",
            "data"
        ]
    );
    assert!(!work.path().join("x").exists());
}

#[test]
#[ignore = "needs Podman and the test image"]
fn memory_and_time_are_limited() {
    let out = shell("head -c 300000000 /dev/zero | tail -n1 >/dev/null", &[], 60).unwrap();
    assert_eq!(out.code, Some(137));
    assert!(matches!(
        shell("sleep 60", &[], 3),
        Err(RoomError::TimedOut(3))
    ));
}

#[test]
#[ignore = "needs Podman and the test image"]
fn only_the_scratch_folders_can_be_written() {
    let out = text(
        "find / -xdev -type d -writable 2>/dev/null; for d in /tmp /dev/shm /run /var/tmp; do \
         touch $d/probe 2>/dev/null && echo wrote $d; done; true",
        &[],
    );
    let written: Vec<&str> = out
        .lines()
        .filter_map(|l| l.strip_prefix("wrote "))
        .collect();
    // A room that ran nothing would write nowhere and look closed.
    assert!(written.contains(&"/tmp"), "{out}");
    // `/dev/shm` counts against the memory limit and vanishes with the room.
    assert!(
        written.iter().all(|d| ["/tmp", "/dev/shm"].contains(d)),
        "{out}"
    );
}

#[test]
#[ignore = "needs Podman and the test image"]
fn endless_output_is_cut_off() {
    assert!(matches!(
        shell("head -c 100000 /dev/zero", &[], 60),
        Err(RoomError::TooMuchOutput(4096))
    ));
}

#[test]
#[ignore = "needs Podman and the test image"]
fn a_download_room_has_the_name_it_was_given_and_can_be_removed() {
    let podman = Podman::find().unwrap();
    assert!(
        podman.has_image(IMAGE).unwrap(),
        "pull the test image first"
    );
    let name = rustcry_rooms::new_name();
    let volume = format!("rustcry-test-{}", std::process::id());
    let args = ["sleep", "40"].map(str::to_owned);
    let exists = || {
        let out = std::process::Command::new("podman")
            .args(["ps", "--all", "--quiet"])
            .arg(format!("--filter=label=org.rustcry.room={name}"))
            .output()
            .unwrap();
        !out.stdout.is_empty()
    };
    let started = std::time::Instant::now();
    std::thread::scope(|scope| {
        let fetch = scope.spawn(|| {
            podman.fetch(&rustcry_rooms::Download {
                name: &name,
                image: IMAGE,
                args: &args,
                env: &[],
                settings: None,
                volume: &volume,
                memory_mib: 64,
                timeout: Duration::from_secs(60),
            })
        });
        while !exists() && started.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let seen = exists();
        podman.remove(&name);
        fetch.join().unwrap().unwrap();
        assert!(seen, "no room of that name appeared");
    });
    std::process::Command::new("podman")
        .args(["volume", "rm", &volume])
        .output()
        .unwrap();
    assert!(!exists());
    assert!(
        started.elapsed() < Duration::from_secs(35),
        "it was not removed"
    );
}
