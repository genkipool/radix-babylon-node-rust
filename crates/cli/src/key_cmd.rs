//! `key info [file]`: the node's public key and address, read from its System API, for
//! registering it as a validator. The keystore is not opened.

use std::ffi::OsString;

use radixd_i18n::{Arg, Catalog};

use crate::files::Host;
use crate::{DEFAULT_CONFIG, Outcome, exit, line, load_config};

/// The System API's identity route, next to the health route radixd already probes.
#[must_use]
pub(crate) fn identity_url(health_url: &str) -> String {
    match health_url.find("/system/") {
        Some(at) => format!("{}/system/identity", &health_url[..at]),
        None => format!("{}/system/identity", health_url.trim_end_matches('/')),
    }
}

/// The two fields of `/system/identity` that registering a validator needs. A key is 33 bytes:
/// a compressed secp256k1 point, as the validator component takes it.
fn parse_identity(body: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let key = v.get("public_key_hex")?.as_str()?;
    let address = v.get("node_address")?.as_str()?;
    (key.len() == 66 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| (key.to_ascii_lowercase(), address.to_owned()))
}

pub(crate) fn key_info(
    path: Option<&str>,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    files: &dyn Host,
) -> Outcome {
    let path = path.unwrap_or(DEFAULT_CONFIG);
    let checked = match load_config(path, vars, catalog, &|p| files.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let url = identity_url(checked.config.health_url());
    let Some((key, address)) = files.get(&url).as_deref().and_then(parse_identity) else {
        return Outcome::err(
            exit::CRITICAL,
            line(catalog.text("key-info-unreachable", &[("url", Arg::Text(&url))])),
        );
    };
    Outcome::out(
        exit::OK,
        line(catalog.text(
            "key-info",
            &[
                ("key", Arg::Text(&key)),
                ("address", Arg::Text(&address)),
                ("network", Arg::Text(checked.config.network.name())),
            ],
        )),
    )
}

#[cfg(test)]
#[path = "key_cmd_tests.rs"]
mod tests;
