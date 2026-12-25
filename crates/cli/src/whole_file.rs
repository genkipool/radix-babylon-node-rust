//! Files replaced whole or not at all, by a user that may be root in a folder that may be
//! another user's: no link that user left is ever followed, not on the way to the folder either.

use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{Error, ErrorKind, Read as _, Result, Write as _};
use std::os::unix::fs::{MetadataExt as _, fchown};
use std::path::Path;

use rustix::fs::OFlags;

use crate::safe_folder::Folder;

/// Replaces `path`, whose text was `was` when it was read, with `text`: written beside it,
/// synced, then renamed over it, so a crash leaves the old file or the new one, never half of
/// each. The previous file is kept as `<path>.bak`. Both keep the file's permissions, owner and
/// group, so a file the node's user reads stays readable to it when root edits it.
///
/// # Errors
/// When the file cannot be read, written or renamed; `InvalidInput` when it is not a file or
/// another user's link is on the way; `InvalidData` when it no longer holds `was`: `text` was
/// made from another file, or somebody else changed this one. The old file is then untouched.
pub fn replace_atomically(path: &Path, was: &str, text: &str) -> Result<()> {
    let folder = Folder::open(folder_of(path))?;
    let name = path.file_name().unwrap_or_default();
    // Not blocking: a pipe left under this name must not hold the command.
    let mut now = folder.file(name, OFlags::NONBLOCK, 0).map_err(|e| {
        if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
            return Error::from(ErrorKind::InvalidInput);
        }
        e
    })?;
    let like = now.metadata()?;
    if !like.is_file() {
        return Err(Error::from(ErrorKind::InvalidInput));
    }
    let mut old = Vec::new();
    now.read_to_end(&mut old)?;
    if old != was.as_bytes() {
        return Err(Error::from(ErrorKind::InvalidData));
    }
    let tmp = joined(&[OsStr::new("."), name, OsStr::new(".tmp")]);
    let bak = joined(&[name, OsStr::new(".bak")]);
    for (contents, target) in [(old.as_slice(), bak.as_os_str()), (text.as_bytes(), name)] {
        fresh(&folder, &tmp, contents, 0o600, Some(&like))?;
        folder.rename(&tmp, target)?;
    }
    folder.sync()
}

/// Writes `path` whole or not at all, created with `mode` if it is new: a temporary file beside
/// it, synced, renamed over it, then the folder synced, so after a crash the file is the old one
/// or the new one and the rename itself survives. For files whose loss or half-write matters
/// (the permission to prune history, an export manifest, a stamp).
///
/// # Errors
/// When the temporary file cannot be written or renamed; `path` is then untouched.
pub fn write_whole(path: &Path, text: &str, mode: u32) -> Result<()> {
    let folder = Folder::open(folder_of(path))?;
    let name = path.file_name().unwrap_or_default();
    let tmp = joined(&[name, OsStr::new(".tmp")]);
    fresh(&folder, &tmp, text.as_bytes(), mode, None)?;
    folder.rename(&tmp, name)?;
    folder.sync()
}

fn joined(parts: &[&OsStr]) -> OsString {
    parts.iter().copied().collect()
}

/// Writes and syncs a new file, with the permissions, owner and group of `like` when given. Its
/// name is predictable, so what is already there is removed and never opened: through a link
/// planted under that name root would write, and give another owner, to any file of the machine.
fn fresh(
    folder: &Folder,
    name: &OsStr,
    contents: &[u8],
    mode: u32,
    like: Option<&Metadata>,
) -> Result<()> {
    match folder.remove(name) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let new = OFlags::WRONLY.union(OFlags::CREATE).union(OFlags::EXCL);
    let mut file = folder.file(name, new, mode)?;
    if let Some(like) = like {
        keep_owner(&file, like)?;
        file.set_permissions(like.permissions())?;
    }
    file.write_all(contents)?;
    file.sync_all()
}

/// The folder that holds `path`: `.` for a bare file name, whose parent is empty.
fn folder_of(path: &Path) -> &Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Gives `file` the owner and group of `like`, when they differ (only root can, and only root
/// meets a file of another user it may write).
fn keep_owner(file: &File, like: &Metadata) -> Result<()> {
    let now = file.metadata()?;
    if (now.uid(), now.gid()) == (like.uid(), like.gid()) {
        return Ok(());
    }
    fchown(file, Some(like.uid()), Some(like.gid()))
}

#[cfg(test)]
#[path = "whole_file_tests.rs"]
mod tests;
