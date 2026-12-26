//! `systemd start|stop|restart [--type=full|validator]`. With two nodes on one machine sharing a
//! ledger (`init_shared`), `--type` picks one: starting it stops the other (their units conflict).
//! `start` and `restart` wait until the node answers its health check, and stop waiting as soon
//! as the node or the service is seen failing, saying where to look.

use radixd_admin_core::{Request, encode, parse_status};
use radixd_i18n::{Arg, Catalog};

use radixd_config::NodeType;

use crate::host::Host;
use crate::install::Service;
use crate::outcome::Refusal;
use crate::steps::run_step;
use crate::{DEFAULT_CONFIG, Outcome, exit, line, load_config};

/// How long `systemd start` waits for the node to answer: 120 checks, 5 seconds apart. A node
/// that stopped, or a service that is not running, ends the wait early.
const START_CHECKS: u32 = 120;
const START_PAUSE_SECONDS: u64 = 5;

/// The unit and configuration `--type` names, and whether it is the second node, which is
/// started but never enabled: after a reboot the machine comes back as the first node.
fn target(kind: Option<&str>, host: &dyn Host) -> Result<(String, String, bool), Refusal> {
    let first = || ("radixd".to_owned(), DEFAULT_CONFIG.to_owned(), false);
    let Some(kind) = kind else {
        return Ok(first());
    };
    let no_type = || Refusal::new("systemd-no-type", "type", kind.to_owned());
    let node_type: NodeType = kind.parse().map_err(|_| no_type())?;
    let second = Service::Second(node_type);
    if host.read(&second.config_path()).is_ok() {
        return Ok((second.unit_name(), second.config_path(), true));
    }
    let first_type = host
        .read(DEFAULT_CONFIG)
        .ok()
        .and_then(|t| radixd_config::check(&t, std::iter::empty()).ok())
        .map(|c| c.config.node_type);
    if first_type == Some(node_type) {
        return Ok(first());
    }
    Err(no_type())
}

/// The command as the operator types it. Without `--type`, `stop` and `restart` act on the node
/// that is running: systemd would answer a `restart` of the stopped one by starting it, which
/// stops the other. Commands that already know their node call `systemd_action`.
pub(crate) fn systemd_asked(
    name: &str,
    action: &str,
    kind: Option<&str>,
    vars: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let running = || Service::First.other_running(host)?.kind();
    let kind = kind.or_else(|| if action == "start" { None } else { running() });
    systemd_action(name, action, kind, vars, catalog, host)
}

pub(crate) fn systemd_action(
    name: &str,
    action: &str,
    kind: Option<&str>,
    vars: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let failed = |refusal: Refusal| refusal.outcome(exit::CRITICAL, catalog);
    let (unit, config, second) = match target(kind, host) {
        Ok(t) => t,
        Err(stop) => return failed(stop),
    };
    // A password typed at each start: systemctl must not wait for it with no terminal to ask
    // on, so the start is queued and the question answered here.
    let ask = action != "stop"
        && load_config(&config, vars.clone(), catalog, &|p| host.read(p))
            .is_ok_and(|c| c.config.java.keystore_password_prompt == Some(true));
    let go: &[&str] = if ask { &["--no-block"] } else { &[] };
    let steps: Vec<Vec<&str>> = match (action, second, ask) {
        ("start", false, false) => vec![vec!["daemon-reload"], vec!["enable", "--now", &unit]],
        ("start", false, true) => vec![
            vec!["daemon-reload"],
            vec!["enable", &unit],
            vec!["start", "--no-block", &unit],
        ],
        ("start", true, _) => vec![vec!["daemon-reload"], [&["start"], go, &[&unit]].concat()],
        _ => vec![[&[action], go, &[&unit]].concat()],
    };
    for args in &steps {
        if let Err(stop) = run_step(host, "systemctl", args) {
            return failed(stop);
        }
    }
    if action == "stop" {
        return Outcome::out(exit::OK, String::new());
    }
    if ask && !answer_password(host) {
        let args = [("unit", Arg::Text(&unit))];
        return Outcome::err(
            exit::CRITICAL,
            line(catalog.text("systemd-no-password", &args)),
        );
    }
    let checked = match load_config(&config, vars, catalog, &|p| host.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let url = checked.config.health_url();
    let mut watch = Watch {
        unit: &unit,
        socket: checked.config.admin_socket(),
        baseline: None,
        inactive: 0,
    };
    for check in 0..START_CHECKS {
        let status = host
            .get(url)
            .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get("status")?.as_str().map(str::to_owned));
        if let Some(status) = status {
            return Outcome::out(
                exit::OK,
                line(catalog.text(
                    "systemd-started",
                    &[("status", Arg::Text(&status)), ("name", Arg::Text(name))],
                )),
            );
        }
        let waited = u64::from(check) * START_PAUSE_SECONDS;
        if let Some(id) = watch.failing(host, waited) {
            return Outcome::err(
                exit::CRITICAL,
                line(catalog.text(id, &[("unit", Arg::Text(&unit))])),
            );
        }
        host.pause(START_PAUSE_SECONDS);
    }
    Outcome::err(
        exit::WARNING,
        line(catalog.text(
            "systemd-start-slow",
            &[("url", Arg::Text(url)), ("unit", Arg::Text(&unit))],
        )),
    )
}

/// Where systemd leaves the questions its password agents answer.
const ASK_DIR: &str = "/run/systemd/ask-password";

/// Waits up to a minute for the unit's question to appear, then answers it on this terminal
/// with systemd's own agent (the password is never seen by radix-cli).
fn answer_password(host: &dyn Host) -> bool {
    for _ in 0..60 {
        if host.list(ASK_DIR).iter().any(|n| n.starts_with("ask.")) {
            return host.interactive("systemd-tty-ask-password-agent", &["--query"]);
        }
        host.pause(1);
    }
    false
}

/// What `start` watches while it waits: the service, and radixd's own count of node restarts.
struct Watch<'a> {
    unit: &'a str,
    socket: &'a str,
    /// Restarts radixd had already counted when the wait began.
    baseline: Option<u64>,
    /// Checks in a row that found the service not running.
    inactive: u32,
}

impl Watch<'_> {
    /// The message to stop waiting with, when the node or the service is failing.
    fn failing(&mut self, host: &dyn Host, waited: u64) -> Option<&'static str> {
        if host
            .command("systemctl", &["is-active", "--quiet", self.unit])
            .is_some()
        {
            self.inactive = 0;
        } else {
            // Two in a row: one may catch systemd's own pause between two tries.
            self.inactive += 1;
            if self.inactive >= 2 {
                return Some("systemd-service-down");
            }
        }
        let status = host
            .ask(self.socket, &encode(&Request::Status))
            .ok()
            .and_then(|a| parse_status(&a).ok())?;
        // A radixd younger than the wait was started by it: every restart it counts came since.
        let baseline = *self.baseline.get_or_insert(
            if status.uptime_seconds <= waited + START_PAUSE_SECONDS {
                0
            } else {
                status.restarts
            },
        );
        (status.restarts > baseline).then_some("systemd-node-stopped")
    }
}

#[cfg(test)]
#[path = "service_cmd_tests.rs"]
mod tests;
