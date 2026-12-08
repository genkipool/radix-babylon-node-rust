//! A ledger snapshot's manifest and the checks on what an archive holds (plan §3.5.7). Pure: no
//! file, no command.
//!
//! A snapshot is the node's `state_manager` database only. It never carries `address_book`
//! (the operator's peers), `consensus_safety_store` (another node's is wrong for whoever starts
//! from it), keys or configuration: an archive with anything outside `state_manager/` is
//! refused before it is unpacked.

use serde::{Deserialize, Serialize};

/// The manifest's format.
pub(crate) const FORMAT: u32 = 1;
/// The only folder a snapshot carries.
pub(crate) const STATE_DIR: &str = "state_manager";

/// The archive file a manifest describes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Archive {
    /// Its file name, in the manifest's folder (or under its URL's folder).
    pub(crate) name: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

/// What `ledger snapshot create` writes next to the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Manifest {
    pub(crate) format: u32,
    /// The network, as `radixd.toml` names it.
    pub(crate) network: String,
    /// The node release that wrote the database.
    pub(crate) node_version: String,
    /// The node's tip just before it stopped: the snapshot holds this version or a few later.
    pub(crate) state_version: u64,
    pub(crate) state_tree_hash: String,
    pub(crate) created_unix: u64,
    pub(crate) archive: Archive,
    /// The `state_manager` folder's size before packing.
    pub(crate) unpacked_bytes: u64,
    /// Not signed yet: the node key's signature and the check against the validators' signed
    /// epoch proofs (R9) come later. Until then the sha256 is what is checked.
    pub(crate) signed: bool,
}

/// How an archive is compressed, from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packing {
    Zstd,
    Lz4,
    Gzip,
}

impl Packing {
    pub(crate) fn of(name: &str) -> Option<Self> {
        if name.ends_with(".tar.zst") {
            Some(Self::Zstd)
        } else if name.ends_with(".tar.lz4") {
            Some(Self::Lz4)
        } else if name.ends_with(".tar.gz") {
            Some(Self::Gzip)
        } else {
            None
        }
    }

    /// The program that decompresses it to standard output with `-dc`.
    pub(crate) const fn program(self) -> &'static str {
        match self {
            Self::Zstd => "zstd",
            Self::Lz4 => "lz4",
            Self::Gzip => "gzip",
        }
    }
}

/// `snapshot-mainnet-123456.tar.zst`.
pub(crate) fn archive_name(network: &str, state_version: u64) -> String {
    format!("snapshot-{network}-{state_version}.tar.zst")
}

/// The manifest's name beside its archive.
pub(crate) fn manifest_name(archive: &str) -> String {
    let stem = archive
        .strip_suffix(".tar.zst")
        .or_else(|| archive.strip_suffix(".tar.lz4"))
        .or_else(|| archive.strip_suffix(".tar.gz"))
        .unwrap_or(archive);
    format!("{stem}.json")
}

/// Whether `hex` is a sha256 in lowercase hex.
pub(crate) fn is_sha256(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The first entry of a `tar -t` listing outside `state_manager/`, if there is one: an
/// absolute path, a `..` step, or any other folder or file.
pub(crate) fn foreign_entry(listing: &str) -> Option<&str> {
    listing.lines().find(|entry| {
        let path = entry.trim_start_matches("./");
        let inside = path.is_empty()
            || path == STATE_DIR
            || path
                .strip_prefix(STATE_DIR)
                .is_some_and(|rest| rest.starts_with('/'));
        !inside || entry.starts_with('/') || path.split('/').any(|step| step == "..")
    })
}

/// The tip in the Core API's `/core/status/network-status` answer: version and state root.
pub(crate) fn tip(body: &str) -> Option<(u64, String)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let id = v.get("current_state_identifier")?;
    let version = id.get("state_version")?.as_u64()?;
    let root = id.get("state_tree_hash")?.as_str()?;
    Some((version, root.to_owned()))
}

/// Where the archive of a manifest fetched from `manifest_url` is: in the same folder.
pub(crate) fn archive_url(manifest_url: &str, name: &str) -> String {
    match manifest_url.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{name}"),
        None => name.to_owned(),
    }
}

/// The manifest of `text`, when it is one of this format with a well-formed archive entry.
pub(crate) fn parse_manifest(text: &str) -> Option<Manifest> {
    let m: Manifest = serde_json::from_str(text).ok()?;
    let name_ok = !m.archive.name.contains('/') && Packing::of(&m.archive.name).is_some();
    (m.format == FORMAT && name_ok && is_sha256(&m.archive.sha256)).then_some(m)
}

#[cfg(test)]
#[path = "snapshot_manifest_tests.rs"]
mod tests;
