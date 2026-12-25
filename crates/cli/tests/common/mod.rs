//! Helpers the cli integration tests share: the `radixd` command, a fake node and a guard that
//! stops a running `radixd` when a test fails before stopping it.
#![allow(
    dead_code,
    reason = "each test binary includes this module and uses only some of its helpers"
)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The `radixd` binary under test, with English messages.
pub(crate) fn radixd() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_radixd"));
    cmd.env("LANG", "C");
    cmd
}

/// `radixd run <config>` started with its stderr sent to `stderr`.
pub(crate) fn run(config: &Path, stderr: Stdio) -> Child {
    radixd()
        .args(["run", config.to_str().unwrap()])
        .stderr(stderr)
        .spawn()
        .unwrap()
}

/// Waits until `done`, far longer than any machine needs: a test that slept a fixed time instead
/// would fail on a slow disk.
pub(crate) fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "waited for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A node dist at `dist`: an executable `bin/core` shell script running `body`.
pub(crate) fn fake_core(dist: &Path, body: &str) {
    let bin = dist.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let core = bin.join("core");
    std::fs::write(&core, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The service under test, stopped with SIGTERM if the test fails before stopping it, so it stops
/// its fake node too and no process is left behind.
pub(crate) struct Service(pub(crate) Child);

impl Drop for Service {
    /// A child already reaped is left alone (`Child` keeps its status), so no pid the system
    /// reused is ever signalled.
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(None)) {
            return;
        }
        let pid = rustix::process::Pid::from_child(&self.0);
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        let _ = self.0.wait();
    }
}
