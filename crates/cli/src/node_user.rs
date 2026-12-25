//! The user a node's service runs as, seen from root's side: what it can open, and which
//! folders it can change. Root must not write by name in a folder that user can change: a link
//! left there leads root's write, or the owner it gives, to any file of the machine.

use crate::host::Host;
use crate::install::Service;
use crate::outcome::Refusal;
use crate::steps::step_failed;

/// Where releases go when the node's own folder is not safe for root to write in: beside
/// radixd's state folder, which is the node's user's.
pub(crate) const RELEASES_DIR: &str = "/var/lib/radixd-releases";

/// Run as the node's user, answers with the first folder it can change on the way to each path
/// given, or `no`. It can change one it owns or can write in; above the path itself a sticky bit
/// is enough, since what is inside already is root's and only its owner can rename it. Links are
/// followed one by one, asking about every folder they go through; one of that user's own, or a
/// folder it cannot look into, is an answer too.
pub(crate) const CHANGES: &str = r#"open() { echo "${1:-/}"; exit; }
for path; do
  at= rest=${path#/}/ links=0
  while [ -n "$rest" ]; do
    name=${rest%%/*} rest=${rest#*/}
    case $name in ''|.) continue;; ..) at=${at%/*}; continue;; esac
    dir=${at:-/}
    if [ -O "$dir" ] || { [ -w "$dir" ] && [ ! -k "$dir" ]; } || [ ! -x "$dir" ]; then
      open "$dir"
    fi
    if [ -L "$at/$name" ]; then
      links=$((links+1))
      [ "$links" -le 40 ] && [ "$(stat -c %u "$at/$name")" != "$(id -u)" ] || open "$at/$name"
      to=$(readlink "$at/$name") || open "$at/$name"
      case $to in /*) at=;; esac
      rest=${to#/}/$rest
    elif [ -e "$at/$name" ]; then at=$at/$name
    else continue 2
    fi
  done
  if [ -O "${at:-/}" ] || [ -w "${at:-/}" ]; then open "$at"; fi
done
echo no"#;

/// The user of a service; `None` when its unit names none, and so it runs as root. The step fails
/// when systemd does not answer: not knowing is not root.
pub(crate) fn unit_user(service: Service, host: &dyn Host) -> Result<Option<String>, Refusal> {
    let show = ["show", "-p", "User", "--value", &service.unit_name()];
    let said = host
        .command("systemctl", &show)
        .ok_or_else(|| step_failed("systemctl", &show))?;
    Ok(Some(said.trim().to_owned()).filter(|u| !u.is_empty() && u != "root"))
}

/// Whether `user` can run the distribution's `bin/core` and read its library, through every
/// folder above them: root, who asks, can open anything.
pub(crate) fn can_open(user: &str, dist: &str, host: &dyn Host) -> bool {
    let core = format!("{dist}/bin/core");
    let library = format!("{dist}/libcorerust.so");
    let test = ["test", "-x", &core, "-a", "-r", &library];
    as_user(user, &test, host).is_some()
}

/// The first folder on the way to one of `dirs`, or one of them, that `user` can change, and so
/// lead root elsewhere. A question that gets no answer counts as the last of `dirs`.
pub(crate) fn open_folder(user: &str, dirs: &[&str], host: &dyn Host) -> Option<String> {
    let ask = [&["sh", "-c", CHANGES, "sh"], dirs].concat();
    let said = as_user(user, &ask, host).unwrap_or_default();
    match said.trim() {
        "no" => None,
        "" => dirs.last().map(|d| (*d).to_owned()),
        open => Some(open.to_owned()),
    }
}

/// Whether `user` can change `dir`, its subfolder `sub` or the way to them. `None` is root.
pub(crate) fn can_redirect(user: Option<&str>, dir: &str, sub: &str, host: &dyn Host) -> bool {
    user.is_some_and(|u| open_folder(u, &[&format!("{dir}/{sub}"), dir], host).is_some())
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
