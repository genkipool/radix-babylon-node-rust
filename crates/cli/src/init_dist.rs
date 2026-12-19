//! `init --version=…`: fetches an official node release and checks it against the sha256 pinned
//! here (plan F1: "verified download of the node, hash pinned"), so neither GitHub nor the
//! network has to be trusted. The download goes to a work folder; only a release whose two files
//! match is moved to `DIR/dist/VERSION`, so a tree found there has been checked before.

use crate::files::Host;
use crate::init_cmd::{Stop, run, step_failed};

/// An official release `init` can fetch: the sha256 of its Java distribution and of its native
/// library for each processor, as GitHub publishes them.
pub(crate) struct Release {
    pub(crate) version: &'static str,
    dist_sha256: &'static str,
    /// `(processor, sha256)`, the processor as Rust names it (`std::env::consts::ARCH`) and as
    /// the release's file name does (`babylon-node-rust-arch-linux-<processor>-release-…`).
    library_sha256: &'static [(&'static str, &'static str)],
    /// Networks the release cannot join: it expects another genesis than theirs today.
    not_on: &'static [&'static str],
}

impl Release {
    /// Whether the release can run a node of `network` (its name in `radixd.toml`).
    pub(crate) fn runs_on(&self, network: &str) -> bool {
        !self.not_on.contains(&network)
    }
}

/// Releases `init` knows. A new one is added with the digests checked against GitHub's.
pub(crate) const RELEASES: &[Release] = &[
    Release {
        version: "v1.4.0.0",
        dist_sha256: "78b6d535a65349dec63a6166c4adc623cd81f2c78afccc241a8766ee53f1de9a",
        library_sha256: &[
            (
                "x86_64",
                "2dadb6563b804bed8679ecc4a010377ba5ec93c8b103989b765ef51f9d22c428",
            ),
            (
                "aarch64",
                "ee19a0542dfccc703332f1b6b06091af2b9453b454eff32b4df801ffde10503c",
            ),
        ],
        not_on: &[],
    },
    // The release before, so an update from it (and back to it) can be done and tested. Stokenet
    // was started again with v1.4.0.0 (babylon-node f13e64a103, "Update stokenet genesis"), so
    // v1.3.0.5 stops at start there: "Inconsistent genesis configuration".
    Release {
        version: "v1.3.0.5",
        dist_sha256: "cc6d2a1de2213bd92d0990086f3ee5f0d47445aceaee99a81b078a4acfd5d5f1",
        library_sha256: &[
            (
                "x86_64",
                "70d991ec3ae406c1493635096b09b0c41f660e09249cd0d351b89f46a7392daf",
            ),
            (
                "aarch64",
                "29e945bc3214c10dbdf05a4b4a2012a3b6a41d176966d836d15b68ad00b882c5",
            ),
        ],
        not_on: &["stokenet"],
    },
];

/// This machine's processor: radixd is built for the machine it runs on.
pub(crate) const MACHINE: &str = std::env::consts::ARCH;

const DOWNLOAD_BASE: &str = "https://github.com/radixdlt/babylon-node/releases/download";

pub(crate) fn release(version: &str) -> Option<&'static Release> {
    RELEASES.iter().find(|r| r.version == version)
}

/// The versions `init` knows, for the message that refuses another one.
pub(crate) fn known_versions() -> String {
    RELEASES
        .iter()
        .map(|r| r.version)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where a release lives under the node's directory.
pub(crate) fn release_dir(dir: &str, version: &str) -> String {
    format!("{dir}/dist/{version}")
}

/// Downloads `url` over HTTPS only and checks its sha256; a file that does not match is removed.
fn fetch_checked(host: &dyn Host, url: &str, file: &str, sha256: &str) -> Result<(), Stop> {
    let curl = [
        "--proto",
        "=https",
        "--tlsv1.2",
        "-fsSL",
        "--retry",
        "3",
        "-o",
        file,
        url,
    ];
    run(host, "curl", &curl)?;
    let sum = host
        .command("sha256sum", &[file])
        .ok_or_else(|| step_failed("sha256sum", &[file]))?;
    if sum.split_whitespace().next() == Some(sha256) {
        return Ok(());
    }
    run(host, "rm", &["-f", file])?;
    Err(("init-bad-hash", "path", url.to_owned()))
}

/// Puts `release` in `DIR/dist/VERSION` with `libcorerust.so` beside `bin/`, unless an earlier
/// run already did. Returns that folder.
pub(crate) fn fetch(release: &Release, dir: &str, host: &dyn Host) -> Result<String, Stop> {
    fetch_for(release, MACHINE, dir, host)
}

/// [`fetch`] for the processor `arch`.
pub(crate) fn fetch_for(
    release: &Release,
    arch: &str,
    dir: &str,
    host: &dyn Host,
) -> Result<String, Stop> {
    let version = release.version;
    let Some((_, library_sha256)) = release.library_sha256.iter().find(|(a, _)| *a == arch) else {
        return Err(("init-no-processor", "arch", arch.to_owned()));
    };
    let dist = release_dir(dir, version);
    if host.read(&format!("{dist}/bin/core")).is_ok() {
        return Ok(dist);
    }
    if host.command("unzip", &["-v"]).is_none() {
        return Err(("init-no-unzip", "command", "unzip".to_owned()));
    }
    let work = format!("{dir}/dist/.{version}.download");
    run(host, "install", &["-d", "-m", "0755", &work])?;
    let dist_zip = format!("{work}/dist.zip");
    let library_zip = format!("{work}/library.zip");
    let dist_url = format!("{DOWNLOAD_BASE}/{version}/babylon-node-{version}.zip");
    let library_url = format!(
        "{DOWNLOAD_BASE}/{version}/babylon-node-rust-arch-linux-{arch}-release-{version}.zip"
    );
    fetch_checked(host, &dist_url, &dist_zip, release.dist_sha256)?;
    fetch_checked(host, &library_url, &library_zip, library_sha256)?;
    let tree = format!("{work}/core-{version}");
    run(host, "unzip", &["-o", "-q", &dist_zip, "-d", &work])?;
    run(
        host,
        "unzip",
        &["-o", "-q", &library_zip, "libcorerust.so", "-d", &tree],
    )?;
    run(host, "mv", &["-T", &tree, &dist])?;
    run(host, "rm", &["-rf", &work])?;
    Ok(dist)
}

#[cfg(test)]
#[path = "init_dist_tests.rs"]
mod tests;
