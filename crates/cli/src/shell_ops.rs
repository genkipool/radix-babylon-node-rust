//! The actions asked over the administration socket, carried out by `radixd run`.
//!
//! What is allowed and what the record says is decided in `admin_actions`; this only does it.
//! Every action is recorded before it is carried out, and one that cannot be recorded is refused.

use std::io::ErrorKind;
use std::path::Path;

use radix_babylon_node_rust::admin_actions::{
    Caller, append_audit, audit_line, authorize, prepare_config,
};
use radix_babylon_node_rust::{refusal_text, replace_atomically};
use radixd_admin_core::{
    Done, Refusal, Request, SCHEMA, encode, phase_name, refuse_because, refuse_with,
};
use radixd_i18n::Arg;
use radixd_supervisor::Event;

use super::Runner;

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Runner<'_> {
    /// Answers the clients waiting now.
    pub(super) fn serve_admin(&mut self, at: u64) {
        for pending in self.admin.pending() {
            let reply = match &pending.request {
                Ok(Request::Status) => encode(&self.status(at)),
                Ok(request) => match self.carry_out(request, pending.caller, at) {
                    Ok(done) => encode(&done),
                    Err(refusal) => encode(&refusal),
                },
                Err(refusal) => encode(refusal),
            };
            pending.answer(&reply);
        }
    }

    pub(super) fn carry_out(
        &mut self,
        request: &Request,
        caller: Option<Caller>,
        at: u64,
    ) -> Result<Done, Refusal> {
        let audit = self.current.audit_log().to_owned();
        let record = |outcome: &str| {
            append_audit(
                Path::new(&audit),
                &audit_line(unix_now(), caller, request, outcome),
            )
        };
        let uid = caller.map_or_else(|| "?".to_owned(), |c| c.uid.to_string());
        let refuse = |runner: &Self, refusal: Refusal| {
            let _ = record(&refusal.error);
            let why = refusal.reason.as_deref();
            let why = refusal_text(&refusal.error, why, runner.catalog);
            let args = [
                ("method", Arg::Text(request.method())),
                ("uid", Arg::Text(&uid)),
                ("reason", Arg::Text(&why)),
            ];
            runner.say("run-admin-refused", &args);
            Err(refusal)
        };
        let new_text = match authorize(request, caller).and_then(|()| self.prepare(request)) {
            Ok(text) => text,
            Err(refusal) => return refuse(self, refusal),
        };
        if let Err(e) = record("accepted") {
            let reason = e.to_string();
            let args = [("path", Arg::Text(&audit)), ("reason", Arg::Text(&reason))];
            self.say("run-no-audit", &args);
            return Err(refuse_with("no-audit"));
        }
        let event = match request {
            Request::NodeRestart => Some(Event::RestartRequested { at }),
            Request::NodeStop => Some(Event::HoldRequested { at }),
            Request::NodeStart => Some(Event::ResumeRequested { at }),
            Request::Status | Request::ConfigSet { .. } => None,
        };
        if let Some(event) = event {
            let before = self.supervisor.phase();
            let action = self.supervisor.on(event);
            // Said before it is carried out: what follows in the log is its effect.
            let id = if self.supervisor.phase() == before {
                "run-admin-nothing"
            } else {
                // How a start asked for ends is told, even if it is as the last one did.
                self.failed_start = None;
                "run-admin-accepted"
            };
            let args = [
                ("method", Arg::Text(request.method())),
                ("uid", Arg::Text(&uid)),
                ("phase", Arg::Text(phase_name(before))),
            ];
            self.say(id, &args);
            // An operator's wish never ends the supervisor: only a shutdown does.
            let _ = self.act(action, at);
        }
        let mut pending_restart = Vec::new();
        if let Some((was, text)) = new_text {
            if let Err(e) = replace_atomically(Path::new(self.path), &was, &text) {
                let reason = self.unwritten(&e);
                return refuse(self, refuse_because("config-write", reason));
            }
            self.reload();
            pending_restart.clone_from(&self.pending_restart);
            let args = [
                ("method", Arg::Text(request.method())),
                ("uid", Arg::Text(&uid)),
            ];
            self.say("run-admin-action", &args);
        }
        Ok(Done {
            schema: SCHEMA,
            done: request.method().to_owned(),
            phase: phase_name(self.supervisor.phase()).to_owned(),
            pending_restart,
        })
    }

    /// Why the configuration file was not replaced (see `replace_atomically`).
    pub(super) fn unwritten(&self, error: &std::io::Error) -> String {
        match error.kind() {
            ErrorKind::InvalidData => self.catalog.text("admin-reason-changed", &[]),
            ErrorKind::InvalidInput => self.catalog.text("admin-reason-link", &[]),
            _ => error.to_string(),
        }
    }

    /// For `config_set`, the file read and the checked new one; nothing for the other actions.
    fn prepare(&self, request: &Request) -> Result<Option<(String, String)>, Refusal> {
        let Request::ConfigSet { key, value } = request else {
            return Ok(None);
        };
        let text = std::fs::read_to_string(self.path)
            .map_err(|e| refuse_because("config-read", e.to_string()))?;
        let env = radix_babylon_node_rust::prefixed_env(std::env::vars_os().collect())
            .map_err(|_| refuse_with("config-refused"))?;
        let new = prepare_config(&text, key, value, &env)?;
        Ok(Some((text, new)))
    }
}
