//! `init --network=… --dist=…|--version=…`: a new node from nothing (plan §3.1, F1 exit), and
//! `systemd start|stop|restart`. Run as root: it makes the node's user and directory, writes
//! its files without ever replacing one, keeps the keystore password as an encrypted systemd
//! credential (the node makes its key on the first start) and installs the hardened unit.
//! Each step stops the rest when it fails, and says which one.

use radixd_i18n::{Arg, Catalog};

use crate::files::Host;
use crate::init_dist::{Release, dist_dir, fetch, known_versions, release};
use crate::init_files::{InitNetwork, InitSpec, InitType, environment, node_config, radixd_toml};
use crate::launch::KEYSTORE_PASSWORD_CREDENTIAL;
use crate::systemd_cmd::{UnitSpec, unit};
use crate::{DEFAULT_CONFIG, Outcome, exit, line, load_config};

/// Where `init` puts the node's files by default.
const DEFAULT_DIR: &str = "/srv/radixd";
/// The unit `init` installs and `systemd start` starts.
const UNIT_PATH: &str = "/etc/systemd/system/radixd.service";
/// The binary the unit runs.
pub(crate) const RADIXD_BINARY: &str = "/usr/local/bin/radixd";
/// Random bytes of a new keystore password.
const PASSWORD_BYTES: usize = 32;
/// How long `systemd start` waits for the node to answer: 120 checks, 5 seconds apart.
const START_CHECKS: u32 = 120;
const START_PAUSE_SECONDS: u64 = 5;

/// A refusal or a failed step: its message id and the one argument it names.
pub(crate) type Stop = (&'static str, &'static str, String);

/// The spec, the service user and the release to fetch, if `--version` names one.
fn init_args(args: &[&str]) -> Option<(InitSpec, String, Option<String>)> {
    let mut network = None;
    let mut node_type = Some(InitType::Full);
    let (mut dist, mut dir, mut host_ip, mut user, mut version) = (None, None, None, None, None);
    for a in args {
        let (key, value) = a.split_once('=')?;
        match key {
            "--network" => network = InitNetwork::from_arg(value),
            "--type" => node_type = InitType::from_arg(value),
            "--dist" => dist = Some(value.to_owned()),
            "--version" => version = Some(value.to_owned()),
            "--dir" => dir = Some(value.to_owned()),
            "--host-ip" => host_ip = Some(value.to_owned()),
            "--user" => user = Some(value.to_owned()),
            _ => return None,
        }
    }
    let absolute = |p: &String| p.starts_with('/');
    let dir = dir.unwrap_or_else(|| DEFAULT_DIR.to_owned());
    // Exactly one of the two: a distribution already on disk, or a release to fetch.
    let dist = match (dist, &version) {
        (Some(d), None) => Some(d).filter(absolute)?,
        (None, Some(v)) if !v.is_empty() => dist_dir(dir.trim_end_matches('/'), v),
        _ => return None,
    };
    let user = user.unwrap_or_else(|| "radixd".to_owned());
    if !absolute(&dir) || user.is_empty() {
        return None;
    }
    let spec = InitSpec {
        network: network?,
        node_type: node_type?,
        dir,
        dist: dist.trim_end_matches('/').to_owned(),
        host_ip: host_ip.filter(|h| !h.is_empty()),
    };
    Some((spec, user, version))
}

/// Runs `program args`, or names it as the step that failed.
pub(crate) fn run(host: &dyn Host, program: &str, args: &[&str]) -> Result<(), Stop> {
    host.command(program, args)
        .map(|_| ())
        .ok_or_else(|| step_failed(program, args))
}

pub(crate) fn step_failed(program: &str, args: &[&str]) -> Stop {
    let shown = std::iter::once(program)
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    ("step-failed", "command", shown)
}

/// Writes a new file the node's user may read but not change (root owns it, mode 0640).
fn write(host: &dyn Host, path: &str, text: &str, group: &str) -> Result<(), Stop> {
    host.create_new(path, text)
        .map_err(|e| (e.message_id(), "path", path.to_owned()))?;
    run(host, "chown", &[&format!("root:{group}"), path])?;
    run(host, "chmod", &["0640", path])
}

/// A new keystore password, kept where only systemd reads it: encrypted with `systemd-creds`
/// (systemd 250 and later), else a root-only plain file for `LoadCredential` (older systemd, such
/// as Ubuntu 22.04's 249). Never on a command line. Returns the credential's path.
fn keystore_credential(spec: &InitSpec, host: &dyn Host) -> Result<String, Stop> {
    let password = host
        .random_hex(PASSWORD_BYTES)
        .ok_or_else(|| ("init-no-random", "path", "/dev/urandom".to_owned()))?;
    if host.command("systemd-creds", &["--version"]).is_none() {
        let plain = spec.path(KEYSTORE_PASSWORD_CREDENTIAL);
        host.create_new(&plain, &password)
            .map_err(|e| (e.message_id(), "path", plain.clone()))?;
        return Ok(plain);
    }
    let cred = spec.path(&format!("{KEYSTORE_PASSWORD_CREDENTIAL}.cred"));
    let name = format!("--name={KEYSTORE_PASSWORD_CREDENTIAL}");
    let encrypt = ["encrypt", name.as_str(), "-", cred.as_str()];
    host.command_input("systemd-creds", &encrypt, &password)
        .ok_or_else(|| step_failed("systemd-creds", &encrypt))?;
    run(host, "chmod", &["0600", &cred])?;
    Ok(cred)
}

/// The distribution holds what the node needs to start.
fn check_dist(dist: &str, host: &dyn Host) -> Result<(), Stop> {
    if host.read(&format!("{dist}/bin/core")).is_err() {
        return Err(("init-no-dist", "path", dist.to_owned()));
    }
    let library = format!("{dist}/libcorerust.so");
    if host.mode(&library).is_none() {
        return Err(("init-no-library", "path", library));
    }
    Ok(())
}

fn steps(
    spec: &InitSpec,
    user: &str,
    fetched: Option<&Release>,
    host: &dyn Host,
) -> Result<Vec<String>, Stop> {
    for taken in [DEFAULT_CONFIG, UNIT_PATH] {
        if host.mode(taken).is_some() {
            return Err(("init-exists", "path", taken.to_owned()));
        }
    }
    if fetched.is_none() {
        check_dist(&spec.dist, host)?;
    }
    if host.command("id", &["-u", user]).is_none() {
        run(
            host,
            "useradd",
            &[
                "--system",
                "--user-group",
                "--no-create-home",
                "--home-dir",
                &spec.dir,
                "--shell",
                "/usr/sbin/nologin",
                user,
            ],
        )?;
    }
    let ledger = spec.path("ledger");
    run(
        host,
        "install",
        &[
            "-d", "-m", "0750", "-o", user, "-g", user, &spec.dir, &ledger,
        ],
    )?;
    if let Some(release) = fetched {
        fetch(release, &spec.dir, host)?;
        check_dist(&spec.dist, host)?;
    }
    run(host, "install", &["-d", "-m", "0755", "/etc/radixd"])?;
    let config = spec.path("node.config");
    let env = spec.path("environment");
    write(host, &config, &node_config(spec), user)?;
    write(host, &env, &environment(spec), user)?;
    let cred = keystore_credential(spec, host)?;
    write(host, DEFAULT_CONFIG, &radixd_toml(spec, &cred), user)?;
    let writable = [spec.dir.clone()];
    let text = unit(&UnitSpec {
        binary: RADIXD_BINARY,
        config: DEFAULT_CONFIG,
        user,
        stop_grace_seconds: radixd_config::DEFAULT_STOP_GRACE_SECONDS,
        writable: &writable,
        state_directory: true,
        keystore_password_credential: Some(&cred),
    });
    host.create_new(UNIT_PATH, &text)
        .map_err(|e| (e.message_id(), "path", UNIT_PATH.to_owned()))?;
    // A unit holds no secret, and `systemctl cat` should work for anyone.
    run(host, "chmod", &["0644", UNIT_PATH])?;
    Ok(vec![
        config,
        env,
        DEFAULT_CONFIG.to_owned(),
        cred,
        UNIT_PATH.to_owned(),
    ])
}

pub(crate) fn init(name: &str, args: &[&str], catalog: &Catalog, host: &dyn Host) -> Outcome {
    let Some((spec, user, version)) = init_args(args) else {
        return Outcome::err(
            exit::USAGE,
            line(catalog.text("usage", &[("name", Arg::Text(name))])),
        );
    };
    let fetched = match version.as_deref().map(|v| (v, release(v))) {
        None => None,
        Some((_, Some(r))) => Some(r),
        Some((v, None)) => {
            let known = known_versions();
            return Outcome::err(
                exit::USAGE,
                line(catalog.text(
                    "init-unknown-version",
                    &[("version", Arg::Text(v)), ("known", Arg::Text(&known))],
                )),
            );
        }
    };
    // Files a failed run leaves behind are named, so the operator can remove them and retry:
    // init never replaces a file, so it would refuse them on the next run.
    let ours = [
        spec.path("node.config"),
        spec.path("environment"),
        DEFAULT_CONFIG.to_owned(),
        spec.path(KEYSTORE_PASSWORD_CREDENTIAL),
        spec.path(&format!("{KEYSTORE_PASSWORD_CREDENTIAL}.cred")),
        UNIT_PATH.to_owned(),
    ];
    let exists = |p: &str| host.mode(p).is_some() || host.read(p).is_ok();
    let before: Vec<bool> = ours.iter().map(|p| exists(p)).collect();
    match steps(&spec, &user, fetched, host) {
        Ok(written) => {
            let mut out = String::new();
            for path in &written {
                out.push_str(&line(
                    catalog.text("init-written", &[("path", Arg::Text(path))]),
                ));
            }
            let next = match spec.node_type {
                InitType::Full => "init-next-full",
                InitType::Validator => "init-next-validator",
            };
            out.push_str(&line(catalog.text(next, &[("name", Arg::Text(name))])));
            Outcome::out(exit::OK, out)
        }
        Err((id, key, value)) => {
            let mut err = line(catalog.text(id, &[(key, Arg::Text(&value))]));
            for (path, _) in ours.iter().zip(before).filter(|(p, was)| !was && exists(p)) {
                err.push_str(&line(
                    catalog.text("init-left", &[("path", Arg::Text(path))]),
                ));
            }
            Outcome::err(exit::CRITICAL, err)
        }
    }
}

/// `systemd start|stop|restart`: `start` also waits until the node answers its health check.
pub(crate) fn systemd_action(
    name: &str,
    action: &str,
    vars: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let failed = |(id, key, value): Stop| {
        Outcome::err(
            exit::CRITICAL,
            line(catalog.text(id, &[(key, Arg::Text(&value))])),
        )
    };
    let steps: &[&[&str]] = match action {
        "start" => &[&["daemon-reload"], &["enable", "--now", "radixd"]],
        _ => &[&[action, "radixd"]],
    };
    for args in steps {
        if let Err(stop) = run(host, "systemctl", args) {
            return failed(stop);
        }
    }
    if action != "start" {
        return Outcome::out(exit::OK, String::new());
    }
    let checked = match load_config(DEFAULT_CONFIG, vars, catalog, &|p| host.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let url = checked.config.health_url();
    for _ in 0..START_CHECKS {
        let status = host
            .get(url)
            .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get("status")?.as_str().map(str::to_owned));
        if let Some(status) = status {
            return Outcome::out(
                exit::OK,
                line(catalog.text(
                    "systemd-started",
                    &[("status", Arg::Text(&status)), ("name", Arg::Text(name))],
                )),
            );
        }
        host.pause(START_PAUSE_SECONDS);
    }
    Outcome::err(
        exit::WARNING,
        line(catalog.text("systemd-start-slow", &[("url", Arg::Text(url))])),
    )
}

#[cfg(test)]
#[path = "init_cmd_tests.rs"]
mod tests;
