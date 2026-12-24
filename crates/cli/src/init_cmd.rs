//! `init --network=… --dist=…|--version=…`: a new node from nothing, or a
//! second node of the other type sharing the first one's ledger (`init_shared`). Run as root: it makes the node's user and directory, writes
//! its files without ever replacing one, keeps the keystore password as an encrypted systemd
//! credential (the node makes its key on the first start) and installs the hardened unit.
//! Each step stops the rest when it fails, and says which one.

use radixd_i18n::{Arg, Catalog};

use crate::files::Host;
use crate::init_cred::{Tpm2, keystore_credential};
use crate::init_dist::{Release, fetch, known_versions, release, release_dir};
use crate::init_files::{InitNetwork, InitSpec, InitType, environment, node_config, radixd_toml};
use crate::init_shared::{FIRST_UNIT, first_node};
use crate::launch::KEYSTORE_PASSWORD_CREDENTIAL;
use crate::systemd_cmd::{UnitSpec, unit};
use crate::{Outcome, exit, line};

/// Where `init` puts the node's files by default.
const DEFAULT_DIR: &str = "/srv/radixd";

/// The unit file of `spec`'s node.
fn unit_path(spec: &InitSpec) -> String {
    format!("/etc/systemd/system/{}.service", spec.unit_name())
}
/// The binary the unit runs.
pub(crate) const RADIXD_BINARY: &str = "/usr/local/bin/radixd";

/// A refusal or a failed step: its message id and the one argument it names.
pub(crate) type Stop = (&'static str, &'static str, String);

/// What `init` was asked for.
struct InitArgs {
    spec: InitSpec,
    user: String,
    /// The release to fetch, if `--version` names one.
    version: Option<String>,
    tpm2: Tpm2,
    /// `--ask-password`: the keystore password is typed at each start, not kept.
    ask: bool,
}

fn init_args(args: &[&str]) -> Option<InitArgs> {
    let mut network = None;
    let mut tpm2_asked = false;
    let mut ask = false;
    let mut indexes = Some(true);
    let mut node_type = Some(InitType::Full);
    let (mut dist, mut dir, mut host_ip, mut user, mut version) = (None, None, None, None, None);
    for a in args {
        if *a == "--tpm2" {
            tpm2_asked = true;
            continue;
        }
        if *a == "--ask-password" {
            ask = true;
            continue;
        }
        let (key, value) = a.split_once('=')?;
        match key {
            "--network" => network = InitNetwork::from_arg(value),
            "--type" => node_type = InitType::from_arg(value),
            "--indexes" => {
                indexes = match value {
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => None,
                };
            }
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
        (None, Some(v)) if !v.is_empty() => release_dir(dir.trim_end_matches('/'), v),
        _ => return None,
    };
    let user = user.unwrap_or_else(|| "radixd".to_owned());
    // A password typed at each start is sealed nowhere.
    if !absolute(&dir) || user.is_empty() || (ask && tpm2_asked) {
        return None;
    }
    let spec = InitSpec {
        network: network?,
        node_type: node_type?,
        dir,
        dist: dist.trim_end_matches('/').to_owned(),
        host_ip: host_ip.filter(|h| !h.is_empty()),
        indexes: indexes?,
        shared: None,
    };
    let tpm2 = match (tpm2_asked, spec.node_type) {
        (true, _) => Tpm2::Required,
        (false, InitType::Full) => Tpm2::IfPresent,
        (false, InitType::Validator) => Tpm2::Never,
    };
    Some(InitArgs {
        spec,
        user,
        version,
        tpm2,
        ask,
    })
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

/// The node's folders. The one that holds them, and the files root edits, is root's: whoever
/// owns a folder can put another file, or a link, in the place of any file inside, and root
/// would then read or write it.
fn folders(spec: &InitSpec, user: &str, host: &dyn Host) -> Result<(), Stop> {
    let work = spec.work();
    let make = |owner: &str, dirs: &[&str]| {
        let mode = ["-d", "-m", "0750", "-o", owner, "-g", user];
        run(host, "install", &[&mode[..], dirs].concat())
    };
    if spec.shared.is_none() {
        make("root", &[&spec.dir])?;
        return make(user, &[&spec.path("ledger"), &work]);
    }
    // A node sharing a ledger leaves the first node's folder and ledger as they are. In a folder
    // of the node's user the new one is made as that user, never by root.
    let owner = host.command("stat", &["-c", "%U", &spec.dir]);
    if owner.is_some_and(|o| o.trim() == user) {
        let as_user = ["-u", user, "--", "mkdir", "-p", "-m", "0750", &work];
        return run(host, "runuser", &as_user);
    }
    make(user, &[&work])
}

/// The files written, and whether the keystore password is sealed to the TPM2.
fn steps(
    spec: &InitSpec,
    user: &str,
    fetched: Option<&Release>,
    tpm2: Tpm2,
    ask: Option<&str>,
    host: &dyn Host,
) -> Result<(Vec<String>, bool), Stop> {
    let (toml, unit_file) = (spec.toml_path(), unit_path(spec));
    for taken in [&toml, &unit_file] {
        if host.mode(taken).is_some() {
            return Err(("init-exists", "path", taken.clone()));
        }
    }
    if fetched.is_none() {
        check_dist(&spec.dist, host)?;
    }
    // A user made here runs this node alone, so its unit may clear the user's IPC on stop.
    let created_user = host.command("id", &["-u", user]).is_none();
    if created_user {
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
    folders(spec, user, host)?;
    if let Some(release) = fetched {
        fetch(release, &spec.dir, host)?;
        check_dist(&spec.dist, host)?;
    }
    // init runs as root, which opens anything: the node runs as `user`, who must reach the
    // distribution through every folder above it.
    let core = format!("{}/bin/core", spec.dist);
    let library = format!("{}/libcorerust.so", spec.dist);
    let as_user = ["-u", user, "--", "test", "-x", &core, "-a", "-r", &library];
    if host.command("runuser", &as_user).is_none() {
        return Err(("init-dist-not-for-user", "path", spec.dist.clone()));
    }
    run(host, "install", &["-d", "-m", "0755", "/etc/radixd"])?;
    let config = spec.file("node.config");
    let env = spec.file("environment");
    write(host, &config, &node_config(spec), user)?;
    write(host, &env, &environment(spec), user)?;
    let (cred, sealed) = match ask {
        Some(_) => (None, false),
        None => keystore_credential(spec, tpm2, host).map(|(c, s)| (Some(c), s))?,
    };
    write(host, &toml, &radixd_toml(spec, cred.as_deref()), user)?;
    let ledger = spec
        .shared
        .as_ref()
        .map_or_else(|| spec.path("ledger"), |s| s.location.clone());
    let writable = [spec.work(), ledger];
    let text = unit(&UnitSpec {
        binary: RADIXD_BINARY,
        config: &toml,
        user,
        stop_grace_seconds: radixd_config::DEFAULT_STOP_GRACE_SECONDS,
        writable: &writable,
        state_directory: true,
        keystore_password_credential: cred.as_deref(),
        conflicts: spec.shared.as_ref().map(|_| FIRST_UNIT),
        ask_password: ask,
        exclusive_user: created_user && spec.shared.is_none(),
    });
    host.create_new(&unit_file, &text)
        .map_err(|e| (e.message_id(), "path", unit_file.clone()))?;
    // A unit holds no secret, and `systemctl cat` should work for anyone.
    run(host, "chmod", &["0644", &unit_file])?;
    let mut written = vec![config, env, toml];
    written.extend(cred);
    written.push(unit_file);
    Ok((written, sealed))
}

pub(crate) fn init(name: &str, args: &[&str], catalog: &Catalog, host: &dyn Host) -> Outcome {
    let Some(InitArgs {
        mut spec,
        mut user,
        version,
        tpm2,
        ask,
    }) = init_args(args)
    else {
        return Outcome::err(
            exit::USAGE,
            line(catalog.text("usage", &[("name", Arg::Text(name))])),
        );
    };
    let fetched = match version.as_deref().map(|v| (v, release(v))) {
        None => None,
        Some((v, Some(r))) if !r.runs_on(spec.network.label()) => {
            let args = [
                ("version", Arg::Text(v)),
                ("network", Arg::Text(spec.network.label())),
            ];
            return Outcome::err(
                exit::USAGE,
                line(catalog.text("release-not-on-network", &args)),
            );
        }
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
    let failed = |(id, key, value): Stop| {
        Outcome::err(
            exit::CRITICAL,
            line(catalog.text(id, &[(key, Arg::Text(&value))])),
        )
    };
    match first_node(spec.network, spec.node_type, host) {
        Err(stop) => return failed(stop),
        Ok(None) => {}
        // Beside the first node: its directory, its user (who owns the ledger), its ledger.
        Ok(Some(first)) => {
            // Only what the shared ledger already has: the node refuses to change it.
            let asked = args.iter().find_map(|a| a.strip_prefix("--indexes="));
            let has = first.ledger.execution_index;
            if asked.is_some_and(|a| (a == "on") != has) {
                let state = if has { "on" } else { "off" };
                return failed(("init-shared-indexes", "state", state.to_owned()));
            }
            spec.dir = first.dir;
            user = first.user;
            spec.shared = Some(first.ledger);
            if let Some(v) = &version {
                spec.dist = release_dir(spec.dir.trim_end_matches('/'), v);
            }
        }
    }
    // Files a failed run leaves behind are named, so the operator can remove them and retry:
    // init never replaces a file, so it would refuse them on the next run.
    let ours = [
        spec.file("node.config"),
        spec.file("environment"),
        spec.toml_path(),
        spec.file(KEYSTORE_PASSWORD_CREDENTIAL),
        spec.file(&format!("{KEYSTORE_PASSWORD_CREDENTIAL}.cred")),
        unit_path(&spec),
    ];
    let exists = |p: &str| host.mode(p).is_some() || host.read(p).is_ok();
    let before: Vec<bool> = ours.iter().map(|p| exists(p)).collect();
    let prompt = catalog.text("keystore-prompt", &[]);
    let ask = ask.then_some(prompt.as_str());
    match steps(&spec, &user, fetched, tpm2, ask, host) {
        Ok((written, sealed)) => {
            let mut out = String::new();
            for path in &written {
                out.push_str(&line(
                    catalog.text("init-written", &[("path", Arg::Text(path))]),
                ));
            }
            if sealed {
                out.push_str(&line(catalog.text("init-sealed-tpm2", &[])));
            }
            if ask.is_some() {
                out.push_str(&line(catalog.text("init-ask-password", &[])));
            }
            let next = match (spec.shared.is_some(), spec.node_type) {
                (true, _) => "init-next-pair",
                (false, InitType::Full) => "init-next-full",
                (false, InitType::Validator) => "init-next-validator",
            };
            let kind = spec.node_type.label();
            out.push_str(&line(catalog.text(
                next,
                &[("name", Arg::Text(name)), ("type", Arg::Text(kind))],
            )));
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

#[cfg(test)]
#[path = "init_cmd_tests.rs"]
mod tests;
