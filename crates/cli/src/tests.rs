use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;

use radixd_config::Warning;
use radixd_i18n::Lang;

use super::*;

pub(crate) const FULL: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
pub(crate) const VALIDATOR_WITH_INDEX: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"validator\"\n[index]\nenabled = true\n";

/// A `commands` answer that makes that command fail, even when the others succeed.
pub(crate) const FAILS: &str = "\u{0}fails";

pub(crate) fn catalog(lang: Lang) -> Catalog {
    Catalog::new(lang).unwrap()
}

fn files() -> BTreeMap<&'static str, Result<String, ReadError>> {
    BTreeMap::from([
        ("full.toml", Ok(FULL.to_owned())),
        ("validator.toml", Ok(VALIDATOR_WITH_INDEX.to_owned())),
        ("bad.toml", Ok(FULL.replace("full", "read"))),
        ("locked.toml", Err(ReadError::PermissionDenied)),
        ("binary.toml", Err(ReadError::NotText)),
        ("odd.toml", Err(ReadError::Other)),
    ])
}

pub(crate) struct FakeHost {
    pub(crate) answer: Result<String, AskError>,
    pub(crate) files: std::cell::RefCell<BTreeMap<String, Result<String, ReadError>>>,
    pub(crate) fail_writes: bool,
    /// Files `replace` was asked to write, in order, and the writes that fail (counted from 1).
    pub(crate) written: std::cell::RefCell<Vec<String>>,
    pub(crate) write_fails_at: std::cell::RefCell<BTreeSet<(String, usize)>>,
    /// Bodies `get` answers, by URL.
    pub(crate) http: std::cell::RefCell<BTreeMap<String, String>>,
    /// Permission bits `mode` answers, by path.
    pub(crate) modes: std::cell::RefCell<BTreeMap<String, u32>>,
    /// Free bytes `free_bytes` answers, by path.
    pub(crate) free: std::cell::RefCell<BTreeMap<String, u64>>,
    /// Outputs `command` answers, by program and arguments joined with spaces.
    pub(crate) commands: std::cell::RefCell<BTreeMap<String, String>>,
    /// What `now_unix` answers.
    pub(crate) now: u64,
    /// Every command run, with `<input>` after it when it had one, in order.
    pub(crate) ran: std::cell::RefCell<Vec<String>>,
    /// Commands missing from `commands` succeed with no output instead of failing.
    pub(crate) commands_succeed: bool,
    /// Commands that fail only on one of their runs, counted from 1.
    /// What `open_folder` answers, by user and path; root's alone unless a test says otherwise.
    pub(crate) open: std::cell::RefCell<BTreeMap<String, String>>,
    pub(crate) fails_at: std::cell::RefCell<BTreeSet<(String, usize)>>,
    /// Seconds `pause` was asked to wait, in all.
    pub(crate) paused: std::cell::Cell<u64>,
    /// `random_hex` fails, as when `/dev/urandom` cannot be read.
    pub(crate) no_random: bool,
}

impl FakeHost {
    pub(crate) fn new() -> Self {
        Self {
            files: std::cell::RefCell::new(
                files()
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v))
                    .collect(),
            ),
            fail_writes: false,
            written: std::cell::RefCell::new(Vec::new()),
            write_fails_at: std::cell::RefCell::new(BTreeSet::new()),
            answer: Err(AskError::NotRunning),
            http: std::cell::RefCell::new(BTreeMap::new()),
            modes: std::cell::RefCell::new(crate::install::placed()),
            free: std::cell::RefCell::new(BTreeMap::new()),
            commands: std::cell::RefCell::new(BTreeMap::new()),
            now: 0,
            ran: std::cell::RefCell::new(Vec::new()),
            commands_succeed: false,
            open: std::cell::RefCell::new(BTreeMap::new()),
            fails_at: std::cell::RefCell::new(BTreeSet::new()),
            paused: std::cell::Cell::new(0),
            no_random: false,
        }
    }

    pub(crate) fn of(text: &str) -> Self {
        let f = Self::new();
        f.files.borrow_mut().insert("f".into(), Ok(text.to_owned()));
        f.files
            .borrow_mut()
            .insert("/f".into(), Ok(text.to_owned()));
        f
    }

    pub(crate) fn get(&self, path: &str) -> String {
        self.files.borrow()[path].clone().unwrap()
    }
}

impl Host for FakeHost {
    fn read(&self, path: &str) -> Result<String, ReadError> {
        self.files
            .borrow()
            .get(path)
            .cloned()
            .unwrap_or(Err(ReadError::NotFound))
    }

    fn ask(&self, _socket: &str, request: &str) -> Result<String, AskError> {
        // Status is asked everywhere; actions are listed with the commands, in order.
        if request != r#"{"method":"status"}"# {
            self.ran.borrow_mut().push(format!("ask {request}"));
        }
        self.answer.clone()
    }

    fn get(&self, url: &str) -> Option<String> {
        self.http.borrow().get(url).cloned()
    }

    fn own_program(&self) -> Option<String> {
        Host::get(self, "own-program")
    }

    fn mode(&self, path: &str) -> Option<u32> {
        self.modes.borrow().get(path).copied()
    }

    fn open_folder(&self, user: &str, path: &str) -> Option<String> {
        self.open.borrow().get(&format!("{user} {path}")).cloned()
    }

    fn free_bytes(&self, path: &str) -> Option<u64> {
        self.free.borrow().get(path).copied()
    }

    fn create_new(&self, path: &str, text: &str) -> Result<(), crate::host::CreateError> {
        if self.files.borrow().contains_key(path) {
            return Err(crate::host::CreateError::Exists);
        }
        self.replace(path, "", text)
            .map_err(crate::host::CreateError::Write)
    }

    fn now_unix(&self) -> u64 {
        self.now
    }

    fn command(&self, program: &str, args: &[&str]) -> Option<String> {
        let key = std::iter::once(program)
            .chain(args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ");
        self.ran.borrow_mut().push(key.clone());
        let run = self.ran.borrow().iter().filter(|r| **r == key).count();
        if self.fails_at.borrow().contains(&(key.clone(), run)) {
            return None;
        }
        match self.commands.borrow().get(&key) {
            Some(a) if a == FAILS => None,
            Some(a) => Some(a.clone()),
            None if !self.commands_succeed => None,
            None => Some(String::new()),
        }
    }

    fn interactive(&self, program: &str, args: &[&str]) -> bool {
        self.command(program, args).is_some()
    }

    fn command_input(&self, program: &str, args: &[&str], input: &str) -> Option<String> {
        let out = self.command(program, args);
        if let Some(last) = self.ran.borrow_mut().last_mut() {
            let _ = std::fmt::Write::write_fmt(last, format_args!(" <{input}>"));
        }
        out
    }

    fn random_hex(&self, bytes: usize) -> Option<String> {
        (bytes > 0 && !self.no_random).then(|| "ab".repeat(bytes))
    }

    fn pause(&self, seconds: u64) {
        self.paused.set(self.paused.get() + seconds);
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        let files = self.files.borrow();
        let names = files.keys().filter_map(|k| k.strip_prefix(&prefix));
        // Already sorted: the files are a BTreeMap.
        names
            .filter(|n| !n.contains('/'))
            .map(str::to_owned)
            .collect()
    }

    fn replace(&self, path: &str, was: &str, text: &str) -> Result<(), WriteError> {
        self.written.borrow_mut().push(path.to_owned());
        let run = self.written.borrow().iter().filter(|w| *w == path).count();
        if self.fail_writes
            || self
                .write_fails_at
                .borrow()
                .contains(&(path.to_owned(), run))
        {
            return Err(WriteError::PermissionDenied);
        }
        if let Some(Ok(now)) = self.files.borrow().get(path)
            && now != was
        {
            return Err(WriteError::Changed);
        }
        self.files
            .borrow_mut()
            .insert(path.to_owned(), Ok(text.to_owned()));
        Ok(())
    }
}

pub(crate) fn invoke(lang: Lang, argv: &[&str], env: &[(&str, &str)]) -> Outcome {
    run(
        argv.iter().map(OsString::from).collect(),
        env.iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect(),
        &catalog(lang),
        &FakeHost::new(),
    )
}

#[test]
fn version_and_help() {
    let out = invoke(Lang::En, &["/usr/bin/radixd", "--version"], &[]);
    assert_eq!(out.code, exit::OK);
    assert_eq!(
        out.stdout,
        format!("radixd {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = invoke(Lang::En, &["radix-cli"], &[]);
    assert!(help.stdout.starts_with("Usage: radix-cli"));
}

#[test]
fn unknown_command_is_bad_usage() {
    let out = invoke(Lang::En, &["radixd", "frobnicate", "x"], &[]);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("frobnicate"));
    assert_eq!(out.stdout, "");
}

#[test]
fn non_utf8_arguments_and_our_variables_are_refused_others_ignored() {
    let c = catalog(Lang::En);
    let reader = FakeHost::of(FULL);
    let bad = OsString::from_vec(vec![0xff]);
    let out = run(vec!["radixd".into(), bad.clone()], vec![], &c, &reader);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("not valid text"));

    let argv: Vec<OsString> = ["radixd", "config", "check", "f"]
        .map(OsString::from)
        .to_vec();
    let foreign = vec![
        (OsString::from("FOO"), bad.clone()),
        (bad.clone(), bad.clone()),
    ];
    assert_eq!(run(argv.clone(), foreign, &c, &reader).code, exit::OK);

    let ours = vec![(OsString::from("RADIXD_NETWORK"), bad)];
    let out = run(argv, ours.clone(), &c, &reader);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("RADIXD_NETWORK"));
    // A command that does not read the configuration is not stopped by it.
    let version = run(vec!["radixd".into(), "--version".into()], ours, &c, &reader);
    assert_eq!(version.code, exit::OK);
}

#[test]
fn every_warning_has_a_message_in_every_language() {
    for lang in Lang::ALL {
        let c = catalog(lang);
        for w in Warning::ALL {
            assert!(c.has(&format!("warning-{}", w.code())), "{lang:?} {w:?}");
        }
    }
}

#[test]
fn program_name_strips_the_directory() {
    let name = |s: &str| program_name(Some(&OsString::from(s)));
    assert_eq!(name("/usr/bin/radix-cli"), "radix-cli");
    assert_eq!(name("radixd"), "radixd");
    assert_eq!(name("/usr/bin/"), "radixd");
    assert_eq!(program_name(None), "radixd");
}

pub(crate) fn argv(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn each_short_form_reaches_its_command() {
    let missing = "Could not read /etc/radixd/radixd.toml";
    let snapshot_usage = "Usage: ledger snapshot create";
    for (argv, code, starts) in [
        // Without a file, the commands that read the configuration read the default one.
        (&["r", "doctor"][..], exit::CRITICAL, missing),
        (&["r", "key", "info"], exit::CRITICAL, missing),
        (&["r", "update", "check"], exit::CRITICAL, missing),
        (&["r", "api"], exit::CRITICAL, missing),
        (
            &["r", "api", "set", "core", "127.0.0.1:3333"],
            exit::CRITICAL,
            missing,
        ),
        (
            &["r", "systemd", "start"],
            exit::CRITICAL,
            "This step failed: systemctl daemon-reload",
        ),
        (
            &["r", "systemd", "stop", "--type=full"],
            exit::CRITICAL,
            "This machine has no full node",
        ),
        (
            &["r", "systemd", "stop", "full"],
            exit::USAGE,
            "Usage: r <command>",
        ),
        (&["r", "init"], exit::USAGE, "Usage: r <command>"),
        // An import argument that is not `--unit=`, and a second path or `--json` twice.
        (
            &["r", "import", "full"],
            exit::USAGE,
            "Unknown command: import",
        ),
        (
            &["r", "status", "a", "b"],
            exit::USAGE,
            "Unknown command: status",
        ),
        (
            &["r", "doctor", "--json", "--json"],
            exit::USAGE,
            "Unknown command: doctor",
        ),
        (
            &["r", "update", "apply"],
            exit::USAGE,
            "Usage: update check [file] | update apply",
        ),
        (
            &["r", "ledger", "snapshot", "create"],
            exit::USAGE,
            snapshot_usage,
        ),
        (
            &["r", "ledger", "snapshot", "fetch"],
            exit::USAGE,
            snapshot_usage,
        ),
        (
            &["r", "ledger", "snapshot", "verify", "/m.json"],
            exit::CRITICAL,
            "Could not read /m.json",
        ),
    ] {
        let out = invoke(Lang::En, argv, &[]);
        assert_eq!(
            (out.code, out.stdout.as_str()),
            (code, ""),
            "{argv:?}: {}",
            out.stderr
        );
        assert!(out.stderr.starts_with(starts), "{argv:?}: {}", out.stderr);
    }
}

#[test]
fn json_and_path_takes_each_at_most_once_in_either_order() {
    assert_eq!(json_and_path(&[]), Some((false, None)));
    assert_eq!(json_and_path(&["--json"]), Some((true, None)));
    assert_eq!(json_and_path(&["p"]), Some((false, Some("p"))));
    assert_eq!(json_and_path(&["--json", "p"]), Some((true, Some("p"))));
    assert_eq!(json_and_path(&["p", "--json"]), Some((true, Some("p"))));
    assert_eq!(json_and_path(&["--json", "--json"]), None);
    assert_eq!(json_and_path(&["p", "q"]), None);
    assert_eq!(json_and_path(&["--json", "p", "q"]), None);
}
