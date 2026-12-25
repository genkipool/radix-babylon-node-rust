//! `update apply VERSION [--yes] [PATH]`: installs an official release beside the running one,
//! switches the node to it and restarts it. If the node does not come back healthy on the new
//! version, the previous distribution is put back and the node restarted on it.
//!
//! Only releases whose checksums this radix-cli carries are installed (`init_dist`). The native
//! library must load from the distribution (`-Djava.library.path=<dist>`), so the Java code and
//! the library always change together; a node that loads it from elsewhere is left alone.

use std::ffi::OsString;

use radixd_i18n::{Arg, Catalog};

use crate::args::Args;
use crate::init_dist::{fetch, known_versions, release};
use crate::install::Service;
use crate::node_user::{RELEASES_DIR, can_open, release_home, unit_user};
use crate::service_cmd::systemd_action;
use crate::system_url::running_version;
use crate::update_check::version_numbers;
use crate::update_files::{Paths, Texts, write_both};
use crate::{Host, Outcome, exit, line, load_config, prefixed_env};

const LIBRARY_FLAG: &str = "-Djava.library.path=";

/// The first folder of the library path in the environment file's text, and where it sits.
pub(crate) fn library_dir(env: &str) -> Option<(usize, &str)> {
    let start = env.find(LIBRARY_FLAG)? + LIBRARY_FLAG.len();
    let rest = env.get(start..)?;
    let end = rest.find([' ', '"', '\'', '\n', ':']).unwrap_or(rest.len());
    Some((start, rest.get(..end)?))
}

/// The folder `init_dist::fetch` puts a release under: next to the running distribution, where
/// `user`, the node's, cannot lead root's download elsewhere.
pub(crate) fn release_base(dist: &str, user: Option<&str>, host: &dyn Host) -> String {
    let dist = dist.trim_end_matches('/');
    match dist.rsplit_once('/') {
        Some((parent, _)) if parent.ends_with("/dist") => {
            release_home(user, parent.trim_end_matches("/dist"), host)
        }
        // Not in a `…/dist/<version>` folder (a node installed by `babylonnode`).
        _ => RELEASES_DIR.to_owned(),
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
    let usage = || Outcome::refused(exit::USAGE, catalog, "update-usage", &[]);
    let args = Args::read(words, &[], &["yes"]).ok_or_else(usage)?;
    let yes = args.has("yes");
    let (version, path) = args.word_and_config().ok_or_else(usage)?;
    let service = Service::of(path).ok_or_else(|| {
        Outcome::refused(
            exit::USAGE,
            catalog,
            "update-not-a-service",
            &[("path", Arg::Text(path))],
        )
    })?;
    let release = release(version).ok_or_else(|| {
        let known = known_versions();
        Outcome::refused(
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
        Outcome::refused(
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
        return Err(Outcome::refused(
            exit::USAGE,
            catalog,
            "release-not-on-network",
            &args,
        ));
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
            Outcome::refused(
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
        return Err(Outcome::refused(
            exit::USAGE,
            catalog,
            "update-library-elsewhere",
            &args,
        ));
    }
    let validator = config.node_type == radixd_config::NodeType::Validator;
    needs_yes(version, running.as_deref(), validator, yes, catalog)?;
    alone(service, catalog, host)?;
    Ok(Prepared {
        version: version.to_owned(),
        release,
        paths: Paths {
            toml: path.to_owned(),
            env: env_path,
        },
        service,
        old_dist,
        toml_text,
        env_text,
        health_url,
        env_vars,
    })
}

/// An update restarts its node, which would stop another one that is running in its place.
fn alone(service: Service, catalog: &Catalog, host: &dyn Host) -> Result<(), Outcome> {
    let Some(other) = service.other_running(host) else {
        return Ok(());
    };
    let (unit, path) = (other.unit_name(), other.config_path());
    let args = [("unit", Arg::Text(&unit)), ("path", Arg::Text(&path))];
    let id = "update-other-running";
    Err(Outcome::refused(exit::CRITICAL, catalog, id, &args))
}

/// A validator, or a release older than the running one, is switched only with `--yes`.
fn needs_yes(
    version: &str,
    running: Option<&str>,
    validator: bool,
    yes: bool,
    catalog: &Catalog,
) -> Result<(), Outcome> {
    if yes {
        return Ok(());
    }
    if validator {
        let id = "update-validator-needs-yes";
        return Err(Outcome::refused(exit::USAGE, catalog, id, &[]));
    }
    let older = running
        .and_then(version_numbers)
        .is_some_and(|r| version_numbers(version) < Some(r));
    if older {
        let args = [("version", Arg::Text(version))];
        return Err(Outcome::refused(
            exit::USAGE,
            catalog,
            "update-older-needs-yes",
            &args,
        ));
    }
    Ok(())
}

/// Downloads, switches, restarts, and goes back when the node does not come back on it.
fn switch(
    name: &str,
    p: &Prepared,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let user = match unit_user(p.service, host) {
        Ok(u) => u,
        Err(refusal) => return refusal.outcome(exit::CRITICAL, catalog),
    };
    let base = release_base(&p.old_dist, user.as_deref(), host);
    let new_dist = match fetch(p.release, &base, host) {
        Ok(d) => d,
        Err(refusal) => return refusal.outcome(exit::CRITICAL, catalog),
    };
    if user.is_some_and(|u| !can_open(&u, &new_dist, host)) {
        let args = [("path", Arg::Text(&new_dist))];
        return Outcome::refused(exit::CRITICAL, catalog, "update-not-for-user", &args);
    }
    let env: Vec<(&str, &str)> = p
        .env_vars
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let Ok(new_toml) = radixd_config::set_key(&p.toml_text, "java.dist_dir", &new_dist, &env)
    else {
        let args = [("path", Arg::Text(&p.paths.toml))];
        return Outcome::refused(exit::CRITICAL, catalog, "api-config-refused", &args);
    };
    let new_env = with_library(&p.env_text, &new_dist);
    let new = Texts {
        toml: &new_toml.text,
        env: &new_env,
    };
    let old = Texts {
        toml: &p.toml_text,
        env: &p.env_text,
    };
    if let Err(refused) = write_both(&p.paths, &p.old_dist, &new, &old, catalog, host) {
        return refused;
    }
    let restarted = systemd_action(
        name,
        "restart",
        p.service.kind(),
        vars.clone(),
        catalog,
        host,
    );
    let now = running_version(&p.health_url, host);
    if restarted.code == exit::OK && now.as_deref() == Some(p.version.as_str()) {
        let args = [
            ("version", Arg::Text(&p.version)),
            ("old", Arg::Text(&p.old_dist)),
        ];
        return Outcome::out(exit::OK, line(catalog.text("update-done", &args)));
    }
    roll_back(name, p, (&new, &old), &restarted, vars, catalog, host)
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

/// Puts both files back from `new` to `old` and restarts the node on them.
fn roll_back(
    name: &str,
    p: &Prepared,
    (new, old): (&Texts<'_>, &Texts<'_>),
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
        Outcome::refused(exit::CRITICAL, catalog, "update-rollback-failed", &args)
    };
    if let Err(refused) = write_both(&p.paths, &p.old_dist, old, new, catalog, host) {
        return hand(refused.stderr.trim());
    }
    let back = systemd_action(name, "restart", p.service.kind(), vars, catalog, host);
    if back.code != exit::OK {
        return hand(&reason);
    }
    let args = [
        ("version", Arg::Text(&p.version)),
        ("old", Arg::Text(&p.old_dist)),
        ("reason", Arg::Text(&reason)),
    ];
    Outcome::refused(exit::CRITICAL, catalog, "update-rolled-back", &args)
}

#[cfg(test)]
#[path = "update_cmd_tests.rs"]
mod tests;
