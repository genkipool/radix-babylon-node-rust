//! `ledger snapshot create|verify` (plan F1-3, §3.5.7): a copy of the node's `state_manager`
//! database, packed with zstd, and a manifest with the node's tip and the archive's sha256.
//!
//! The Java node keeps `RocksDB` open, so a coherent copy needs it stopped for as long as the
//! packing takes. radixd's checkpoint without stopping comes with the fork (§3.5.7).

use std::ffi::OsString;
use std::path::Path;

use radixd_i18n::{Arg, Catalog};

use crate::args::Args;
use crate::host::Host;
use crate::install::Service;
use crate::node_config::read_properties;
use crate::outcome::Refusal;
use crate::service_cmd::systemd_action;
use crate::snapshot_manifest::{
    Archive, FORMAT, Manifest, Packing, STATE_DIR, archive_name, foreign_entry, manifest_name,
    parse_manifest, tip,
};
use crate::snapshot_shell::{bytes, list, pack};
use crate::steps::sha256;
use crate::system_url::running_version;
use crate::units::gigabytes;
use crate::wal_layout::{closed, refusal, stock_wal_layout};
use crate::{Outcome, exit, line, load_config};

/// The node a configuration runs, as `ledger snapshot` needs it.
#[derive(Debug)]
pub(crate) struct Target {
    pub(crate) service: Service,
    /// `db.location`: the folder with `state_manager`, `address_book` and the safety store.
    pub(crate) ledger: String,
    pub(crate) network: &'static str,
    core_url: String,
    pub(crate) health_url: String,
}

impl Target {
    pub(crate) fn of(
        path: &str,
        vars: Vec<(OsString, OsString)>,
        catalog: &Catalog,
        host: &dyn Host,
    ) -> Result<Self, Outcome> {
        let service = Service::of(path).ok_or_else(|| {
            let args = [("path", Arg::Text(path))];
            Outcome::refused(exit::USAGE, catalog, "snapshot-not-a-service", &args)
        })?;
        let config = load_config(path, vars, catalog, &|p| host.read(p))?.config;
        let node_path = config
            .java
            .config_file()
            .map(str::to_owned)
            .ok_or_else(|| {
                Outcome::refused(
                    exit::CRITICAL,
                    catalog,
                    "snapshot-no-node-config",
                    &[("path", Arg::Text(path))],
                )
            })?;
        let node_text = host.read(&node_path).map_err(|e| {
            let args = [("path", Arg::Text(&node_path))];
            Outcome::refused(exit::CRITICAL, catalog, e.message_id(), &args)
        })?;
        let node = read_properties(&node_text);
        let ledger = node.db_location.clone().ok_or_else(|| {
            let args = [("path", Arg::Text(&node_path))];
            Outcome::refused(exit::CRITICAL, catalog, "snapshot-no-ledger", &args)
        })?;
        Ok(Self {
            service,
            ledger: ledger.trim_end_matches('/').to_owned(),
            network: config.network.name(),
            core_url: format!("{}/core/status/network-status", node.core_api()),
            health_url: config.health_url().to_owned(),
        })
    }

    /// The node's tip, from its Core API.
    fn tip(&self, host: &dyn Host) -> Option<(u64, String)> {
        let body = format!(r#"{{"network":"{}"}}"#, self.network);
        let args = [
            "-fsS",
            "--max-time",
            "10",
            "-H",
            "Content-Type: application/json",
            "-d",
            &body,
            &self.core_url,
        ];
        tip(&host.command("curl", &args)?)
    }
}

/// Whether `program` is installed.
pub(crate) fn has_program(host: &dyn Host, program: &str) -> bool {
    host.command(program, &["--version"]).is_some()
}

/// `ledger snapshot create <folder> [--yes] [file]`.
pub(crate) fn snapshot_create(
    name: &str,
    words: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let read = Args::read(words, &[], &["yes"]);
    let Some((yes, (out_dir, path))) =
        read.and_then(|args| Some((args.has("yes"), args.word_and_config()?)))
    else {
        return Outcome::refused(exit::USAGE, catalog, "snapshot-usage", &[]);
    };
    let t = match Target::of(path, vars.clone(), catalog, host) {
        Ok(t) => t,
        Err(o) => return o,
    };
    let out_dir = out_dir.trim_end_matches('/');
    let in_ledger = out_dir == t.ledger || out_dir.starts_with(&format!("{}/", t.ledger));
    if in_ledger || host.mode(out_dir).is_none() {
        let args = [("path", Arg::Text(out_dir))];
        return Outcome::refused(exit::USAGE, catalog, "snapshot-bad-folder", &args);
    }
    if !has_program(host, "zstd") {
        let args = [("program", Arg::Text("zstd"))];
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-needs-program", &args);
    }
    let state = format!("{}/{STATE_DIR}", t.ledger);
    let unpacked = bytes(host, &state).unwrap_or(0);
    if host.free_bytes(out_dir).is_some_and(|free| free < unpacked) {
        let gb = gigabytes(unpacked);
        let args = [("path", Arg::Text(out_dir)), ("gb", Arg::Decimal(&gb))];
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-no-room", &args);
    }
    // The other node of a shared ledger answers on the same ports: this one must be the one asked.
    if !t.service.active(host) {
        let args = [("path", Arg::Text(path))];
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-node-stopped", &args);
    }
    let (Some((version, root)), Some(node_version)) =
        (t.tip(host), running_version(&t.health_url, host))
    else {
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-no-tip", &[]);
    };
    if !yes {
        return Outcome::refused(exit::USAGE, catalog, "snapshot-create-needs-yes", &[]);
    }
    let archive = archive_name(t.network, version);
    let archive_path = format!("{out_dir}/{archive}");
    let kind = t.service.kind();
    let started = host.now_unix();
    let stopped = systemd_action(name, "stop", kind, vars.clone(), catalog, host);
    let ledger = Path::new(&t.ledger);
    let packed = (stopped.code == exit::OK)
        .then(|| pack_closed(ledger, || pack(host, &t.ledger, &archive_path)));
    let back = systemd_action(name, "start", kind, vars, catalog, host);
    let down = host.now_unix().saturating_sub(started);
    if let Some(Err(e)) = packed {
        let _ = host.command("rm", &["-f", &archive_path]);
        let id = refusal(
            &e,
            [
                "snapshot-wal-in-use",
                "snapshot-wal-conflict",
                "snapshot-wal-unread",
            ],
        );
        return Outcome::refused(
            exit::CRITICAL,
            catalog,
            id,
            &[
                ("path", Arg::Text(&t.ledger)),
                ("reason", Arg::Text(&e.to_string())),
            ],
        );
    }
    let Some(Ok(Some((sha, archive_bytes)))) = packed else {
        let _ = host.command("rm", &["-f", &archive_path]);
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-pack-failed", &[]);
    };
    let manifest = Manifest {
        format: FORMAT,
        network: t.network.to_owned(),
        node_version,
        state_version: version,
        state_tree_hash: root,
        created_unix: started,
        archive: Archive {
            name: archive.clone(),
            bytes: archive_bytes,
            sha256: sha,
        },
        unpacked_bytes: unpacked,
        signed: false,
    };
    let manifest_path = format!("{out_dir}/{}", manifest_name(&archive));
    let text = serde_json::to_string_pretty(&manifest).unwrap_or_default() + "\n";
    if host
        .command_input("tee", &[&manifest_path], &text)
        .is_none()
    {
        let args = [("path", Arg::Text(&manifest_path))];
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-write-failed", &args);
    }
    let gb = gigabytes(archive_bytes);
    let args = [
        ("path", Arg::Text(&manifest_path)),
        ("version", Arg::Count(version)),
        ("gb", Arg::Decimal(&gb)),
        ("seconds", Arg::Count(down)),
    ];
    let mut out = line(catalog.text("snapshot-created", &args));
    if back.code != exit::OK {
        out.push_str(&back.stdout);
        return Outcome::err(exit::CRITICAL, out + &back.stderr);
    }
    Outcome::out(exit::OK, out)
}

/// What `pack` gives, with the database of `ledger` closed before it and still closed after it: a
/// node started meanwhile writes in what is being packed. The log goes first where the official
/// build replays it, since the archive may be restored on one.
pub(crate) fn pack_closed<T>(
    ledger: &Path,
    pack: impl FnOnce() -> Option<T>,
) -> std::io::Result<Option<T>> {
    closed(ledger)?;
    stock_wal_layout(ledger)?;
    let packed = pack();
    closed(ledger)?;
    Ok(packed)
}

/// Checks an archive against its sha256 and that it holds only `state_manager`; else the
/// message id and its argument.
pub(crate) fn check_archive(host: &dyn Host, archive: &str, sha: &str) -> Result<(), Refusal> {
    let packing = Packing::of(archive).ok_or(Refusal::new(
        "snapshot-bad-archive",
        "value",
        archive.to_owned(),
    ))?;
    if !has_program(host, packing.program()) {
        return Err(Refusal::new(
            "snapshot-needs-program",
            "value",
            packing.program().to_owned(),
        ));
    }
    if sha256(host, archive).as_deref() != Some(sha) {
        return Err(Refusal::new(
            "snapshot-bad-sha256",
            "value",
            archive.to_owned(),
        ));
    }
    let listing = list(host, archive, packing.program()).ok_or(Refusal::new(
        "snapshot-bad-archive",
        "value",
        archive.to_owned(),
    ))?;
    match foreign_entry(&listing) {
        Some(entry) => Err(Refusal::new(
            "snapshot-foreign-entry",
            "value",
            entry.to_owned(),
        )),
        None => Ok(()),
    }
}

/// `ledger snapshot verify <manifest>`: the archive beside it matches it.
pub(crate) fn snapshot_verify(manifest_path: &str, catalog: &Catalog, host: &dyn Host) -> Outcome {
    let text = match host.read(manifest_path) {
        Ok(t) => t,
        Err(e) => {
            let args = [("path", Arg::Text(manifest_path))];
            return Outcome::refused(exit::CRITICAL, catalog, e.message_id(), &args);
        }
    };
    let Some(m) = parse_manifest(&text) else {
        let args = [("path", Arg::Text(manifest_path))];
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-bad-manifest", &args);
    };
    let archive = crate::snapshot_manifest::archive_url(manifest_path, &m.archive.name);
    if let Err(refusal) = check_archive(host, &archive, &m.archive.sha256) {
        return refusal.outcome(exit::CRITICAL, catalog);
    }
    let args = [
        ("path", Arg::Text(&archive)),
        ("network", Arg::Text(&m.network)),
        ("version", Arg::Count(m.state_version)),
    ];
    Outcome::out(exit::OK, line(catalog.text("snapshot-verified", &args)))
}

#[cfg(test)]
#[path = "snapshot_cmd_tests.rs"]
pub(crate) mod tests;
