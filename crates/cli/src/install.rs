//! Where radixd installs a node on this machine: the fixed paths, and the one rule for which
//! configuration and systemd unit belong to the first node and to a second node of the other type
//! sharing its ledger (`init_shared`).

use radixd_config::NodeType;

use crate::host::Host;
use crate::outcome::Refusal;
use crate::steps::{run_step, step_failed};

/// Where the configuration is when a command is not given a path.
pub const DEFAULT_CONFIG: &str = "/etc/radixd/radixd.toml";
/// The binary the units run.
pub(crate) const RADIXD_BINARY: &str = "/usr/local/bin/radixd";
/// The operator's name for it: a link beside it.
const OPERATOR_LINK: &str = "/usr/local/bin/radix-cli";
/// radixd's own state folder (`StateDirectory=radixd`), which systemd makes for the node's user.
pub(crate) const STATE_DIR: &str = "/var/lib/radixd";
/// The JVM class data archive, in [`STATE_DIR`].
pub(crate) const CLASS_DATA_ARCHIVE: &str = "/var/lib/radixd/classes.jsa";
/// The first node's unit, which a second node's unit conflicts with.
pub(crate) const FIRST_UNIT: &str = "radixd.service";

/// Whether `path` is inside [`STATE_DIR`].
pub(crate) fn in_state_dir(path: &str) -> bool {
    path.strip_prefix(STATE_DIR)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Puts this program where the units run it, and the operator's link beside it, each only if
/// nothing is there: what another node may be running is never replaced. Gives what it wrote.
pub(crate) fn place_program(host: &dyn Host) -> Result<Vec<String>, Refusal> {
    let mut written = Vec::new();
    if host.mode(RADIXD_BINARY).is_none() {
        let own = host
            .own_program()
            .ok_or_else(|| step_failed("readlink", &["/proc/self/exe"]))?;
        // Renamed once whole: a copy cut short would pass for the program on the next run.
        let part = format!("{RADIXD_BINARY}.new");
        run_step(
            host,
            "install",
            &["-m", "0755", "-o", "root", "-g", "root", &own, &part],
        )?;
        run_step(host, "mv", &["-T", &part, RADIXD_BINARY])?;
        written.push(RADIXD_BINARY.to_owned());
    }
    if host.mode(OPERATOR_LINK).is_none() {
        run_step(host, "ln", &["-sfn", "radixd", OPERATOR_LINK])?;
        written.push(OPERATOR_LINK.to_owned());
    }
    Ok(written)
}

/// The modes of a machine where both are already in place.
#[cfg(test)]
pub(crate) fn placed() -> std::collections::BTreeMap<String, u32> {
    [RADIXD_BINARY, OPERATOR_LINK]
        .map(|path| (path.to_owned(), 0o755))
        .into()
}

/// The node a configuration and a unit belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Service {
    /// `/etc/radixd/radixd.toml`, run by `radixd.service`.
    First,
    /// `/etc/radixd/<type>.toml`, run by `radixd-<type>.service`.
    Second(NodeType),
}

impl Service {
    const ALL: [Self; 3] = [
        Self::First,
        Self::Second(NodeType::Full),
        Self::Second(NodeType::Validator),
    ];

    /// The service of a configuration path, or `None` for a file no unit runs.
    pub(crate) fn of(path: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.config_path() == path)
    }

    /// Its configuration file.
    pub(crate) fn config_path(self) -> String {
        match self {
            Self::First => DEFAULT_CONFIG.to_owned(),
            Self::Second(t) => format!("/etc/radixd/{}.toml", t.name()),
        }
    }

    /// The `--type` that `systemd start|stop|restart` takes for it.
    pub(crate) const fn kind(self) -> Option<&'static str> {
        match self {
            Self::First => None,
            Self::Second(t) => Some(t.name()),
        }
    }

    /// Its systemd unit, without `.service`.
    pub(crate) fn unit_name(self) -> String {
        self.kind()
            .map_or_else(|| "radixd".to_owned(), |k| format!("radixd-{k}"))
    }

    /// Whether systemd says it is running.
    pub(crate) fn active(self, host: &dyn Host) -> bool {
        let unit = self.unit_name();
        host.command("systemctl", &["is-active", "--quiet", &unit])
            .is_some()
    }

    /// Whether it runs, or systemd is between two tries of starting it.
    pub(crate) fn up(self, host: &dyn Host) -> bool {
        let unit = self.unit_name();
        let state = ["show", "-p", "ActiveState", "--value", &unit];
        let starting = |s: String| s.trim() == "activating";
        self.active(host) || host.command("systemctl", &state).is_some_and(starting)
    }

    /// The other node of this machine that is up while this one is not: their units
    /// conflict, so starting this one would stop it.
    pub(crate) fn other_running(self, host: &dyn Host) -> Option<Self> {
        if self.up(host) {
            return None;
        }
        Self::ALL.into_iter().find(|s| *s != self && s.up(host))
    }

    /// Its unit file.
    pub(crate) fn unit_path(self) -> String {
        format!("/etc/systemd/system/{}.service", self.unit_name())
    }
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
