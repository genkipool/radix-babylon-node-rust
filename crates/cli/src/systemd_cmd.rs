//! `systemd unit [file]`: the hardened unit that runs `radixd` (plan §3.1). Printed, so the
//! operator installs it with their own privileges (`… | sudo tee /etc/systemd/system/radixd.service`).

use crate::{Outcome, exit};

/// Inputs of the unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitSpec<'a> {
    /// The `radixd` binary.
    pub binary: &'a str,
    /// The configuration file.
    pub config: &'a str,
    /// The user the node runs as.
    pub user: &'a str,
    /// Seconds the Java node gets to stop.
    pub stop_grace_seconds: u32,
}

/// The unit text.
///
/// - `KillMode=mixed`: systemd sends SIGTERM to `radixd` only, which stops the Java node in order;
///   whatever is left after the timeout is killed.
/// - `TimeoutStopSec` covers the node's grace plus margin, so systemd never cuts the orderly stop.
/// - `RuntimeDirectory` makes `/run/radixd`, where the 0600 administration socket lives.
/// - The JVM needs to map executable memory, so `MemoryDenyWriteExecute` is not set.
#[must_use]
pub fn unit(spec: &UnitSpec<'_>) -> String {
    let timeout = spec.stop_grace_seconds.saturating_add(30);
    format!(
        "[Unit]
Description=radixd (Radix Babylon node)
After=network-online.target time-sync.target
Wants=network-online.target

[Service]
Type=simple
User={user}
Group={user}
ExecStart={binary} run {config}
KillMode=mixed
TimeoutStopSec={timeout}
Restart=on-failure
RestartSec=5
RuntimeDirectory=radixd
RuntimeDirectoryMode=0750
LimitNOFILE=65536
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full
ProtectHome=read-only
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictSUIDSGID=true
LockPersonality=true
RestrictRealtime=true

[Install]
WantedBy=multi-user.target
",
        user = spec.user,
        binary = spec.binary,
        config = spec.config,
    )
}

pub(crate) fn print_unit(spec: &UnitSpec<'_>) -> Outcome {
    Outcome::out(exit::OK, unit(spec))
}

#[cfg(test)]
#[path = "systemd_cmd_tests.rs"]
mod tests;
