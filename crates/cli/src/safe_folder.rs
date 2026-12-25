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
        Self::walk(path, &|owner| trusted(owner, me))
    }

    fn walk(path: &Path, trusted: &dyn Fn(u32) -> bool) -> Result<Self> {
        let start = if path.is_absolute() { "/" } else { "." };
        let step = OFlags::PATH.union(OFlags::CLOEXEC);
        let mut at = rustix::fs::open(start, step, Mode::empty())?;
        let mut left = names(path);
        let mut links = 0;
        while let Some(name) = left.pop() {
            let next = rustix::fs::openat(&at, &name, step.union(OFlags::NOFOLLOW), Mode::empty())?;
            let found = rustix::fs::fstat(&next)?;
            if FileType::from_raw_mode(found.st_mode) != FileType::Symlink {
                at = next;
                continue;
            }
            links += 1;
            if links > MOST_LINKS || !trusted(found.st_uid) {
                return Err(Error::from(ErrorKind::InvalidInput));
            }
            let to = rustix::fs::readlinkat(&next, "", Vec::new())?;
            let to = PathBuf::from(OsString::from_vec(to.into_bytes()));
            if to.is_absolute() {
                at = rustix::fs::open("/", step, Mode::empty())?;
            }
            left.extend(names(&to));
        }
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

/// Whether `me` follows a link that `owner` made.
const fn trusted(owner: u32, me: u32) -> bool {
    owner == 0 || owner == me
}

/// The names of `path`, the first one last, as [`Folder::walk`] takes them.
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
