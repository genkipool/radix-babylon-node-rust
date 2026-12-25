//! Files replaced whole or not at all, by a user that may be root in a folder that may be
//! another user's: no link found there is ever followed.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{Error, ErrorKind, Read as _, Result, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, fchown};
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;

/// Replaces `path` with `text`: written beside it, synced, then renamed over it, so a crash leaves
/// the old file or the new one, never half of each. The previous file is kept as `<path>.bak`.
/// Both keep the file's permissions, owner and group, so a file the node's user reads stays
/// readable to it when root edits it.
///
/// # Errors
/// When the file cannot be read (a link, or anything that is not a file, is refused), written or
/// renamed; the old file is then untouched.
pub fn replace_atomically(path: &Path, text: &str) -> Result<()> {
    let dir = folder_of(path);
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    // Not blocking: a pipe left under this name must not hold the command.
    let flags = OFlags::NOFOLLOW.union(OFlags::NONBLOCK);
    let mut now = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)?;
    let like = now.metadata()?;
    if !like.is_file() {
        return Err(Error::from(ErrorKind::InvalidInput));
    }
    let mut old = Vec::new();
    now.read_to_end(&mut old)?;
    let tmp = dir.join(format!(".{name}.tmp"));
    let bak = dir.join(format!("{name}.bak"));
    for (contents, target) in [(old.as_slice(), bak.as_path()), (text.as_bytes(), path)] {
        fresh(&tmp, contents, 0o600, Some(&like))?;
        std::fs::rename(&tmp, target)?;
    }
    File::open(dir)?.sync_all()
}

/// Writes `path` whole or not at all, created with `mode` if it is new: a temporary file beside
/// it, synced, renamed over it, then the folder synced, so after a crash the file is the old one
/// or the new one and the rename itself survives. For files whose loss or half-write matters
/// (the permission to prune history, an export manifest, a stamp).
///
/// # Errors
/// When the temporary file cannot be written or renamed; `path` is then untouched.
pub fn write_whole(path: &Path, text: &str, mode: u32) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fresh(&tmp, text.as_bytes(), mode, None)?;
    std::fs::rename(&tmp, path)?;
    File::open(folder_of(path))?.sync_all()
}

/// Writes and syncs a new file, with the permissions, owner and group of `like` when given. Its
/// name is predictable, so what is already there is removed and never opened: through a link
/// planted under that name root would write, and give another owner, to any file of the machine.
fn fresh(path: &Path, contents: &[u8], mode: u32, like: Option<&Metadata>) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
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
