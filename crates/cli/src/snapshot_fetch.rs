//! `ledger snapshot fetch --from=URL [--sha256=HEX] [--yes] [file]`: downloads a
//! snapshot over HTTPS (or from a `file://` path), checks its sha256 and that it holds only
//! `state_manager`, and with `--yes` puts it in place of the node's database.
//!
//! `address_book` and `consensus_safety_store` are never touched, so a validator never votes
//! again in a round it already voted in. The old database is moved aside, not deleted, and comes
//! back by itself when the node does not start healthy on the new one.

use std::ffi::OsString;

use radixd_i18n::{Arg, Catalog};

use crate::args::Args;
use crate::host::Host;
use crate::node_user::{as_user, can_redirect, unit_user};
use crate::outcome::Refusal;
use crate::service_cmd::systemd_action;
use crate::snapshot_cmd::{Target, check_archive};
use crate::snapshot_manifest::{Packing, STATE_DIR, archive_url, is_sha256, parse_manifest};
use crate::snapshot_shell::unpack;
use crate::steps::sha256;
use crate::units::gigabytes;
use crate::wal_layout::closed;
use crate::{Outcome, exit, line};

/// What is to be downloaded.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) url: String,
    pub(crate) name: String,
    pub(crate) sha256: String,
    /// Room the download and the unpacked database need, when the manifest says.
    pub(crate) room: u64,
}

const CURL: [&str; 7] = [
    "--proto",
    "=https,file",
    "--tlsv1.2",
    "-fsSL",
    "--retry",
    "3",
    "--",
];

/// The arguments: `(from, sha256, yes, config path)`.
fn words_of<'a>(words: &[&'a str]) -> Option<(&'a str, Option<&'a str>, bool, &'a str)> {
    let args = Args::read(words, &["from", "sha256"], &["yes"])?;
    let path = match args.rest[..] {
        [] => crate::DEFAULT_CONFIG,
        [path] => path,
        _ => return None,
    };
    let from = args
        .value("from")
        .filter(|f| f.starts_with("https://") || f.starts_with("file:///"))?;
    Some((from, args.value("sha256"), args.has("yes"), path))
}

/// The archive to fetch: from a manifest (`.json`) for this network, or an archive whose
/// sha256 is given.
fn wanted(
    from: &str,
    sha: Option<&str>,
    network: &str,
    host: &dyn Host,
) -> Result<Wanted, Refusal> {
    if std::path::Path::new(from)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        let mut args = CURL.to_vec();
        args.push(from);
        let text = host.command("curl", &args).unwrap_or_default();
        let m = parse_manifest(&text).ok_or(Refusal::new(
            "snapshot-bad-manifest",
            "value",
            from.to_owned(),
        ))?;
        if m.network != network {
            return Err(Refusal::new("snapshot-other-network", "value", m.network));
        }
        return Ok(Wanted {
            url: archive_url(from, &m.archive.name),
            room: m.archive.bytes.saturating_add(m.unpacked_bytes),
            name: m.archive.name,
            sha256: m.archive.sha256,
        });
    }
    let sha = sha.filter(|s| is_sha256(s)).ok_or(Refusal::new(
        "snapshot-needs-sha256",
        "value",
        from.to_owned(),
    ))?;
    let name = from.rsplit('/').next().unwrap_or_default();
    if Packing::of(name).is_none() {
        return Err(Refusal::new(
            "snapshot-bad-archive",
            "value",
            name.to_owned(),
        ));
    }
    Ok(Wanted {
        url: from.to_owned(),
        name: name.to_owned(),
        sha256: sha.to_owned(),
        room: 0,
    })
}

/// The download folder: beside the ledger, on the same disk.
pub(crate) fn work_dir(ledger: &str) -> String {
    match ledger.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => format!("{parent}/snapshot-download"),
        _ => format!("{}/snapshot-download", crate::install::STATE_DIR),
    }
}

pub(crate) fn fetch(
    name: &str,
    words: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let Some((from, sha, yes, path)) = words_of(words) else {
        return Outcome::refused(exit::USAGE, catalog, "snapshot-usage", &[]);
    };
    let t = match Target::of(path, vars.clone(), catalog, host) {
        Ok(t) => t,
        Err(o) => return o,
    };
    let refused = |refusal: Refusal| refusal.outcome(exit::CRITICAL, catalog);
    let w = match wanted(from, sha, t.network, host) {
        Ok(w) => w,
        Err(e) => return refused(e),
    };
    let work = work_dir(&t.ledger);
    let file = format!("{work}/{}", w.name);
    if host.free_bytes(&t.ledger).is_some_and(|f| f < w.room) {
        let gb = gigabytes(w.room);
        let args = [("path", Arg::Text(&t.ledger)), ("gb", Arg::Decimal(&gb))];
        return Outcome::refused(exit::CRITICAL, catalog, "snapshot-no-room", &args);
    }
    // Beside a ledger whose parent is the node's user's, that user downloads and unpacks: never
    // root, since the archive could be another one after its check.
    let parent = work.trim_end_matches("/snapshot-download");
    let user = match unit_user(t.service, host) {
        Ok(u) => u,
        Err(e) => return refused(e),
    };
    let user = user.filter(|u| can_redirect(Some(u), parent, "snapshot-download", host));
    if sha256(host, &file).as_deref() != Some(w.sha256.as_str()) {
        let mut args = CURL.to_vec();
        args.splice(..0, ["-o", file.as_str()]);
        args.push(&w.url);
        let run = |program: &str, args: &[&str]| match &user {
            Some(u) => as_user(u, &[&[program], args].concat(), host).is_some(),
            None => host.command(program, args).is_some(),
        };
        let made = run("mkdir", &["-p", &work]);
        // An older radix-cli made the folder as root.
        if let Some(u) = user
            .as_deref()
            .filter(|u| made && as_user(u, &["test", "-w", &work], host).is_none())
        {
            let args = [("path", Arg::Text(&work)), ("user", Arg::Text(u))];
            return Outcome::refused(exit::CRITICAL, catalog, "snapshot-folder-closed", &args);
        }
        let fetched = made && run("rm", &["-f", &file]) && run("curl", &args);
        if !fetched {
            return refused(Refusal::new("snapshot-download-failed", "value", w.url));
        }
    }
    if let Err(refusal) = check_archive(host, &file, &w.sha256) {
        let _ = host.command("rm", &["-f", &file]);
        return refused(refusal);
    }
    if !yes {
        let args = [("path", Arg::Text(&file)), ("ledger", Arg::Text(&t.ledger))];
        return Outcome::out(exit::OK, line(catalog.text("snapshot-fetched", &args)));
    }
    install(name, &t, (&file, user.as_deref()), vars, catalog, host)
}

/// The swap of the node's database, and what it needs to go back.
struct Swap<'a> {
    name: &'a str,
    kind: Option<&'static str>,
    vars: Vec<(OsString, OsString)>,
    catalog: &'a Catalog,
    host: &'a dyn Host,
    /// Whether the node was running, and so has to run again.
    was_active: bool,
    /// Where the node's database is.
    state: String,
    /// Where the previous one waits; `None` when there was none.
    aside: Option<String>,
}

impl Swap<'_> {
    /// Asks the service to `start` or `stop`; what it said when it did not.
    fn service(&self, action: &str) -> Result<(), String> {
        let out = systemd_action(
            self.name,
            action,
            self.kind,
            self.vars.clone(),
            self.catalog,
            self.host,
        );
        if out.code == exit::OK {
            return Ok(());
        }
        Err(format!("{}{}", out.stdout, out.stderr).trim().to_owned())
    }

    fn moved(&self, from: &str, to: &str) -> bool {
        self.host.command("mv", &["-T", from, to]).is_some()
    }

    /// The end of a swap that did not work: `id` when the node is as it was before.
    /// `cleared` is whether the new database is out of the way. The node is never started
    /// without its previous database: it would begin a new one from nothing.
    fn go_back(&self, cleared: bool, id: &str, reason: &str, failed: &str) -> Outcome {
        let old = self.aside.as_deref();
        let back = cleared && old.is_none_or(|aside| self.moved(aside, &self.state));
        if !back {
            return self.refused("snapshot-rollback-failed", reason, failed);
        }
        self.run_again(id, reason, failed)
    }

    /// Starts the node again on its own database, if it was running, and says `id`.
    fn run_again(&self, id: &str, reason: &str, failed: &str) -> Outcome {
        if self.was_active
            && let Err(said) = self.service("start")
        {
            return self.refused("snapshot-back-not-started", &said, failed);
        }
        self.refused(id, reason, failed)
    }

    fn refused(&self, id: &str, reason: &str, failed: &str) -> Outcome {
        let args = [
            ("reason", Arg::Text(reason)),
            ("failed", Arg::Text(failed)),
            ("state", Arg::Text(&self.state)),
            ("old", Arg::Text(self.aside.as_deref().unwrap_or("-"))),
        ];
        Outcome::refused(exit::CRITICAL, self.catalog, id, &args)
    }
}

/// Stops the node, makes sure nothing else has its database open, moves it aside, unpacks `file`
/// (as `user` when given), starts it again, and goes back when it does not come back healthy. A node that was stopped stays stopped. Nothing is removed unless
/// the previous database is already aside.
fn install(
    name: &str,
    t: &Target,
    (file, user): (&str, Option<&str>),
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let state = format!("{}/{STATE_DIR}", t.ledger);
    let had_state = host.mode(&state).is_some();
    let swap = Swap {
        name,
        kind: t.service.kind(),
        vars,
        catalog,
        host,
        // Between two tries counts: systemd would start it while its database is replaced.
        was_active: t.service.up(host),
        aside: had_state.then(|| format!("{state}.before-snapshot-{}", host.now_unix())),
        state,
    };
    let owner = host.command("stat", &["-c", "%U:%G", &t.ledger]);
    if swap.was_active
        && let Err(said) = swap.service("stop")
    {
        return swap.refused("snapshot-not-stopped", &said, "-");
    }
    if let Err(e) = closed(std::path::Path::new(&t.ledger)) {
        return swap.run_again("snapshot-in-use", &e.to_string(), "-");
    }
    if let Some(aside) = &swap.aside
        && !swap.moved(&swap.state, aside)
    {
        return swap.run_again("snapshot-not-moved", "-", "-");
    }
    let program = Packing::of(file).map_or("zstd", Packing::program);
    let own = || {
        let owner = owner.as_deref()?.trim();
        host.command("chown", &["-R", owner, &swap.state])
    };
    let placed =
        unpack(host, user, (file, program), &t.ledger) && (user.is_some() || own().is_some());
    if !placed {
        let cleared = host.command("rm", &["-rf", &swap.state]).is_some();
        let reason = catalog.text("snapshot-unpack-failed", &[]);
        return swap.go_back(cleared, "snapshot-install-failed", &reason, "-");
    }
    let args = [("old", Arg::Text(swap.aside.as_deref().unwrap_or("-")))];
    if !swap.was_active {
        let of = |kind| format!("systemd start --type={kind}");
        let start = swap.kind.map_or_else(|| "systemd start".to_owned(), of);
        let [old] = args;
        let args = [old, ("start", Arg::Text(&start))];
        let text = catalog.text("snapshot-installed-stopped", &args);
        return Outcome::out(exit::OK, line(text));
    }
    let Err(said) = swap.service("start") else {
        return Outcome::out(exit::OK, line(catalog.text("snapshot-installed", &args)));
    };
    let failed = format!("{}.failed-snapshot-{}", swap.state, host.now_unix());
    let cleared = swap.service("stop").is_ok() && swap.moved(&swap.state, &failed);
    swap.go_back(cleared, "snapshot-rolled-back", &said, &failed)
}

#[cfg(test)]
#[path = "snapshot_fetch_tests.rs"]
mod tests;
