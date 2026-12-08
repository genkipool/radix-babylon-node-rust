//! `update check`: the node's version against the latest official release, and whether this
//! radix-cli can install it (it only installs releases whose checksums it carries, `init_dist`).

use std::ffi::OsString;

use radixd_i18n::{Arg, Catalog};

use crate::init_dist::release;
use crate::{Host, Outcome, exit, line, load_config};

const LATEST_URL: &str = "https://api.github.com/repos/radixdlt/babylon-node/releases/latest";

/// `v1.4.0.0-radixd-f1` → `[1, 4, 0, 0]`: the release numbers, without a build suffix.
pub(crate) fn version_numbers(version: &str) -> Option<Vec<u32>> {
    let base = version.strip_prefix('v')?.split('-').next()?;
    base.split('.').map(|p| p.parse().ok()).collect()
}

/// The System API's version route, beside its health route.
pub(crate) fn version_url(health_url: &str) -> String {
    match health_url.strip_suffix("/system/health") {
        Some(base) => format!("{base}/system/version"),
        None => format!("{}/system/version", health_url.trim_end_matches('/')),
    }
}

/// The version the running node reports, from `/system/version`.
pub(crate) fn running_version(health_url: &str, host: &dyn Host) -> Option<String> {
    let body = host.get(&version_url(health_url))?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    v.get("version")?.as_str().map(str::to_owned)
}

/// The latest non-prerelease official release and its date, as GitHub lists it.
pub(crate) fn latest_release(host: &dyn Host) -> Option<(String, String)> {
    let args = [
        "--proto",
        "=https",
        "--tlsv1.2",
        "-fsSL",
        "--max-time",
        "20",
        LATEST_URL,
    ];
    parse_latest(&host.command("curl", &args)?)
}

/// The tag and date (`YYYY-MM-DD`, or empty) of GitHub's latest-release answer, when the tag is a
/// release version.
pub(crate) fn parse_latest(body: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let tag = v.get("tag_name")?.as_str()?.to_owned();
    version_numbers(&tag)?;
    let date = v
        .get("published_at")
        .and_then(|d| d.as_str())
        .and_then(|d| d.get(..10))
        .unwrap_or_default()
        .to_owned();
    Some((tag, date))
}

/// `update check [PATH]`: exit 0 when up to date, 1 when an update is available, 2 when it
/// cannot tell.
pub(crate) fn update_check(
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let checked = match load_config(path, vars, catalog, &|p| host.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let url = checked.config.health_url();
    let installed = running_version(url, host);
    let mut out = line(match &installed {
        Some(v) => catalog.text("update-installed", &[("version", Arg::Text(v))]),
        None => catalog.text(
            "update-installed-unknown",
            &[("url", Arg::Text(&version_url(url)))],
        ),
    });
    let Some((latest, date)) = latest_release(host) else {
        return Outcome::err(
            exit::CRITICAL,
            out + &line(catalog.text("update-latest-unknown", &[])),
        );
    };
    out.push_str(&line(catalog.text(
        "update-latest",
        &[("version", Arg::Text(&latest)), ("date", Arg::Text(&date))],
    )));
    let Some(numbers) = installed.as_deref().and_then(version_numbers) else {
        // Without the running version there is nothing to compare: the operator sees both.
        return Outcome::err(exit::CRITICAL, out);
    };
    let newer = version_numbers(&latest) > Some(numbers);
    let fork = installed.as_deref().is_some_and(|v| v.contains('-'));
    let (code, id) = match (newer, release(&latest).is_some()) {
        (false, _) => (exit::OK, "update-up-to-date"),
        (true, true) => (exit::WARNING, "update-available"),
        (true, false) => (exit::WARNING, "update-not-pinned"),
    };
    out.push_str(&line(catalog.text(id, &[("version", Arg::Text(&latest))])));
    if newer && fork {
        out.push_str(&line(catalog.text("update-fork", &[])));
    }
    Outcome::out(code, out)
}

#[cfg(test)]
#[path = "update_check_tests.rs"]
mod tests;
