//! `update apply VERSION [--yes] [PATH]`: installs an official release beside the running one,
//! switches the node to it and restarts it. If the node does not come back healthy on the new
//! version, the previous distribution is put back and the node restarted on it.
//!
//! Only releases whose checksums this radix-cli carries are installed (`init_dist`). The native
//! library must load from the distribution (`-Djava.library.path=<dist>`), so the Java code and
//! the library always change together; a node that loads it from elsewhere is left alone.

use std::ffi::OsString;

use radixd_i18n::{Arg, Catalog};

use crate::init_dist::{fetch, known_versions, release};
use crate::service_cmd::systemd_action;
use crate::update_check::{running_version, version_numbers};
use crate::{Host, Outcome, exit, line, load_config, prefixed_env};

const LIBRARY_FLAG: &str = "-Djava.library.path=";
/// Where releases go when the running distribution is not in a `…/dist/<version>` folder (a node
/// installed by `babylonnode`).
const FALLBACK_BASE: &str = "/var/lib/radixd";

/// The first folder of the library path in the environment file's text, and where it sits.
pub(crate) fn library_dir(env: &str) -> Option<(usize, &str)> {
    let start = env.find(LIBRARY_FLAG)? + LIBRARY_FLAG.len();
    let rest = env.get(start..)?;
    let end = rest.find([' ', '"', '\'', '\n', ':']).unwrap_or(rest.len());
    Some((start, rest.get(..end)?))
}

/// The folder `init_dist::fetch` puts a release under, next to the running distribution.
pub(crate) fn release_base(dist: &str) -> String {
    let dist = dist.trim_end_matches('/');
    match dist.rsplit_once('/') {
        Some((parent, _)) if parent.ends_with("/dist") => {
            parent.trim_end_matches("/dist").to_owned()
        }
        _ => FALLBACK_BASE.to_owned(),
    }
}

fn fail(code: u8, catalog: &Catalog, id: &str, args: &[(&str, Arg<'_>)]) -> Outcome {
    Outcome::err(code, line(catalog.text(id, args)))
}

struct Paths {
    toml: String,
    env: String,
    /// `None` for the first node, the type for the second (`systemd --type`).
    kind: Option<&'static str>,
}

/// The unit that runs a configuration: the first node's, or the second node's by its type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Service {
    First,
    Second(&'static str),
}

impl Service {
    /// The service of a configuration path, or `None` for a file no unit runs.
    pub(crate) fn of(path: &str) -> Option<Self> {
        match path {
            crate::DEFAULT_CONFIG => Some(Self::First),
            "/etc/radixd/full.toml" => Some(Self::Second("full")),
            "/etc/radixd/validator.toml" => Some(Self::Second("validator")),
            _ => None,
        }
    }

    /// The `--type` `systemd restart` takes.
    pub(crate) fn kind(self) -> Option<&'static str> {
        match self {
            Self::First => None,
            Self::Second(k) => Some(k),
        }
    }

    pub(crate) fn unit(self) -> String {
        self.kind()
            .map_or_else(|| "radixd".to_owned(), |k| format!("radixd-{k}"))
    }
}

/// Everything checked before anything is downloaded or changed.
struct Prepared {
    version: String,
    release: &'static crate::init_dist::Release,
    paths: Paths,
    service: Service,
    old_dist: String,
    toml_text: String,
    env_text: String,
    health_url: String,
    env_vars: Vec<(String, String)>,
}

/// `update apply`.
pub(crate) fn update_apply(
    name: &str,
    words: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    match prepare(words, vars.clone(), catalog, host) {
        Ok(p) => switch(name, &p, vars, catalog, host),
        Err(outcome) => outcome,
    }
}

fn prepare(
    words: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<Prepared, Outcome> {
    let yes = words.contains(&"--yes");
    let rest: Vec<&str> = words.iter().copied().filter(|w| *w != "--yes").collect();
    let (version, path) = match rest.as_slice() {
        [v] => (*v, crate::DEFAULT_CONFIG),
        [v, p] => (*v, *p),
        _ => return Err(fail(exit::USAGE, catalog, "update-usage", &[])),
    };
    let service = Service::of(path).ok_or_else(|| {
        fail(
            exit::USAGE,
            catalog,
            "update-not-a-service",
            &[("path", Arg::Text(path))],
        )
    })?;
    let release = release(version).ok_or_else(|| {
        let known = known_versions();
        fail(
            exit::USAGE,
            catalog,
            "update-unknown-version",
            &[
                ("version", Arg::Text(version)),
                ("known", Arg::Text(&known)),
            ],
        )
    })?;
    let env_vars = prefixed_env(vars.clone()).map_err(|bad| {
        fail(
            exit::CRITICAL,
            catalog,
            "env-not-text",
            &[("name", Arg::Text(&bad))],
        )
    })?;
    let config = load_config(path, vars, catalog, &|p| host.read(p))?.config;
    let network = config.network.name();
    if !release.runs_on(network) {
        let args = [
            ("version", Arg::Text(version)),
            ("network", Arg::Text(network)),
        ];
        return Err(fail(exit::USAGE, catalog, "release-not-on-network", &args));
    }
    let old_dist = config.java.dist_dir().unwrap_or_default().to_owned();
    let health_url = config.health_url().to_owned();
    let running = running_version(&health_url, host);
    if running.as_deref() == Some(version) && old_dist.trim_end_matches('/').ends_with(version) {
        let args = [
            ("version", Arg::Text(version)),
            ("path", Arg::Text(&old_dist)),
        ];
        return Err(Outcome::out(
            exit::OK,
            line(catalog.text("update-already", &args)),
        ));
    }
    let env_path = config
        .java
        .environment_file()
        .unwrap_or_default()
        .to_owned();
    let read = |p: &str| {
        host.read(p).map_err(|e| {
            fail(
                exit::CRITICAL,
                catalog,
                e.message_id(),
                &[("path", Arg::Text(p))],
            )
        })
    };
    let toml_text = read(path)?;
    let env_text = read(&env_path)?;
    let library = library_dir(&env_text).map(|(_, d)| d.trim_end_matches('/'));
    if library != Some(old_dist.trim_end_matches('/')) {
        let args = [
            ("path", Arg::Text(library.unwrap_or("-"))),
            ("env", Arg::Text(&env_path)),
        ];
        return Err(fail(
            exit::USAGE,
            catalog,
            "update-library-elsewhere",
            &args,
        ));
    }
    if config.node_type == radixd_config::NodeType::Validator && !yes {
        return Err(fail(
            exit::USAGE,
            catalog,
            "update-validator-needs-yes",
            &[],
        ));
    }
    let older = running
        .as_deref()
        .and_then(version_numbers)
        .is_some_and(|r| version_numbers(version) < Some(r));
    if older && !yes {
        let args = [("version", Arg::Text(version))];
        return Err(fail(exit::USAGE, catalog, "update-older-needs-yes", &args));
    }
    Ok(Prepared {
        version: version.to_owned(),
        release,
        paths: Paths {
            toml: path.to_owned(),
            env: env_path,
            kind: service.kind(),
        },
        service,
        old_dist,
        toml_text,
        env_text,
        health_url,
        env_vars,
    })
}

/// Downloads, switches, restarts, and goes back when the node does not come back on it.
fn switch(
    name: &str,
    p: &Prepared,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let new_dist = match fetch(p.release, &release_base(&p.old_dist), host) {
        Ok(d) => d,
        Err((id, key, value)) => {
            return fail(exit::CRITICAL, catalog, id, &[(key, Arg::Text(&value))]);
        }
    };
    if !node_user_can_open(&new_dist, p.service, host) {
        let args = [("path", Arg::Text(&new_dist))];
        return fail(exit::CRITICAL, catalog, "update-not-for-user", &args);
    }
    let env: Vec<(&str, &str)> = p
        .env_vars
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let Ok(new_toml) = radixd_config::set_key(&p.toml_text, "java.dist_dir", &new_dist, &env)
    else {
        let args = [("path", Arg::Text(&p.paths.toml))];
        return fail(exit::CRITICAL, catalog, "api-config-refused", &args);
    };
    let new_env = with_library(&p.env_text, &new_dist);
    if let Err(refused) = write_both(&p.paths, &new_toml.text, &new_env, catalog, host) {
        return refused;
    }
    let restarted = systemd_action(name, "restart", p.paths.kind, vars.clone(), catalog, host);
    let now = running_version(&p.health_url, host);
    if restarted.code == exit::OK && now.as_deref() == Some(p.version.as_str()) {
        let args = [
            ("version", Arg::Text(&p.version)),
            ("old", Arg::Text(&p.old_dist)),
        ];
        return Outcome::out(exit::OK, line(catalog.text("update-done", &args)));
    }
    roll_back(name, p, &restarted, vars, catalog, host)
}

/// Whether the service's user can run the release's `bin/core` and read its library; a unit
/// without a `User=` runs as root, who can.
fn node_user_can_open(dist: &str, service: Service, host: &dyn Host) -> bool {
    let unit = service.unit();
    let Some(user) = host
        .command("systemctl", &["show", "-p", "User", "--value", &unit])
        .map(|u| u.trim().to_owned())
        .filter(|u| !u.is_empty())
    else {
        return true;
    };
    let core = format!("{dist}/bin/core");
    let lib = format!("{dist}/libcorerust.so");
    let as_user = [
        "-u",
        user.as_str(),
        "--",
        "test",
        "-x",
        &core,
        "-a",
        "-r",
        &lib,
    ];
    host.command("runuser", &as_user).is_some()
}

/// The environment text with the library path's first folder set to `dist`.
pub(crate) fn with_library(env: &str, dist: &str) -> String {
    match library_dir(env) {
        Some((start, old)) => {
            let mut out = String::with_capacity(env.len() + dist.len());
            out.push_str(env.get(..start).unwrap_or_default());
            out.push_str(dist);
            out.push_str(env.get(start + old.len()..).unwrap_or_default());
            out
        }
        None => env.to_owned(),
    }
}

fn write_both(
    paths: &Paths,
    toml: &str,
    env: &str,
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<(), Outcome> {
    for (path, text) in [(&paths.env, env), (&paths.toml, toml)] {
        host.replace(path, text).map_err(|e| {
            fail(
                exit::CRITICAL,
                catalog,
                e.message_id(),
                &[("path", Arg::Text(path))],
            )
        })?;
    }
    Ok(())
}

fn roll_back(
    name: &str,
    p: &Prepared,
    failed: &Outcome,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let reason = format!("{}{}", failed.stdout, failed.stderr)
        .trim()
        .to_owned();
    let hand = |reason: &str| {
        let args = [
            ("version", Arg::Text(&p.version)),
            ("reason", Arg::Text(reason)),
            ("old", Arg::Text(&p.old_dist)),
            ("path", Arg::Text(&p.paths.toml)),
            ("env", Arg::Text(&p.paths.env)),
        ];
        fail(exit::CRITICAL, catalog, "update-rollback-failed", &args)
    };
    if let Err(refused) = write_both(&p.paths, &p.toml_text, &p.env_text, catalog, host) {
        return hand(refused.stderr.trim());
    }
    let back = systemd_action(name, "restart", p.paths.kind, vars, catalog, host);
    if back.code != exit::OK {
        return hand(&reason);
    }
    let args = [
        ("version", Arg::Text(&p.version)),
        ("old", Arg::Text(&p.old_dist)),
        ("reason", Arg::Text(&reason)),
    ];
    fail(exit::CRITICAL, catalog, "update-rolled-back", &args)
}

#[cfg(test)]
#[path = "update_cmd_tests.rs"]
mod tests;
