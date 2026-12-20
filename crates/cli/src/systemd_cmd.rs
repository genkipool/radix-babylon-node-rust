//! `systemd unit [file]`: the hardened unit that runs `radixd`. Printed, so the
//! operator installs it with their own privileges (`… | sudo tee /etc/systemd/system/radixd.service`).

use std::fmt::Write as _;

use crate::{Outcome, exit};

/// Inputs of the unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnitSpec<'a> {
    /// The `radixd` binary.
    pub binary: &'a str,
    /// The configuration file.
    pub config: &'a str,
    /// The user the node runs as.
    pub user: &'a str,
    /// Seconds the Java node gets to stop.
    pub stop_grace_seconds: u32,
    /// Directories the node writes that `ProtectSystem`/`ProtectHome` would make read-only: the
    /// ledger, the working directory (logs) and the class data archive's directory.
    pub writable: &'a [String],
    /// The class data archive is in `/var/lib/radixd`, which systemd then makes for the user.
    pub state_directory: bool,
    /// The keystore password credential file, if the password is kept as a credential.
    pub keystore_password_credential: Option<&'a str>,
    /// Another node's unit on this machine that shares the ledger (`radixd.service`): starting
    /// one stops the other, so they never run at once.
    pub conflicts: Option<&'a str>,
    /// The sentence `systemd-ask-password` shows, when the keystore password is typed at each
    /// start instead of kept (`[java] keystore_password_prompt`).
    pub ask_password: Option<&'a str>,
    /// The user exists only to run this node (`init` created it, or `--exclusive-user`). Only
    /// then is `RemoveIPC=true` set: on every stop systemd deletes all System V and POSIX IPC
    /// objects of the user, `/dev/shm` included, which would break anything else running as it
    /// (another node, a database, the operator's own sessions).
    pub exclusive_user: bool,
}

/// The unit text.
///
/// - `KillMode=mixed`: systemd sends SIGTERM to `radixd` only, which stops the Java node in order;
///   whatever is left after the timeout is killed.
/// - `TimeoutStopSec` covers the node's grace plus margin, so systemd never cuts the orderly stop.
/// - `RuntimeDirectory` makes `/run/radixd`, where the 0600 administration socket lives.
/// - The JVM needs to map executable memory, so `MemoryDenyWriteExecute` is not set; it reads
///   `/proc/meminfo` and `/proc/cpuinfo` to size itself, so `ProcSubset=pid` is not set either.
/// - `ProtectSystem=strict`: the whole tree is read-only but for `ReadWritePaths` (the ledger,
///   the node's working directory, the class data archive, the audit log and radixd.toml's own
///   folder, where the service may change its settings if the file's owner lets it).
/// - `LimitCORE=0`: the Java process holds the keystore password; no core dump keeps it.
/// - `MemoryMax=90%` of the machine: a runaway node is stopped before the host's other
///   services are starved; the node's own limits (`-Xmx`, direct memory) are far below.
/// - `ReadWritePaths` reopens what the node writes under the protected trees (`babylon-nodecli`
///   puts the ledger in `/home` or `/etc`); a `-` prefix skips a directory that does not exist yet.
/// - `LimitNPROC` and `LimitMEMLOCK` are those of the node's own unit.
/// - `RemoveIPC=true` only for a user of its own ([`UnitSpec::exclusive_user`]).
/// - `RestartPreventExitStatus=2 243`: radixd restarts the Java node itself and exits 2 only for
///   what a restart cannot mend (configuration, credential, socket); 243 is systemd's own exit
///   when it cannot load a credential (a missing `.cred` file). systemd then leaves the service
///   stopped instead of retrying every few seconds forever.
#[must_use]
pub(crate) fn unit(spec: &UnitSpec<'_>) -> String {
    let timeout = spec.stop_grace_seconds.saturating_add(30);
    // `Conflicts=` alone does not order the two: with `After=` the other node has stopped (and
    // closed the ledger) before this one starts, whichever way the switch goes.
    let conflicts = spec.conflicts.map_or_else(String::new, |other| {
        format!("Conflicts={other}\nAfter={other}\n")
    });
    let mut extra = String::new();
    if !spec.writable.is_empty() {
        let paths: Vec<String> = spec.writable.iter().map(|p| format!("-{p}")).collect();
        let _ = writeln!(extra, "ReadWritePaths={}", paths.join(" "));
    }
    if let Some(cred) = spec.keystore_password_credential {
        // `*.cred` is what `systemd-creds encrypt` writes; anything else is a root-only plain
        // file, for systemd before 250, which cannot decrypt.
        let encrypted = std::path::Path::new(cred)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cred"));
        let directive = if encrypted {
            "LoadCredentialEncrypted"
        } else {
            "LoadCredential"
        };
        let _ = writeln!(
            extra,
            "{directive}={}:{cred}",
            crate::launch::KEYSTORE_PASSWORD_CREDENTIAL
        );
    }
    if let Some(prompt) = spec.ask_password {
        // Root (`+`) asks, on the console or through `systemd-tty-ask-password-agent`, and
        // leaves the answer in the runtime folder for the node's user only; radixd removes it
        // once read. The start waits for the answer as long as it takes. `$$` is a `$` for sh.
        let prompt: String = prompt
            .chars()
            .filter(|c| !matches!(c, '\'' | '"' | '\\' | '$' | '%' | ';' | '`'))
            .collect();
        let _ = writeln!(
            extra,
            "TimeoutStartSec=infinity\nExecStartPre=+/bin/sh -c 'umask 077; \
             f=\"$${{RUNTIME_DIRECTORY}}/{file}\"; systemd-ask-password --timeout=0 \
             --id=radixd:{file} \"$$1\" > \"$$f\" && chown {user}:{user} \"$$f\"' sh '{prompt}'",
            file = crate::launch::KEYSTORE_PASSWORD_CREDENTIAL,
            user = spec.user,
        );
    }
    if spec.state_directory {
        extra.push_str("StateDirectory=radixd\nStateDirectoryMode=0700\n");
    }
    format!(
        "[Unit]
Description=radixd (Radix Babylon node)
After=network-online.target time-sync.target
Wants=network-online.target
{conflicts}
[Service]
Type=simple
User={user}
Group={user}
ExecStart={binary} run {config}
ExecReload=/bin/kill -HUP $MAINPID
KillMode=mixed
TimeoutStopSec={timeout}
Restart=on-failure
RestartSec=5
RestartPreventExitStatus=2 243
RuntimeDirectory=radixd
RuntimeDirectoryMode=0750
LimitNOFILE=65536
LimitNPROC=65536
LimitMEMLOCK=infinity
LimitCORE=0
MemoryMax=90%
UMask=0027
NoNewPrivileges=true
CapabilityBoundingSet=
AmbientCapabilities=
PrivateTmp=true
PrivateDevices=true
ProtectSystem=strict
ProtectHome=read-only
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
ProtectControlGroups=true
ProtectClock=true
ProtectHostname=true
ProtectProc=invisible
RestrictSUIDSGID=true
RestrictNamespaces=true
RestrictRealtime=true
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
LockPersonality=true
{remove_ipc}SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
{extra}
[Install]
WantedBy=multi-user.target
",
        user = spec.user,
        remove_ipc = if spec.exclusive_user {
            "RemoveIPC=true\n"
        } else {
            ""
        },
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
