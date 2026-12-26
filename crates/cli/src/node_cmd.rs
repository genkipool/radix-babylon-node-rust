//! `node restart|stop|start [file]`: the node's operations over the administration socket, the
//! same ones the MCP tools ask. The service checks and records each one; `stop` keeps
//! the node stopped, with radixd running, until `start`.

use std::ffi::OsString;

use radixd_admin_core::{Done, Request, encode, parse_done};
use radixd_i18n::{Arg, Catalog};

use crate::{Host, Outcome, exit, line, load_config};

/// Asks the running service to carry out `request`: its answer, or the sentence saying why not.
pub(crate) fn ask_action(
    request: &Request,
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<Done, String> {
    let checked = load_config(path, vars, catalog, &|p| host.read(p))
        .map_err(|r| r.stderr.trim_end().to_owned())?;
    let socket = checked.config.admin_socket();
    let answer = host
        .ask(socket, &encode(request))
        .map_err(|e| catalog.text(e.message_id(), &[("socket", Arg::Text(socket))]))?;
    parse_done(&answer).map_err(|r| refusal_text(&r.error, r.reason.as_deref(), catalog))
}

/// The sentence for a refusal code from the service, with the reason it gave (an earlier service
/// gives none).
#[must_use]
pub fn refusal_text(code: &str, reason: Option<&str>, catalog: &Catalog) -> String {
    let known = [
        "not-root",
        "no-audit",
        "config-refused",
        "config-read",
        "config-write",
        "config-hidden",
        "config-syntax",
        "bad-request",
        "too-long",
    ];
    if known.contains(&code) {
        let reason = Arg::Text(reason.unwrap_or("?"));
        catalog.text(&format!("admin-refused-{code}"), &[("reason", reason)])
    } else {
        catalog.text("ask-refused", &[("code", Arg::Text(code))])
    }
}

/// `node <restart|stop|start> [file]`.
pub(crate) fn node_command(
    name: &str,
    args: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    match args {
        [action @ ("restart" | "stop" | "start")] => {
            node_action(action, crate::DEFAULT_CONFIG, vars, catalog, host)
        }
        [action @ ("restart" | "stop" | "start"), path] => {
            node_action(action, path, vars, catalog, host)
        }
        _ => Outcome::err(
            exit::USAGE,
            line(catalog.text("usage", &[("name", Arg::Text(name))])),
        ),
    }
}

pub(crate) fn node_action(
    action: &str,
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let request = match action {
        "restart" => Request::NodeRestart,
        "stop" => Request::NodeStop,
        _ => Request::NodeStart,
    };
    match ask_action(&request, path, vars, catalog, host) {
        Ok(done) => Outcome::out(
            exit::OK,
            line(catalog.text(
                &format!("node-done-{action}"),
                &[("phase", Arg::Text(&done.phase))],
            )),
        ),
        Err(why) => Outcome::err(exit::CRITICAL, line(why)),
    }
}

#[cfg(test)]
#[path = "node_cmd_tests.rs"]
mod tests;
