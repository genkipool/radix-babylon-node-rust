//! `ledger snapshot fetch --from=URL [--sha256=HEX] [--yes] [file]`: downloads a
//! snapshot over HTTPS (or from a `file://` path), checks its sha256 and that it holds only
//! `state_manager`, and with `--yes` puts it in place of the node's database.
//!
//! `address_book` and `consensus_safety_store` are never touched, so a validator never votes
//! again in a round it already voted in. The old database is moved aside, not deleted, and comes
//! back by itself when the node does not start healthy on the new one.

use std::ffi::OsString;

use radixd_i18n::{Arg, Catalog};

use crate::host::Host;
use crate::outcome::Refusal;
use crate::service_cmd::systemd_action;
use crate::snapshot_cmd::{Target, check_archive};
use crate::snapshot_manifest::{Packing, STATE_DIR, archive_url, is_sha256, parse_manifest};
use crate::snapshot_shell::unpack;
use crate::steps::sha256;
use crate::units::gigabytes;
use crate::{Outcome, exit, line};

/// What is to be downloaded.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) url: String,
    pub(crate) name: String,
    pub(crate) sha256: String,
    /// Room the download and the unpacked database need, when the manifest says.
    pub(crate) room: u64,
}

const CURL: [&str; 7] = [
    "--proto",
    "=https,file",
    "--tlsv1.2",
    "-fsSL",
    "--retry",
    "3",
    "--",
];

/// The arguments: `(from, sha256, yes, config path)`.
fn words_of<'a>(words: &[&'a str]) -> Option<(&'a str, Option<&'a str>, bool, &'a str)> {
    let mut from = None;
    let mut sha = None;
    let mut yes = false;
    let mut path = crate::DEFAULT_CONFIG;
    for w in words {
        if let Some(v) = w.strip_prefix("--from=") {
            from = Some(v);
        } else if let Some(v) = w.strip_prefix("--sha256=") {
            sha = Some(v);
        } else if *w == "--yes" {
            yes = true;
        } else if w.starts_with("--") || path != crate::DEFAULT_CONFIG {
            return None;
        } else {
            path = w;
        }
    }
    let from = from.filter(|f| f.starts_with("https://") || f.starts_with("file:///"))?;
    Some((from, sha, yes, path))
}

/// The archive to fetch: from a manifest (`.json`) for this network, or an archive whose
/// sha256 is given.
fn wanted(
    from: &str,
    sha: Option<&str>,
    network: &str,
    host: &dyn Host,
) -> Result<Wanted, Refusal> {
    if std::path::Path::new(from)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        let mut args = CURL.to_vec();
        args.push(from);
        let text = host.command("curl", &args).unwrap_or_default();
        let m = parse_manifest(&text).ok_or(Refusal::new(
            "snapshot-bad-manifest",
            "value",
            from.to_owned(),
        ))?;
        if m.network != network {
            return Err(Refusal::new("snapshot-other-network", "value", m.network));
        }
        return Ok(Wanted {
            url: archive_url(from, &m.archive.name),
            room: m.archive.bytes.saturating_add(m.unpacked_bytes),
            name: m.archive.name,
            sha256: m.archive.sha256,
        });
    }
    let sha = sha.filter(|s| is_sha256(s)).ok_or(Refusal::new(
        "snapshot-needs-sha256",
        "value",
        from.to_owned(),
    ))?;
    let name = from.rsplit('/').next().unwrap_or_default();
    if Packing::of(name).is_none() {
        return Err(Refusal::new(
            "snapshot-bad-archive",
            "value",
            name.to_owned(),
        ));
    }
    Ok(Wanted {
        url: from.to_owned(),
        name: name.to_owned(),
        sha256: sha.to_owned(),
        room: 0,
    })
}

/// The download folder: beside the ledger, on the same disk.
pub(crate) fn work_dir(ledger: &str) -> String {
    match ledger.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => format!("{parent}/snapshot-download"),
        _ => format!("{}/snapshot-download", crate::install::STATE_DIR),
    }
}

pub(crate) fn fetch(
    name: &str,
    words: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let Some((from, sha, yes, path)) = words_of(words) else {
        return Outcome::refused(exit::USAGE, catalog, "snapshot-usage", &[]);
    };
    let t = match Target::of(path, vars.clone(), catalog, host) {
        Ok(t) => t,
        Err(o) => return o,
    };
    let refused = |refusal: Refusal| refusal.outcome(exit::CRITICAL, catalog);
    let w = match wanted(from, sha, t.network, host) {
        Ok(w) => w,
        Err(e) => return refused(e),
    };
    let work = work_dir(&t.ledger);
    let file = format!("{work}/{}", w.name);
    if host.free_bytes(&t.ledger).is_some_and(|f| f < w.room) {
        let gb = gigabytes(w.room);
        let args = [("path", Arg::Text(&t.ledger)), ("gb", Arg::Decimal(&gb))];
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-no-room", &args);
    }
    if sha256(host, &file).as_deref() != Some(w.sha256.as_str()) {
        let mut args = CURL.to_vec();
        args.splice(..0, ["-o", file.as_str()]);
        args.push(&w.url);
        let fetched = host.command("mkdir", &["-p", &work]).is_some()
            && host.command("rm", &["-f", &file]).is_some()
            && host.command("curl", &args).is_some();
        if !fetched {
            return refused(Refusal::new("snapshot-download-failed", "value", w.url));
        }
    }
    if let Err(refusal) = check_archive(host, &file, &w.sha256) {
        let _ = host.command("rm", &["-f", &file]);
        return refused(refusal);
    }
    if !yes {
        let args = [("path", Arg::Text(&file)), ("ledger", Arg::Text(&t.ledger))];
        return Outcome::out(exit::OK, line(catalog.text("snapshot-fetched", &args)));
    }
    install(name, &t, &file, vars, catalog, host)
}

/// Stops the node, moves its database aside, unpacks, starts it again, and goes back when it
/// does not come back healthy. A node that was stopped stays stopped.
fn install(
    name: &str,
    t: &Target,
    file: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let kind = t.service.kind();
    let was_active = t.active(host);
    let state = format!("{}/{STATE_DIR}", t.ledger);
    let aside = format!("{state}.before-snapshot-{}", host.now_unix());
    let owner = host
        .command("stat", &["-c", "%U:%G", &t.ledger])
        .map_or_else(String::new, |o| o.trim().to_owned());
    let program = Packing::of(file).map_or("zstd", Packing::program);
    let stopped = !was_active
        || systemd_action(name, "stop", kind, vars.clone(), catalog, host).code == exit::OK;
    let had_state = host.mode(&state).is_some();
    let placed = stopped
        && (!had_state || host.command("mv", &["-T", &state, &aside]).is_some())
        && unpack(host, file, program, &t.ledger)
        && host.command("chown", &["-R", &owner, &state]).is_some();
    if !placed {
        let _ = host.command("rm", &["-rf", &state]);
        if had_state {
            let _ = host.command("mv", &["-T", &aside, &state]);
        }
        if was_active {
            let _ = systemd_action(name, "start", kind, vars, catalog, host);
        }
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-install-failed", &[]);
    }
    let kept = if had_state { aside.as_str() } else { "-" };
    let args = [("old", Arg::Text(kept))];
    if !was_active {
        let text = catalog.text("snapshot-installed-stopped", &args);
        return Outcome::out(exit::OK, line(text));
    }
    let started = systemd_action(name, "start", kind, vars.clone(), catalog, host);
    if started.code == exit::OK {
        return Outcome::out(exit::OK, line(catalog.text("snapshot-installed", &args)));
    }
    let failed = format!("{state}.failed-snapshot-{}", host.now_unix());
    let _ = systemd_action(name, "stop", kind, vars.clone(), catalog, host);
    let back = host.command("mv", &["-T", &state, &failed]).is_some()
        && (!had_state || host.command("mv", &["-T", &aside, &state]).is_some())
        && systemd_action(name, "start", kind, vars, catalog, host).code == exit::OK;
    let reason = format!("{}{}", started.stdout, started.stderr);
    let args = [
        ("reason", Arg::Text(reason.trim())),
        ("failed", Arg::Text(&failed)),
        ("old", Arg::Text(&aside)),
    ];
    let id = if back {
        "snapshot-rolled-back"
    } else {
        "snapshot-rollback-failed"
    };
    Outcome::refused(exit::CRITICAL, catalog, id, &args)
}

#[cfg(test)]
#[path = "snapshot_fetch_tests.rs"]
mod tests;
