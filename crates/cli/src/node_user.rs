//! The user a node's service runs as, seen from root's side: what it can open, and which
//! folders it can change. Root must not write by name in a folder that user can change: a link
//! left there leads root's write, or the owner it gives, to any file of the machine.

use std::path::Path;

use crate::host::Host;
use crate::install::Service;
use crate::outcome::Refusal;
use crate::steps::step_failed;

/// Where releases go when the node's own folder is not safe for root to write in: beside
/// radixd's state folder, which is the node's user's.
pub(crate) const RELEASES_DIR: &str = "/var/lib/radixd-releases";

/// Run as the node's user, says `yes` when it can change one of the folders given: it owns it, or
/// can write in it. Those after `--` are the ones above, where a sticky bit is enough: what is
/// inside already is root's, and only its owner can rename it.
pub(crate) const CHANGES: &str = r#"own=1
for d; do
  if [ "$d" = -- ]; then own=; continue; fi
  if [ -O "$d" ] || { [ -w "$d" ] && { [ -n "$own" ] || [ ! -k "$d" ]; }; }; then
    echo yes; exit
  fi
done
echo no"#;

/// The user of a service; `None` when its unit names none, and so it runs as root.
pub(crate) fn unit_user(service: Service, host: &dyn Host) -> Option<String> {
    let unit = service.unit_name();
    host.command("systemctl", &["show", "-p", "User", "--value", &unit])
        .map(|u| u.trim().to_owned())
        .filter(|u| !u.is_empty() && u != "root")
}

/// Whether `user` can run the distribution's `bin/core` and read its library, through every
/// folder above them: root, who asks, can open anything.
pub(crate) fn can_open(user: &str, dist: &str, host: &dyn Host) -> bool {
    let core = format!("{dist}/bin/core");
    let library = format!("{dist}/libcorerust.so");
    let test = ["test", "-x", &core, "-a", "-r", &library];
    as_user(user, &test, host).is_some()
}

/// Whether `user` can change `dirs`, or put another folder in their place through one above
/// (`above`). A question that gets no answer counts as yes.
fn can_change(user: &str, dirs: &[&str], above: &[&str], host: &dyn Host) -> bool {
    let ask = [&["sh", "-c", CHANGES, "sh"], dirs, &["--"], above].concat();
    as_user(user, &ask, host).is_none_or(|said| said.trim() != "no")
}

/// Whether `user` can put a name in `dir` or take one away.
pub(crate) fn can_write_in(user: &str, dir: &str, host: &dyn Host) -> bool {
    can_change(user, &[dir], &[], host)
}

/// Whether `user` can change `dir`, its subfolder `sub` or the way to them. `None` is root.
pub(crate) fn can_redirect(user: Option<&str>, dir: &str, sub: &str, host: &dyn Host) -> bool {
    let Some(user) = user else {
        return false;
    };
    let above: Vec<&str> = Path::new(dir)
        .ancestors()
        .skip(1)
        .filter_map(Path::to_str)
        .collect();
    can_change(user, &[&format!("{dir}/{sub}"), dir], &above, host)
}

/// The folder whose `dist` root downloads releases to: `dir`, the node's own, unless the node's
/// user could lead the download elsewhere.
pub(crate) fn release_home(user: Option<&str>, dir: &str, host: &dyn Host) -> String {
    let dir = dir.trim_end_matches('/');
    let open = can_redirect(user, dir, "dist", host);
    if open { RELEASES_DIR } else { dir }.to_owned()
}

/// A link in `dir` that root did not make, left while the folder was another user's. The step
/// fails when `find` does: not knowing is not finding none.
pub(crate) fn planted_link(dir: &str, host: &dyn Host) -> Result<Option<String>, Refusal> {
    let inside = format!("{}/", dir.trim_end_matches('/'));
    let find = [
        &inside,
        "-maxdepth",
        "1",
        "-type",
        "l",
        "!",
        "-user",
        "root",
        "-print",
        "-quit",
    ];
    let found = host
        .command("find", &find)
        .ok_or_else(|| step_failed("find", &find))?;
    Ok(Some(found.trim().to_owned()).filter(|f| !f.is_empty()))
}

/// Runs `command` as `user`.
pub(crate) fn as_user(user: &str, command: &[&str], host: &dyn Host) -> Option<String> {
    host.command("runuser", &[&["-u", user, "--"], command].concat())
}

#[cfg(test)]
#[path = "node_user_tests.rs"]
mod tests;
