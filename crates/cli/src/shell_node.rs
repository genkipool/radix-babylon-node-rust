//! The node's process as `radixd run` handles it: starting it, telling it to stop, and what is
//! said when it ends or does not start.

use std::process::Command;

use radix_babylon_node_rust::service_log::{level_of, tell};
use radix_babylon_node_rust::service_rules::{self, Probed};
use radix_babylon_node_rust::wal_layout;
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
            self.start_failed(wal_layout::refusal(&e, ids), &args, at);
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
                self.failed_start = None;
                self.next_probe = service_rules::next_probe_after(at);
                self.last_probe = None;
                self.answered = false;
                self.silent_at = Some(at.saturating_add(service_rules::SILENT_MS));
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
                let args = [
                    ("program", Arg::Text(&self.launch.program)),
                    ("reason", Arg::Text(&reason)),
                ];
                self.start_failed("run-cannot-start", &args, at);
            }
        }
    }

    /// A start that failed, for the reason `id` tells: said, unless it is the one said last.
    /// Counts as an exit, so the back-off applies to a missing or broken binary too.
    fn start_failed(&mut self, id: &str, args: &[(&str, Arg<'_>)], at: u64) {
        let text = self.catalog.text(id, args);
        let news = service_rules::failure_is_news(self.failed_start.as_ref(), &text, at);
        let _ = self.supervisor.on(Event::Started { at });
        let action = self.supervisor.on(Event::Exited { at });
        if news {
            tell(level_of(id), &text);
            self.failed_start = Some((text, at));
            // Tells the wait; the start itself is left to a later tick.
            let _ = self.act(action, at);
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

    /// Moves the logs back once more now that the node is to stay stopped, and says it when they
    /// cannot be: another build would open the database without them.
    pub(super) fn tell_logs_left(&self) {
        let Err((e, ledger)) = self.stock_wal_layout() else {
            return;
        };
        let ids = ["run-wal-left-in-use", "run-wal-left-both", ""];
        let reason = match wal_layout::refusal(&e, ids) {
            "" => e.to_string(),
            id => self.catalog.text(id, &[]),
        };
        let args = [("path", Arg::Text(&ledger)), ("reason", Arg::Text(&reason))];
        self.say("run-wal-left", &args);
    }

    /// Says what a probe found.
    pub(super) fn tell_health(&self, probed: &Probed) {
        let (status, reason) = match probed {
            Probed::Health(_) => (String::new(), ""),
            Probed::Status(status) => (status.to_string(), ""),
            Probed::Nothing(reason) => (String::new(), reason.as_str()),
        };
        let args = [
            ("url", Arg::Text(&self.health_url)),
            ("status", Arg::Text(&status)),
            ("reason", Arg::Text(reason)),
        ];
        self.say(service_rules::health_message(self.answered, probed), &args);
    }

    /// Says once, at `at`, that the node has been running for long and has never told its health.
    pub(super) fn tell_silence(&mut self, probed: &Probed, at: u64) {
        if self.answered || self.silent_at.is_none_or(|due| at < due) {
            return;
        }
        self.silent_at = None;
        let reason = match probed {
            Probed::Nothing(reason) => reason.clone(),
            Probed::Status(status) => format!("HTTP {status}"),
            Probed::Health(_) => return,
        };
        let args = [
            ("minutes", Arg::Count(service_rules::SILENT_MS / 60_000)),
            ("url", Arg::Text(&self.health_url)),
            ("reason", Arg::Text(&reason)),
        ];
        self.say("run-health-silent", &args);
    }

    /// Kills the child, past its grace; whether it had not been killed before.
    pub(super) fn kill(&mut self) -> bool {
        let killed = !self.forced && self.child.as_mut().is_some_and(|c| c.kill().is_ok());
        self.forced |= killed;
        killed
    }

    pub(super) fn signal_term(&self) {
        if let Some(child) = self.child.as_ref() {
            let pid = rustix::process::Pid::from_child(child);
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
    }
}
