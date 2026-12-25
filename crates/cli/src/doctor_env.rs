//! `doctor` on the node's environment file (who can read it, and whether it holds the keystore
//! password) and on the folders of the files root edits.

use std::path::Path;

use crate::doctor_cmd::{Finding, Level, finding};
use crate::host::Host;
use crate::install::Service;
use crate::launch::KEYSTORE_PASSWORD_VAR;

/// Who may read the environment file: its permission bits, its group, and the node's.
#[derive(Debug, Default)]
pub(crate) struct Readers {
    pub(crate) mode: u32,
    /// The file's group, when it could be asked.
    pub(crate) group: Option<String>,
    /// The groups of the user the node's service runs as, its own first; none for root or when no
    /// unit runs the file.
    pub(crate) node_groups: Vec<String>,
}

impl Readers {
    /// Of the environment file `env` that the node of the configuration `config` reads.
    pub(crate) fn of(env: &str, config: &str, host: &dyn Host) -> Option<Self> {
        let said = |program: &str, args: &[&str]| {
            let out = host.command(program, args)?;
            Some(out.trim().to_owned()).filter(|o| !o.is_empty())
        };
        let user = Service::of(config).and_then(|s| {
            let unit = s.unit_name();
            said("systemctl", &["show", "-p", "User", "--value", &unit])
        });
        Some(Self {
            mode: host.mode(env)?,
            group: said("stat", &["-c", "%G", env]),
            node_groups: user
                .and_then(|u| said("id", &["-Gn", &u]))
                .map_or_default(|g| g.split_whitespace().map(str::to_owned).collect()),
        })
    }

    /// The group that can read the file without being root's or the node's.
    fn other_group(&self) -> Option<&str> {
        let group = self.group.as_deref().unwrap_or("?");
        let known = group == "root" || self.node_groups.iter().any(|g| g == group);
        (self.mode & 0o070 != 0 && !known).then_some(group)
    }
}

/// The checks on the environment file: nobody but root and the node may read it (`init` writes
/// it as root's, readable by the node's group), and the password should not be in it when a
/// credential can hold it.
pub(crate) fn environment_findings(
    path: &str,
    text: &str,
    readers: Option<&Readers>,
) -> Vec<Finding> {
    let mut out = Vec::new();
    if let Some(r) = readers.filter(|r| r.mode & 0o007 != 0) {
        let mode = format!("{:o}", r.mode);
        let args = [("path", path), ("mode", mode.as_str())];
        out.push(finding(Level::Critical, "doctor-env-readable", &args));
    }
    if let Some((r, group)) = readers.and_then(|r| Some((r, r.other_group()?))) {
        let right = r.node_groups.first().map_or("root", String::as_str);
        let args = [("path", path), ("group", group), ("right", right)];
        out.push(finding(Level::Critical, "doctor-env-group", &args));
    }
    if out.is_empty() {
        out.push(finding(Level::Ok, "doctor-env-private", &[("path", path)]));
    }
    let holds_password = text.lines().any(|l| {
        l.trim_start()
            .starts_with(&format!("{KEYSTORE_PASSWORD_VAR}="))
    });
    if holds_password {
        out.push(finding(
            Level::Warning,
            "doctor-password-in-env",
            &[("path", path)],
        ));
    }
    out
}

/// The check on the folders of `files`, which root edits, and on those above them: whoever owns a
/// folder can put another in the place of any inside, whatever its own permissions. `init` gives
/// them to root; babylon-nodecli and an older radix-cli gave them to the node's user.
pub(crate) fn folder_findings(
    files: &[Option<&str>],
    user: Option<&str>,
    host: &dyn Host,
) -> Vec<Finding> {
    let mut folders = std::collections::BTreeMap::new();
    for file in files.iter().flatten() {
        let above = Path::new(file).ancestors().skip(1).filter_map(Path::to_str);
        for (at, folder) in above.enumerate() {
            let holds_it = folders.entry(folder).or_insert(false);
            *holds_it |= at == 0;
        }
    }
    folders
        .into_iter()
        .filter(|(folder, _)| !["", "/"].contains(folder))
        .filter_map(|(folder, holds_it)| {
            let owner = host.command("stat", &["-L", "-c", "%U", folder])?;
            let owner = Some(owner.trim()).filter(|o| !o.is_empty() && *o != "root")?;
            let id = match holds_it {
                true => "doctor-folder-owner",
                false if Some(owner) == user => "doctor-folder-above",
                false => return None,
            };
            let args = [("path", folder), ("owner", owner)];
            Some(finding(Level::Warning, id, &args))
        })
        .collect()
}

#[cfg(test)]
#[path = "doctor_env_tests.rs"]
mod tests;
