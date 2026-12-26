//! The node's process as `radixd run` handles it: starting it, telling it to stop, and what is
//! said when it ends or does not start.

use std::process::Command;

use radix_babylon_node_rust::{service_rules, wal_layout};
use radixd_i18n::Arg;
use radixd_supervisor::{Event, Phase};

use super::Runner;

impl Runner<'_> {
    /// Says how the node's process ended, and whether it had been asked to.
    pub(super) fn tell_ending(&self, status: std::process::ExitStatus) {
        let (id, number) = service_rules::ending(status, self.forced);
        let number = number.to_string();
        let how = self.catalog.text(id, &[("number", Arg::Text(&number))]);
        let id = match self.supervisor.phase() {
            Phase::Stopping { .. } => "run-ended",
            _ => "run-ended-alone",
        };
        self.say(id, &[("how", Arg::Text(&how))]);
    }

    pub(super) fn start(&mut self, at: u64) {
        if let Err((e, ledger)) = self.stock_wal_layout() {
            let ids = ["run-wal-in-use", "run-wal-conflict", "run-wal-unread"];
            let reason = e.to_string();
            let args = [("path", Arg::Text(&ledger)), ("reason", Arg::Text(&reason))];
            self.say(wal_layout::refusal(&e, ids), &args);
            // Counts as an exit: the back-off applies, and the operator is told what to fix.
            let _ = self.supervisor.on(Event::Started { at });
            let action = self.supervisor.on(Event::Exited { at });
            let _ = self.act(action, at);
            return;
        }
        let spawned = Command::new(&self.launch.program)
            .args(&self.launch.args)
            .current_dir(&self.launch.cwd)
            .envs(self.launch.env.iter().map(|(k, v)| (k, v)))
            .spawn();
        match spawned {
            Ok(child) => {
                self.say("run-started", &[("pid", Arg::Count(u64::from(child.id())))]);
                self.child = Some(child);
                self.forced = false;
                self.next_probe = service_rules::next_probe_after(at);
                self.last_health = None;
                let _ = self.supervisor.on(Event::Started { at });
            }
            Err(e) => {
                // The reason, so the operator knows what to fix: a missing file or folder, or
                // one the service user may not open (as in a distribution inside another
                // node's private folder).
                let reason = self.catalog.text(
                    service_rules::start_failure_reason(e.kind()),
                    &[("detail", Arg::Text(&e.to_string()))],
                );
                self.say(
                    "run-cannot-start",
                    &[
                        ("program", Arg::Text(&self.launch.program)),
                        ("reason", Arg::Text(&reason)),
                    ],
                );
                // Counts as an exit, so the back-off applies to a missing or broken binary too.
                let _ = self.supervisor.on(Event::Started { at });
                let action = self.supervisor.on(Event::Exited { at });
                let _ = self.act(action, at);
            }
        }
    }

    /// Moves write-ahead logs an earlier fork build left in `state_manager/wal` back to where
    /// every build replays them (see `wal_layout`), and says how many. The ledger and why not,
    /// when a log is in both places or another process has the database open.
    pub(super) fn stock_wal_layout(&self) -> Result<(), (std::io::Error, String)> {
        let Some(ledger) = self
            .current
            .java
            .config_file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| wal_layout::ledger_of(&text))
        else {
            return Ok(()); // no ledger named: the node itself will say what is missing
        };
        match wal_layout::stock_wal_layout(std::path::Path::new(&ledger)) {
            Ok(0) => {}
            Ok(n) => self.say("run-wal-moved", &[("count", Arg::Count(n as u64))]),
            Err(e) => return Err((e, ledger)),
        }
        Ok(())
    }

    pub(super) fn signal_term(&self) {
        if let Some(child) = self.child.as_ref() {
            let pid = rustix::process::Pid::from_child(child);
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
    }
}
