//! Walking a folder without ever leaving it.
//!
//! Every component is opened relative to its parent with `O_NOFOLLOW`, so a
//! link swapped in during the walk cannot redirect a read outside the root.

use rustcry_core::{inventory::EntryKind, path::RelPath, report::Limit};
use rustix::{
    fd::OwnedFd,
    fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat},
};
use std::collections::BinaryHeap;
use std::io::Read as _;
use std::path::Path;

/// Bounds that keep a hostile folder from exhausting the machine.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Most entries listed.
    pub max_entries: u64,
    /// Deepest folder entered.
    pub max_depth: usize,
    /// Largest file whose content is read.
    pub max_file_bytes: u64,
    /// Most bytes read in total.
    pub max_read_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 200_000,
            max_depth: 64,
            max_file_bytes: 32 << 20,
            max_read_bytes: 4 << 30,
        }
    }
}

/// One entry found by the walk.
pub(crate) struct Found<'a> {
    pub path: RelPath,
    pub kind: EntryKind,
    pub stat: Stat,
    pub link_target: Option<RelPath>,
    /// The folder that holds the entry, to open it safely.
    pub parent: &'a OwnedFd,
    pub name: &'a [u8],
}

/// Result of a walk.
#[derive(Default)]
pub(crate) struct Walked {
    pub limits: Vec<Limit>,
}

fn open_dir(parent: Option<&OwnedFd>, name: &[u8]) -> rustix::io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match parent {
        Some(dir) => rustix::fs::openat(dir, name, flags, Mode::empty()),
        None => rustix::fs::openat(rustix::fs::CWD, name, flags, Mode::empty()),
    }
}

/// Opens a regular file found by the walk. A file that was swapped for a pipe
/// or a device is refused without blocking.
pub(crate) fn open_file(parent: &OwnedFd, name: &[u8]) -> std::io::Result<std::fs::File> {
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(parent, name, flags, Mode::empty())?;
    if FileType::from_raw_mode(rustix::fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
        return Err(std::io::Error::other("not a regular file"));
    }
    Ok(std::fs::File::from(fd))
}

/// Opens a regular file by its path below `root`, following no link on the way.
pub(crate) fn open_inside(root: &Path, relative: &[u8]) -> std::io::Result<std::fs::File> {
    let mut components = relative.split(|b| *b == b'/').collect::<Vec<_>>();
    let Some(name) = components.pop() else {
        return Err(std::io::Error::other("empty path"));
    };
    let mut dir = open_dir(None, root.as_os_str().as_encoded_bytes())?;
    for component in components {
        if component.is_empty() || component == b".." {
            return Err(std::io::Error::other("unsafe path"));
        }
        dir = open_dir(Some(&dir), component)?;
    }
    open_file(&dir, name)
}

/// The content of one file of a folder, reached by its path below `root`
/// following no link, and no larger than `max` bytes.
pub fn read_inside(root: &Path, relative: &[u8], max: u64) -> std::io::Result<Vec<u8>> {
    let mut content = Vec::new();
    open_inside(root, relative)?
        .take(max.saturating_add(1))
        .read_to_end(&mut content)?;
    if content.len() as u64 > max {
        return Err(std::io::Error::other("larger than the size limit"));
    }
    Ok(content)
}

/// At most `room` names of a folder, sorted, and whether there were more: the
/// first ones by name, so that a cut falls at the same place every time. A
/// folder with millions of names is never held whole.
fn names(dir: &OwnedFd, room: u64) -> rustix::io::Result<(Vec<Vec<u8>>, bool)> {
    // The largest name held is on top, the first to give way.
    let mut names = BinaryHeap::new();
    let mut more = false;
    for entry in Dir::read_from(dir)? {
        let name = entry?.file_name().to_bytes().to_vec();
        if name == b"." || name == b".." {
            continue;
        }
        if u64::try_from(names.len()).unwrap_or(u64::MAX) < room {
            names.push(name);
            continue;
        }
        more = true;
        // With no room at all there is nothing to choose.
        let Some(mut largest) = names.peek_mut() else {
            break;
        };
        if name < *largest {
            *largest = name;
        }
    }
    Ok((names.into_sorted_vec(), more))
}

/// Visits every entry under `root`, in a stable order.
///
/// Folders that could not be entered are reported through `blocked`.
pub(crate) fn walk(
    root: &Path,
    limits: &Limits,
    skip: Option<(u64, u64)>,
    visit: &mut dyn FnMut(Found<'_>),
    blocked: &mut dyn FnMut(&RelPath, BlockedBy),
) -> std::io::Result<Walked> {
    let mut walked = Walked::default();
    let root_fd = open_dir(None, root.as_os_str().as_encoded_bytes())?;
    let device = rustix::fs::fstat(&root_fd)?.st_dev;
    // Every name held counts against the limit, not only the entries visited.
    let mut listed = 0_u64;
    let (root_names, more) = names(&root_fd, limits.max_entries)?;
    listed = listed.saturating_add(u64::try_from(root_names.len()).unwrap_or(u64::MAX));
    let mut cut = more;
    let mut stack = vec![(root_fd, RelPath::root(), root_names.into_iter())];
    let mut count = 0_u64;

    while let Some((dir, path, pending)) = stack.last_mut() {
        let Some(name) = pending.next() else {
            stack.pop();
            continue;
        };
        if count >= limits.max_entries {
            cut = true;
            break;
        }
        let stat = match rustix::fs::statat(&*dir, &name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            // Removed while walking: it is simply not there.
            Err(rustix::io::Errno::NOENT) => continue,
            // The folder lists names that cannot be inspected.
            Err(_) => {
                blocked(path, BlockedBy::Access);
                continue;
            }
        };
        let path = path.join(&name);
        // The engine's own data folder is never part of a project.
        if skip == Some((stat.st_dev, stat.st_ino)) {
            continue;
        }
        count += 1;
        let kind = match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile => EntryKind::File,
            FileType::Directory => EntryKind::Directory,
            FileType::Symlink => EntryKind::Symlink,
            _ => EntryKind::Special,
        };
        let link_target = (kind == EntryKind::Symlink)
            .then(|| rustix::fs::readlinkat(&*dir, &name, Vec::new()).ok())
            .flatten()
            .map(|t| RelPath::from_bytes(t.into_bytes()));
        visit(Found {
            path: path.clone(),
            kind,
            stat,
            link_target,
            parent: dir,
            name: &name,
        });
        if kind != EntryKind::Directory {
            continue;
        }
        if stat.st_dev != device {
            blocked(&path, BlockedBy::OtherFileSystem);
            continue;
        }
        if stack.len() >= limits.max_depth {
            blocked(&path, BlockedBy::Depth);
            continue;
        }
        let Some((dir, _, _)) = stack.last() else {
            break;
        };
        let room = limits.max_entries.saturating_sub(listed);
        match open_dir(Some(dir), &name).and_then(|fd| names(&fd, room).map(|n| (fd, n))) {
            Ok((fd, (inner, more))) => {
                listed = listed.saturating_add(u64::try_from(inner.len()).unwrap_or(u64::MAX));
                cut |= more;
                stack.push((fd, path, inner.into_iter()));
            }
            Err(_) => blocked(&path, BlockedBy::Access),
        }
    }
    if cut {
        walked.limits.push(Limit {
            what: "max_entries".into(),
            detail: format!("stopped after {count} entries; the rest was not seen"),
        });
    }
    Ok(walked)
}

/// Why a folder was not entered.
#[derive(Clone, Copy, Debug)]
pub(crate) enum BlockedBy {
    Access,
    Depth,
    OtherFileSystem,
}
