//! `init --version=…`: fetches an official node release and checks it against the sha256 pinned
//! here (plan F1: "verified download of the node, hash pinned"), so neither GitHub nor the
//! network has to be trusted. The download goes to a work folder; only a release whose two files
//! match is moved to `DIR/dist/VERSION`, so a tree found there has been checked before.

use crate::files::Host;
use crate::init_cmd::{Stop, run, step_failed};

/// An official release `init` can fetch: the sha256 of its two files, as GitHub publishes them.
pub(crate) struct Release {
    pub(crate) version: &'static str,
    dist_sha256: &'static str,
    library_sha256: &'static str,
}

/// Releases `init` knows. A new one is added with the digests checked against GitHub's.
pub(crate) const RELEASES: &[Release] = &[Release {
    version: "v1.4.0.0",
    dist_sha256: "78b6d535a65349dec63a6166c4adc623cd81f2c78afccc241a8766ee53f1de9a",
    library_sha256: "2dadb6563b804bed8679ecc4a010377ba5ec93c8b103989b765ef51f9d22c428",
}];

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
pub(crate) fn dist_dir(dir: &str, version: &str) -> String {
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
    let version = release.version;
    let dist = dist_dir(dir, version);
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
        "{DOWNLOAD_BASE}/{version}/babylon-node-rust-arch-linux-x86_64-release-{version}.zip"
    );
    fetch_checked(host, &dist_url, &dist_zip, release.dist_sha256)?;
    fetch_checked(host, &library_url, &library_zip, release.library_sha256)?;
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
