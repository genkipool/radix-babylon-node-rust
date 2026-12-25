//! A folder opened step by step and then held open. Root works in folders that may be another
//! user's: a path asked about and used later by name can lead somewhere else by then, an open
//! folder cannot.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};

/// As many links as the kernel itself follows in one path.
const MOST_LINKS: u32 = 40;

pub(crate) struct Folder(OwnedFd);

impl Folder {
    /// Opens `path`. A link on the way is followed only when root or whoever runs this made it:
    /// any other user's could lead root to a folder of that user's choice.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let me = rustix::process::geteuid().as_raw();
        Self::open_trusting(path, &|owner| trusted(owner, me))
    }

    fn open_trusting(path: &Path, trusted: &dyn Fn(u32) -> bool) -> Result<Self> {
        let at = step_through(path, &mut |step| {
            if step.link && !trusted(step.owner) {
                return Err(Error::from(ErrorKind::InvalidInput));
            }
            Ok(())
        })?;
        let held = OFlags::DIRECTORY.union(OFlags::CLOEXEC);
        Ok(Self(rustix::fs::openat(&at, ".", held, Mode::empty())?))
    }

    /// Opens the file `name` of this folder; a link under that name is never followed.
    pub(crate) fn file(&self, name: &OsStr, flags: OFlags, mode: u32) -> Result<File> {
        let flags = flags.union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);
        let file = rustix::fs::openat(&self.0, name, flags, Mode::from_raw_mode(mode))?;
        Ok(File::from(file))
    }

    pub(crate) fn remove(&self, name: &OsStr) -> Result<()> {
        Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::empty())?)
    }

    pub(crate) fn rename(&self, from: &OsStr, to: &OsStr) -> Result<()> {
        Ok(rustix::fs::renameat(&self.0, from, &self.0, to)?)
    }

    pub(crate) fn sync(&self) -> Result<()> {
        Ok(rustix::fs::fsync(&self.0)?)
    }
}

/// What [`step_through`] found under one name.
struct Step<'a> {
    path: &'a Path,
    owner: u32,
    mode: u32,
    link: bool,
    /// Nothing comes after it.
    last: bool,
}

/// Goes to `path` one name at a time, following links itself, and shows `see` every folder and
/// every link it goes through; an error of `see` ends it. What is at the end, open.
fn step_through(path: &Path, see: &mut dyn FnMut(&Step<'_>) -> Result<()>) -> Result<OwnedFd> {
    let step = OFlags::PATH.union(OFlags::CLOEXEC);
    let open = |start: &str| rustix::fs::open(start, step, Mode::empty());
    let start = if path.is_absolute() { "/" } else { "." };
    let (mut at, mut so_far) = (open(start)?, PathBuf::from(start));
    let mut left = names(path);
    let mut links = 0;
    let mut show = |fd: &OwnedFd, path: &Path, last: bool| -> Result<bool> {
        let found = rustix::fs::fstat(fd)?;
        let link = FileType::from_raw_mode(found.st_mode) == FileType::Symlink;
        see(&Step {
            path,
            owner: found.st_uid,
            mode: found.st_mode,
            link,
            last,
        })?;
        Ok(link)
    };
    show(&at, &so_far, left.is_empty())?;
    while let Some(name) = left.pop() {
        let next = rustix::fs::openat(&at, &name, step.union(OFlags::NOFOLLOW), Mode::empty())?;
        let here = so_far.join(&name);
        if !show(&next, &here, left.is_empty())? {
            (at, so_far) = (next, here);
            continue;
        }
        links += 1;
        if links > MOST_LINKS {
            return Err(Error::from(ErrorKind::InvalidInput));
        }
        let to = rustix::fs::readlinkat(&next, "", Vec::new())?;
        let to = PathBuf::from(OsString::from_vec(to.into_bytes()));
        if to.is_absolute() {
            (at, so_far) = (open("/")?, PathBuf::from("/"));
        }
        left.extend(names(&to));
    }
    Ok(at)
}

/// The first folder or link on the way to `path`, or `path` itself, that the user `uid` could
/// change, and so lead root elsewhere: one it owns, or one its group or anybody can write in,
/// whichever the group is (an access list shows there too). Above `path` a sticky bit is enough:
/// what is inside already is not that user's to rename, though what is missing is its to make. Whoever asks looks by itself: that
/// user's own processes could answer anything. What cannot be looked at counts as `path` being
/// open.
#[must_use]
pub fn first_open_folder(uid: u32, path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return Some(path.to_owned());
    }
    let (mut open, mut shared) = (None, None);
    let end = step_through(path, &mut |step| {
        let writable = !step.link && step.mode & 0o022 != 0;
        let kept = !step.last && step.mode & 0o1000 != 0;
        if step.owner == uid || (writable && !kept) {
            open = Some(step.path.to_owned());
            return Err(Error::from(ErrorKind::PermissionDenied));
        }
        shared = writable.then(|| step.path.to_owned());
        Ok(())
    });
    match end {
        Err(e) if open.is_none() && e.kind() == ErrorKind::NotFound => shared,
        Err(_) if open.is_none() => Some(path.to_owned()),
        _ => open,
    }
}

/// Whether `me` follows a link that `owner` made.
const fn trusted(owner: u32, me: u32) -> bool {
    owner == 0 || owner == me
}

/// The names of `path`, the first one last, as [`step_through`] takes them.
fn names(path: &Path) -> Vec<OsString> {
    path.components()
        .rev()
        .filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir))
        .map(|c| c.as_os_str().to_owned())
        .collect()
}

#[cfg(test)]
#[path = "safe_folder_tests.rs"]
mod tests;
