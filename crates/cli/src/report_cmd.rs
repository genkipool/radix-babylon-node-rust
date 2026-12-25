//! `doctor --report <out> [file]`: one text file to attach when asking for help:
//! versions, the effective configuration with the origin of each value, `status`, `doctor`,
//! `storage status`, the service's last log lines and the node's metrics. Everything passes
//! through [`redact`] before it is written; the environment file and the keystore are never read.
//! The operator creates it and reads it; nothing sends it anywhere.

use std::ffi::OsString;
use std::fmt::Write as _;

use radixd_i18n::{Arg, Catalog};
use radixd_mcp::Tools as _;

use crate::host::Host;
use crate::install::Service;
use crate::mcp_cmd::HostTools;
use crate::node_config::read_properties;
use crate::redact::redact;
use crate::{DEFAULT_CONFIG, Outcome, exit, line, load_config};

/// Log lines kept from the end of the service's journal.
const LOG_LINES: &str = "200";

/// One section: a title line and its body, or why it is missing.
fn section(out: &mut String, title: &str, body: Result<String, String>) {
    let _ = writeln!(out, "\n== {title} ==");
    match body {
        Ok(text) => out.push_str(text.trim_end()),
        Err(why) => {
            let _ = write!(out, "({why})");
        }
    }
    out.push('\n');
}

/// The metrics worth a look: no histogram buckets, no comments.
fn metrics_digest(page: &str) -> String {
    page.lines()
        .filter(|l| !l.starts_with('#') && !l.contains("_bucket{") && !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The report's text, already redacted.
pub(crate) fn report_text(
    path: &str,
    vars: &[(OsString, OsString)],
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<String, Outcome> {
    let checked = load_config(path, vars.to_vec(), catalog, &|p| host.read(p))?;
    let tools = HostTools {
        host,
        path: path.to_owned(),
        vars: vars.to_vec(),
        catalog,
    };
    let json = |v: Result<serde_json::Value, String>| {
        v.map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
    };
    let proc_text = |p: &str| host.read(p).map(|t| t.trim().to_owned()).ok();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "report_schema: 1\nradixd: {}\nkernel: {}\ngenerated_unix: {}",
        env!("CARGO_PKG_VERSION"),
        proc_text("/proc/sys/kernel/osrelease").unwrap_or_default(),
        host.now_unix(),
    );
    section(&mut out, "configuration", json(tools.config()));
    section(&mut out, "status", json(tools.status()));
    let doctor = crate::doctor_cmd::doctor(true, Some(path), vars.to_vec(), catalog, host);
    section(&mut out, "doctor", Ok(doctor.stdout));
    section(&mut out, "storage", json(tools.storage()));
    // A configuration no unit runs has no log of its own: the first node's is still useful.
    let unit = Service::of(path).unwrap_or(Service::First).unit_name();
    let logs = host.command(
        "journalctl",
        &[
            "-u",
            &unit,
            "-n",
            LOG_LINES,
            "--no-pager",
            "-o",
            "short-iso",
        ],
    );
    section(
        &mut out,
        "log",
        logs.ok_or_else(|| catalog.text("report-no-log", &[])),
    );
    let node = checked
        .config
        .java
        .config_file()
        .and_then(|p| host.read(p).ok())
        .map(|t| read_properties(&t));
    let metrics = node.map(|n| n.metrics_url()).and_then(|url| host.get(&url));
    section(
        &mut out,
        "metrics",
        metrics
            .map(|m| metrics_digest(&m))
            .ok_or_else(|| catalog.text("report-no-metrics", &[])),
    );
    let machine = proc_text("/proc/sys/kernel/hostname").unwrap_or_default();
    Ok(redact(&out, &machine))
}

pub(crate) fn report(
    out_path: &str,
    path: Option<&str>,
    vars: &[(OsString, OsString)],
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let text = match report_text(path.unwrap_or(DEFAULT_CONFIG), vars, catalog, host) {
        Ok(t) => t,
        Err(refused) => return refused,
    };
    if let Err(e) = host.create_new(out_path, &text) {
        return Outcome::err(
            exit::CRITICAL,
            line(catalog.text(e.message_id(), &[("path", Arg::Text(out_path))])),
        );
    }
    let bytes = u64::try_from(text.len()).unwrap_or(u64::MAX);
    Outcome::out(
        exit::OK,
        line(catalog.text(
            "report-written",
            &[("path", Arg::Text(out_path)), ("bytes", Arg::Count(bytes))],
        )),
    )
}

#[cfg(test)]
#[path = "report_cmd_tests.rs"]
mod tests;
