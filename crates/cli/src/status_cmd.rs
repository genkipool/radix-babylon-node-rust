//! `status [--json] [file]`: one screen of the running service's state, asked over the local
//! administration socket. Exit 0 healthy, 1 warning, 2 critical (plan §3.1).

use std::ffi::OsString;
use std::fmt::Write as _;

use radixd_admin_core::{Request, encode, parse_status, verdict};
use radixd_i18n::{Arg, Catalog};

use crate::{Host, Outcome, exit, line, load_config};

pub(crate) fn status(
    json: bool,
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let checked = match load_config(path, vars, catalog, &|p| host.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let socket = checked.config.admin_socket();
    let answer = match host.ask(socket, &encode(&Request::Status)) {
        Ok(a) => a,
        Err(e) => {
            return Outcome::err(
                exit::CRITICAL,
                line(catalog.text(e.message_id(), &[("socket", Arg::Text(socket))])),
            );
        }
    };
    let status = match parse_status(&answer) {
        Ok(s) => s,
        Err(code) => {
            return Outcome::err(
                exit::CRITICAL,
                line(catalog.text("ask-refused", &[("code", Arg::Text(&code))])),
            );
        }
    };
    let code = verdict(&status) as u8;
    if json {
        return Outcome::out(code, line(encode(&status)));
    }
    let mut out = line(catalog.text(
        &format!("status-phase-{}", status.phase),
        &[("version", Arg::Text(&status.version))],
    ));
    if let Some(h) = &status.health {
        let _ = writeln!(
            out,
            "  {}",
            catalog.text(&format!("status-health-{h}"), &[])
        );
    }
    if !status.pending_restart.is_empty() {
        let keys = status.pending_restart.join(", ");
        let _ = writeln!(
            out,
            "  {}",
            catalog.text("status-pending-restart", &[("keys", Arg::Text(&keys))])
        );
    }
    if let Some(pid) = status.pid {
        let _ = writeln!(
            out,
            "  {}",
            catalog.text("status-pid", &[("pid", Arg::Count(u64::from(pid)))])
        );
    }
    let _ = writeln!(
        out,
        "  {}",
        catalog.text(
            "status-restarts",
            &[
                ("restarts", Arg::Count(status.restarts)),
                ("minutes", Arg::Count(status.uptime_seconds / 60)),
            ],
        )
    );
    Outcome::out(code, out)
}

#[cfg(test)]
#[path = "status_cmd_tests.rs"]
mod tests;
