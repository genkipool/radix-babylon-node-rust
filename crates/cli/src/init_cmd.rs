//! `init --network=… --dist=…|--version=…`: a new node from nothing, or a
//! second node of the other type sharing the first one's ledger (`init_shared`). Run as root: it makes the node's user and directory, writes
//! its files without ever replacing one, keeps the keystore password as an encrypted systemd
//! credential (the node makes its key on the first start) and installs the hardened unit.
//! Each step stops the rest when it fails, and says which one.

use radixd_config::{Network, NodeType};
use radixd_i18n::{Arg, Catalog};

use crate::args::Args;
use crate::host::Host;
use crate::init_cred::{Tpm2, keystore_credential};
use crate::init_dist::{Release, fetch, known_versions, release, release_dir};
use crate::init_files::{InitSpec, environment, node_config, radixd_toml};
use crate::init_shared::first_node;
use crate::install::{FIRST_UNIT, RADIXD_BINARY, place_program};
use crate::launch::KEYSTORE_PASSWORD_CREDENTIAL;
use crate::node_user::{can_open, open_folder, planted_link, release_home};
use crate::outcome::Refusal;
use crate::steps::run_step;
use crate::systemd_cmd::{UnitSpec, unit};
use crate::{Outcome, exit, line};

/// Where `init` puts the node's files by default.
const DEFAULT_DIR: &str = "/srv/radixd";

/// What `init` was asked for.
struct InitArgs {
    spec: InitSpec,
    user: String,
    /// The release to fetch, if `--version` names one.
    version: Option<String>,
    tpm2: Tpm2,
    /// `--ask-password`: the keystore password is typed at each start, not kept.
    ask: bool,
    /// `--indexes=on|off`, if given.
    indexes: Option<bool>,
}

fn init_args(args: &[&str]) -> Option<InitArgs> {
    let args = Args::read(
        args,
        &[
            "network", "type", "indexes", "dist", "version", "dir", "host-ip", "user",
        ],
        &["tpm2", "ask-password"],
    )
    .filter(|args| args.rest.is_empty())?;
    // init sets up only the public networks: their seeds and genesis ship with radixd.
    let network = args.value("network")?.parse().ok();
    let network = network.filter(|n| *n != Network::Localnet)?;
    let node_type = args
        .value("type")
        .map_or(Some(NodeType::Full), |t| t.parse().ok())?;
    let indexes = match args.value("indexes") {
        None => None,
        Some("on") => Some(true),
        Some("off") => Some(false),
        Some(_) => return None,
    };
    let (tpm2_asked, ask) = (args.has("tpm2"), args.has("ask-password"));
    let version = args.value("version");
    let dir = args.value("dir").unwrap_or(DEFAULT_DIR);
    // Exactly one of the two: a distribution already on disk, or a release to fetch.
    let dist = match (args.value("dist"), version) {
        (Some(d), None) => Some(d).filter(|d| d.starts_with('/'))?.to_owned(),
        (None, Some(v)) if !v.is_empty() => release_dir(dir.trim_end_matches('/'), v),
        _ => return None,
    };
    let user = args.value("user").unwrap_or("radixd");
    // A password typed at each start is sealed nowhere.
    if !dir.starts_with('/') || user.is_empty() || (ask && tpm2_asked) {
        return None;
    }
    let spec = InitSpec {
        network,
        node_type,
        dir: dir.to_owned(),
        dist: dist.trim_end_matches('/').to_owned(),
        host_ip: args
            .value("host-ip")
            .filter(|h| !h.is_empty())
            .map(str::to_owned),
        indexes: indexes.unwrap_or(true),
        shared: None,
        official: version.is_some(),
    };
    let tpm2 = match (tpm2_asked, spec.node_type) {
        (true, _) => Tpm2::Required,
        (false, NodeType::Full) => Tpm2::IfPresent,
        (false, NodeType::Validator) => Tpm2::Never,
    };
    Some(InitArgs {
        spec,
        user: user.to_owned(),
        version: version.map(str::to_owned),
        tpm2,
        ask,
        indexes,
    })
}

/// Writes a new file the node's user may read but not change (root owns it, mode 0640).
fn write(host: &dyn Host, path: &str, text: &str, group: &str) -> Result<(), Refusal> {
    host.create_new(path, text)
        .map_err(|e| Refusal::new(e.message_id(), "path", path.to_owned()))?;
    run_step(host, "chown", &[&format!("root:{group}"), path])?;
    run_step(host, "chmod", &["0640", path])
}

/// The distribution holds what the node needs to start.
fn check_dist(dist: &str, host: &dyn Host) -> Result<(), Refusal> {
    if host.read(&format!("{dist}/bin/core")).is_err() {
        return Err(Refusal::new("init-no-dist", "path", dist.to_owned()));
    }
    let library = format!("{dist}/libcorerust.so");
    if host.mode(&library).is_none() {
        return Err(Refusal::new("init-no-library", "path", library));
    }
    Ok(())
}

/// The node's folders. The one that holds them, and the files root edits, is root's: whoever
/// owns a folder can put another file, or a link, in the place of any file inside, and root
/// would then read or write it. A link left there before it was root's is refused: `install`
/// would give the node's user the folder it points to.
fn folders(spec: &InitSpec, user: &str, host: &dyn Host) -> Result<(), Refusal> {
    let work = spec.work();
    let make = |owner: &str, dirs: &[&str]| {
        let mode = ["-d", "-m", "0750", "-o", owner, "-g", user];
        run_step(host, "install", &[&mode[..], dirs].concat())
    };
    // A node sharing a ledger leaves the first node's folder and ledger as they are.
    // A first node's own folder becomes root's here; those above it are as they were.
    let asked = match &spec.shared {
        None => spec
            .dir
            .trim_end_matches('/')
            .rsplit_once('/')
            .map_or("/", |(above, _)| above),
        Some(_) => &spec.dir,
    };
    let asked = if asked.is_empty() { "/" } else { asked };
    if let Some(open) = open_folder(user, &[asked], host) {
        // There or in a folder above, that user could swap what root is about to write there, whatever root checks first.
        // Closing a folder everybody uses, such as /tmp, would break the machine.
        let everybody_s = host.mode(&open).is_some_and(|m| m & 0o002 != 0);
        let id = if everybody_s {
            "init-shared-folder"
        } else {
            "init-open-folder"
        };
        return Err(Refusal::new(id, "path", open));
    }
    if spec.shared.is_none() {
        make("root", &[&spec.dir])?;
    }
    if let Some(link) = planted_link(&spec.dir, host)? {
        return Err(Refusal::new("init-planted-link", "path", link));
    }
    if spec.shared.is_none() {
        return make(user, &[&spec.path("ledger"), &work]);
    }
    make(user, &[&work])
}

/// The files written, and whether the keystore password is sealed to the TPM2.
fn steps(
    spec: &mut InitSpec,
    user: &str,
    fetched: Option<&Release>,
    tpm2: Tpm2,
    ask: Option<&str>,
    host: &dyn Host,
) -> Result<(Vec<String>, bool), Refusal> {
    let (toml, unit_file) = (spec.service().config_path(), spec.service().unit_path());
    for taken in [&toml, &unit_file] {
        if host.mode(taken).is_some() {
            return Err(Refusal::new("init-exists", "path", taken.clone()));
        }
    }
    if fetched.is_none() {
        check_dist(&spec.dist, host)?;
    }
    // A user made here runs this node alone, so its unit may clear the user's IPC on stop.
    let created_user = host.command("id", &["-u", user]).is_none();
    if created_user {
        run_step(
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
        spec.dist = fetch(release, &release_home(Some(user), &spec.dir, host), host)?;
        check_dist(&spec.dist, host)?;
    }
    // init runs as root, which opens anything: the node runs as `user`, who must reach the
    // distribution through every folder above it.
    if !can_open(user, &spec.dist, host) {
        return Err(Refusal::new(
            "init-dist-not-for-user",
            "path",
            spec.dist.clone(),
        ));
    }
    // Only now: a folder or a distribution refused above leaves no program behind.
    let mut written = place_program(host)?;
    run_step(host, "install", &["-d", "-m", "0755", "/etc/radixd"])?;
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
        .map_err(|e| Refusal::new(e.message_id(), "path", unit_file.clone()))?;
    // A unit holds no secret, and `systemctl cat` should work for anyone.
    run_step(host, "chmod", &["0644", &unit_file])?;
    written.extend([config, env, toml]);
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
        indexes,
    }) = init_args(args)
    else {
        return Outcome::err(
            exit::USAGE,
            line(catalog.text("usage", &[("name", Arg::Text(name))])),
        );
    };
    let fetched = match version.as_deref().map(|v| (v, release(v))) {
        None => None,
        Some((v, Some(r))) if !r.runs_on(spec.network.name()) => {
            let args = [
                ("version", Arg::Text(v)),
                ("network", Arg::Text(spec.network.name())),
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
    let failed = |refusal: Refusal| refusal.outcome(exit::CRITICAL, catalog);
    match first_node(spec.network, spec.node_type, host) {
        Err(stop) => return failed(stop),
        Ok(None) => {}
        // Beside the first node: its directory, its user (who owns the ledger), its ledger.
        Ok(Some(first)) => {
            // Only what the shared ledger already has: the node refuses to change it.
            let has = first.ledger.execution_index;
            if indexes.is_some_and(|asked| asked != has) {
                let state = if has { "on" } else { "off" };
                return failed(Refusal::new(
                    "init-shared-indexes",
                    "state",
                    state.to_owned(),
                ));
            }
            spec.dir = first.dir;
            user = first.user;
            spec.shared = Some(first.ledger);
        }
    }
    // Files a failed run leaves behind are named, so the operator can remove them and retry:
    // init never replaces a file, so it would refuse them on the next run.
    let ours = [
        spec.file("node.config"),
        spec.file("environment"),
        spec.service().config_path(),
        spec.file(KEYSTORE_PASSWORD_CREDENTIAL),
        spec.file(&format!("{KEYSTORE_PASSWORD_CREDENTIAL}.cred")),
        spec.service().unit_path(),
    ];
    let exists = |p: &str| host.mode(p).is_some();
    let before: Vec<bool> = ours.iter().map(|p| exists(p)).collect();
    let prompt = catalog.text("keystore-prompt", &[]);
    let ask = ask.then_some(prompt.as_str());
    match steps(&mut spec, &user, fetched, tpm2, ask, host) {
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
                (false, NodeType::Full) => "init-next-full",
                (false, NodeType::Validator) => "init-next-validator",
            };
            let kind = spec.node_type.name();
            out.push_str(&line(catalog.text(
                next,
                &[("name", Arg::Text(name)), ("type", Arg::Text(kind))],
            )));
            Outcome::out(exit::OK, out)
        }
        Err(refusal) => {
            let mut err = refusal.outcome(exit::CRITICAL, catalog).stderr;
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
