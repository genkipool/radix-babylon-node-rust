//! Routes of the Java node's System API, found from the health URL radixd already probes, and
//! the reads radixd makes there.

use crate::host::Host;

/// `route` on the System API that `health_url` (`…/system/health`) belongs to: everything from
/// `/system` on is replaced, so a trailing slash or another System route gives the same answer.
/// A URL with no `/system` part is taken as the API's host.
#[must_use]
pub(crate) fn system_route(health_url: &str, route: &str) -> String {
    let url = health_url.trim_end_matches('/');
    let base = match url.find("/system/") {
        Some(at) => &url[..at],
        None => url.strip_suffix("/system").unwrap_or(url),
    };
    format!("{base}/system/{route}")
}

/// The version the running node reports, from `/system/version`.
pub(crate) fn running_version(health_url: &str, host: &dyn Host) -> Option<String> {
    let body = host.get(&system_route(health_url, "version"))?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    v.get("version")?.as_str().map(str::to_owned)
}

#[cfg(test)]
#[path = "system_url_tests.rs"]
mod tests;
