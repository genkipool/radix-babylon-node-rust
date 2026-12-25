//! Where radixd installs a node on this machine: the fixed paths, and the one rule for which
//! configuration and systemd unit belong to the first node and to a second node of the other type
//! sharing its ledger (`init_shared`).

use radixd_config::NodeType;

use crate::host::Host;

/// Where the configuration is when a command is not given a path.
pub const DEFAULT_CONFIG: &str = "/etc/radixd/radixd.toml";
/// The binary the units run.
pub(crate) const RADIXD_BINARY: &str = "/usr/local/bin/radixd";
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

    /// The other node of this machine that is running while this one is not: their units
    /// conflict, so starting this one would stop it.
    pub(crate) fn other_running(self, host: &dyn Host) -> Option<Self> {
        if self.active(host) {
            return None;
        }
        Self::ALL.into_iter().find(|s| *s != self && s.active(host))
    }

    /// Its unit file.
    pub(crate) fn unit_path(self) -> String {
        format!("/etc/systemd/system/{}.service", self.unit_name())
    }
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
