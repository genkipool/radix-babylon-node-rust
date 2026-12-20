//! `doctor [--json] [file]`: checks the installation and the machine and says what to fix (plan
//! §3.1). Read-only: it changes nothing. Exit 0 when everything is fine, 1 with warnings, 2 with
//! a critical finding.

use std::ffi::OsString;

use radixd_admin_core::{Request, encode, parse_status};
use radixd_i18n::{Arg, Catalog};

use crate::doctor_system::{
    clock_finding, memory_findings, open_files_finding, p2p_finding, peers_finding,
};
use crate::host::Host;
use crate::launch::KEYSTORE_PASSWORD_VAR;
use crate::node_config::{self, NodeConfig};
use crate::units::whole_gigabytes;
use crate::{DEFAULT_CONFIG, Outcome, exit, line, load_config};

/// Below this much free space where the ledger lives, a warning; below the second, critical.
const FREE_WARN_BYTES: u64 = 20 * 1_000_000_000;
const FREE_CRITICAL_BYTES: u64 = 5 * 1_000_000_000;

/// How serious a finding is; the worst one is the exit status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Ok,
    Warning,
    Critical,
}

impl Level {
    const fn exit_code(self) -> u8 {
        match self {
            Self::Ok => exit::OK,
            Self::Warning => exit::WARNING,
            Self::Critical => exit::CRITICAL,
        }
    }

    const fn json_level(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }

    const fn label_id(self) -> &'static str {
        match self {
            Self::Ok => "doctor-level-ok",
            Self::Warning => "doctor-level-warning",
            Self::Critical => "doctor-level-critical",
        }
    }
}

/// One finding: its level, its sentence and the sentence's arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    pub(crate) level: Level,
    pub(crate) id: &'static str,
    pub(crate) args: Vec<(&'static str, Value)>,
}

/// One argument of a finding: the JSON output always carries the text as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    /// Shown as is.
    Text(String),
    /// A number with a fraction, written with `.`; the text output uses the language's mark.
    Decimal(String),
}

impl Value {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Text(s) | Self::Decimal(s) => s,
        }
    }

    pub(crate) fn arg(&self) -> Arg<'_> {
        match self {
            Self::Text(s) => Arg::Text(s),
            Self::Decimal(s) => Arg::Decimal(s),
        }
    }
}

pub(crate) fn finding(level: Level, id: &'static str, args: &[(&'static str, &str)]) -> Finding {
    Finding {
        level,
        id,
        args: args
            .iter()
            .map(|(k, v)| (*k, Value::Text((*v).to_owned())))
            .collect(),
    }
}

/// Whether an address only listens on this machine.
fn is_loopback(address: &str) -> bool {
    let a = address.trim_matches(['[', ']']);
    a == "localhost" || a == "::1" || a.starts_with("127.")
}

/// The checks on the node's own `.config`: where its APIs listen.
pub(crate) fn api_findings(node: &NodeConfig) -> Vec<Finding> {
    let exposed: Vec<Finding> = node
        .api_binds
        .iter()
        .filter(|(_, address)| !is_loopback(address))
        .map(|(api, address)| {
            finding(
                Level::Warning,
                "doctor-api-exposed",
                &[("api", api), ("address", address)],
            )
        })
        .collect();
    if exposed.is_empty() {
        vec![finding(Level::Ok, "doctor-apis-loopback", &[])]
    } else {
        exposed
    }
}

/// The checks on the environment file: nobody else may read it, and the password should not
/// be in it when a credential can hold it.
pub(crate) fn environment_findings(path: &str, text: &str, mode: Option<u32>) -> Vec<Finding> {
    let mut out = Vec::new();
    match mode {
        Some(m) if m & 0o077 != 0 => out.push(finding(
            Level::Critical,
            "doctor-env-readable",
            &[("path", path), ("mode", &format!("{m:o}"))],
        )),
        _ => out.push(finding(Level::Ok, "doctor-env-private", &[("path", path)])),
    }
    let holds_password = text.lines().any(|l| {
        l.trim_start()
            .starts_with(&format!("{KEYSTORE_PASSWORD_VAR}="))
    });
    if holds_password {
        out.push(finding(
            Level::Warning,
            "doctor-password-in-env",
            &[("path", path)],
        ));
    }
    out
}

/// The check on free space where the ledger lives.
pub(crate) fn disk_finding(path: &str, free: Option<u64>) -> Finding {
    let gb = |b: u64| whole_gigabytes(b).to_string();
    match free {
        None => finding(Level::Warning, "doctor-disk-unknown", &[("path", path)]),
        Some(b) if b < FREE_CRITICAL_BYTES => finding(
            Level::Critical,
            "doctor-disk-low",
            &[("path", path), ("gb", &gb(b))],
        ),
        Some(b) if b < FREE_WARN_BYTES => finding(
            Level::Warning,
            "doctor-disk-low",
            &[("path", path), ("gb", &gb(b))],
        ),
        Some(b) => finding(
            Level::Ok,
            "doctor-disk-ok",
            &[("path", path), ("gb", &gb(b))],
        ),
    }
}

/// The check on the node's health answer, read as the supervisor reads it
/// ([`radixd_supervisor::parse_health`]): a node that answered is never called unreachable.
pub(crate) fn health_finding(url: &str, body: Option<&str>) -> Finding {
    let Some(body) = body else {
        return finding(
            Level::Critical,
            "doctor-health-unreachable",
            &[("url", url)],
        );
    };
    if radixd_supervisor::parse_health(body) == radixd_supervisor::Health::Up {
        return finding(Level::Ok, "doctor-health-up", &[]);
    }
    let status = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("status")?.as_str().map(str::to_owned));
    match status {
        Some(other) => finding(Level::Warning, "doctor-health-other", &[("status", &other)]),
        None => finding(Level::Warning, "doctor-health-unreadable", &[("url", url)]),
    }
}

pub(crate) fn doctor(
    json: bool,
    path: Option<&str>,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let path = path.unwrap_or(DEFAULT_CONFIG);
    let checked = match load_config(path, vars, catalog, &|p| host.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let java = &checked.config.java;
    let mut p2p_port = node_config::DEFAULT_P2P_PORT;
    let mut peers: Option<(String, bool)> = None;
    let mut node_db: Option<String> = None;
    let mut findings = vec![if checked.warnings.is_empty() {
        finding(Level::Ok, "doctor-config-ok", &[("path", path)])
    } else {
        finding(Level::Warning, "doctor-config-warnings", &[("path", path)])
    }];
    match java.config_file() {
        None => findings.push(finding(
            Level::Critical,
            "doctor-no-node-config",
            &[("path", path)],
        )),
        Some(file) => match host.read(file) {
            Err(e) => findings.push(Finding {
                level: Level::Critical,
                id: e.message_id(),
                args: vec![("path", Value::Text(file.to_owned()))],
            }),
            Ok(text) => {
                let node = node_config::read_properties(&text);
                findings.extend(api_findings(&node));
                if let Some(db) = &node.db_location {
                    findings.push(disk_finding(db, host.free_bytes(db)));
                }
                p2p_port = node.p2p_port.unwrap_or(node_config::DEFAULT_P2P_PORT);
                node_db = node.state_manager_dir();
                peers = Some((
                    node.system_peers_url(),
                    node.network() == Some(radixd_config::Network::Mainnet),
                ));
            }
        },
    }
    if let Some(env) = java.environment_file() {
        match host.read(env) {
            Ok(text) => findings.extend(environment_findings(env, &text, host.mode(env))),
            Err(e) => findings.push(Finding {
                level: Level::Critical,
                id: e.message_id(),
                args: vec![("path", Value::Text(env.to_owned()))],
            }),
        }
    }
    findings.extend(crate::doctor_index::index_findings(
        &checked.config,
        node_db.as_deref(),
        host,
    ));
    findings.extend(memory_findings(host.read("/proc/meminfo").ok().as_deref()));
    findings.push(clock_finding(
        host.command("timedatectl", &["show", "-p", "NTPSynchronized", "--value"])
            .as_deref(),
    ));
    let url = checked.config.health_url();
    let health = health_finding(url, host.get(url).as_deref());
    // Only a node that answers is expected to listen on P2P; a silent one is already critical.
    let answers = health.id != "doctor-health-unreachable";
    findings.push(health);
    if answers {
        let table = |p: &str| host.read(p).ok();
        findings.extend(p2p_finding(
            p2p_port,
            table("/proc/net/tcp").as_deref(),
            table("/proc/net/tcp6").as_deref(),
        ));
        if let Some((url, mainnet)) = &peers {
            findings.extend(peers_finding(p2p_port, *mainnet, host.get(url).as_deref()));
        }
    }
    let pid = host
        .ask(checked.config.admin_socket(), &encode(&Request::Status))
        .ok()
        .and_then(|a| parse_status(&a).ok()?.pid);
    if let Some(pid) = pid {
        let limits = host.read(&format!("/proc/{pid}/limits")).ok();
        findings.push(open_files_finding(pid, limits.as_deref()));
    }
    if json {
        render_json(&findings, catalog)
    } else {
        render(&findings, catalog)
    }
}

fn worst(findings: &[Finding]) -> Level {
    findings.iter().map(|f| f.level).max().unwrap_or(Level::Ok)
}

/// One object per finding: `level`, `id`, the sentence in the chosen language and its arguments.
fn render_json(findings: &[Finding], catalog: &Catalog) -> Outcome {
    let items: Vec<serde_json::Value> = findings
        .iter()
        .map(|f| {
            let args: Vec<(&str, Arg<'_>)> = f.args.iter().map(|(k, v)| (*k, v.arg())).collect();
            let fields: serde_json::Map<String, serde_json::Value> = f
                .args
                .iter()
                .map(|(k, v)| ((*k).to_owned(), serde_json::Value::from(v.as_str())))
                .collect();
            serde_json::json!({
                "level": f.level.json_level(),
                "id": f.id,
                "message": catalog.text(f.id, &args),
                "args": fields,
            })
        })
        .collect();
    let level = worst(findings);
    let doc = serde_json::json!({ "schema": 1, "worst": level.json_level(), "findings": items });
    Outcome::out(level.exit_code(), line(doc.to_string()))
}

fn render(findings: &[Finding], catalog: &Catalog) -> Outcome {
    let mut out = String::new();
    for f in findings {
        let args: Vec<(&str, Arg<'_>)> = f.args.iter().map(|(k, v)| (*k, v.arg())).collect();
        out.push_str(&line(format!(
            "{} {}",
            catalog.text(f.level.label_id(), &[]),
            catalog.text(f.id, &args)
        )));
    }
    Outcome::out(worst(findings).exit_code(), out)
}

#[cfg(test)]
#[path = "doctor_cmd_tests.rs"]
mod tests;
