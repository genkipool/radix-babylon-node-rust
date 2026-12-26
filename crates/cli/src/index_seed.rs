//! Seeding an empty index from the node's own database, before following starts.
//!
//! The seed runs in a child process (`radixd index-seed`, the same binary): its peak (2.2 GiB
//! on mainnet) and the heap glibc keeps after it (1.24 GiB measured with the seed in the
//! following process, `registro-mediciones.md`, "Memoria retenida tras sembrar") go back to
//! the system when the child exits, so the process that follows and serves stays at its
//! steady size. The child holds the index's lock while it seeds; this process opens the index
//! only after the child is gone.

use std::ffi::OsString;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};

use super::*;

/// The subcommand `radixd` runs itself with to seed (not in the help: only `radixd run` uses it).
pub(crate) const SEED_COMMAND: &str = "index-seed";
/// How often a waiting parent looks at the child and at the stop flag.
const LOOK: Duration = Duration::from_millis(100);
/// How often a seed that goes on is told, with what it has written: on mainnet it takes over an
/// hour, and silence reads as a hang.
pub(super) const STILL: Duration = Duration::from_secs(600);
/// The most of the child's error output kept for the operator.
const REASON_BYTES: usize = 4096;
/// The child's exit code when the node has nothing to seed from yet (`EX_TEMPFAIL`).
const TOO_SOON: u8 = 75;
/// How the line ends that the child writes once it does start to fill the index.
const BEGUN: &str = "radixd index-seed: filling";

/// Where an empty index is seeded from, and the scratch directory of the node's secondary view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seed {
    pub(crate) node_db: String,
    pub(crate) secondary: String,
}

/// The program that seeds, and the words before its own arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seeder {
    pub(crate) program: OsString,
    pub(crate) args: Vec<OsString>,
}

impl Seeder {
    /// This very binary, even if its file was replaced since it started (an upgrade): the
    /// seed then runs the same code as the process that follows.
    pub(crate) fn this_binary() -> Self {
        Self {
            program: "/proc/self/exe".into(),
            args: vec![SEED_COMMAND.into()],
        }
    }
}

/// How a try to seed ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Filled {
    /// The seed is in, after this many seconds.
    Done(u64),
    /// The node has nothing to seed from yet: no database, or no epoch in it.
    TooSoon,
    Failed(Reason),
    /// The stop was asked: the child was killed.
    Stopped,
}

/// Why a seed failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reason {
    /// In the child's own words, or the system's.
    Said(String),
    /// All that is known is how the child ended.
    Ended(ExitStatus),
}

/// Seeds the empty index at `dir` in a child process, waiting for it. That it began is told once
/// it does, and that it goes on, every `tell_every`. On `stop` the child is killed: its rows stay
/// without a cursor, to be deleted before the next seed.
pub(crate) fn fill(
    (dir, tell_every): (&str, Duration),
    seed: &Seed,
    seeder: &Seeder,
    stop: &AtomicBool,
    events: &Mutex<Vec<Event>>,
) -> Filled {
    let started = Instant::now();
    let mut next = tell_every;
    let mut told = false;
    let filled = run_child(dir, seed, seeder, stop, &mut |begun| {
        if begun && !std::mem::replace(&mut told, true) {
            let node_db = seed.node_db.clone();
            say(events, Event::Seeding { node_db });
        }
        let gone = started.elapsed();
        if gone >= next {
            next = gone + tell_every;
            say(events, still(gone, Path::new(dir)));
        }
    });
    // The secondary's scratch files are of no use once the seed is over, whichever way.
    let _ = std::fs::remove_dir_all(&seed.secondary);
    filled
}

/// Runs the child to its end; `look` is told now and then whether it has begun to fill.
fn run_child(
    dir: &str,
    seed: &Seed,
    seeder: &Seeder,
    stop: &AtomicBool,
    look: &mut dyn FnMut(bool),
) -> Filled {
    let started = Instant::now();
    let child = Command::new(&seeder.program)
        .args(&seeder.args)
        .args([dir, &seed.node_db, &seed.secondary])
        .arg(rustix::process::getpid().as_raw_nonzero().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return Filled::Failed(Reason::Said(e.to_string())),
    };
    let begun = Arc::new(AtomicBool::new(false));
    let lines = child.stdout.take().map(|pipe| {
        let begun = Arc::clone(&begun);
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                begun.fetch_or(line.ends_with(BEGUN), Ordering::Relaxed);
            }
        })
    });
    let said = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = pipe.read_to_end(&mut text);
            text
        })
    });
    let status = wait(&mut child, stop, &mut || {
        look(begun.load(Ordering::Relaxed));
    });
    let said = said
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    let _ = lines.map(std::thread::JoinHandle::join);
    let status = match status {
        None => return Filled::Stopped,
        Some(Ok(status)) => status,
        Some(Err(e)) => return Filled::Failed(Reason::Said(e.to_string())),
    };
    // One that ended between two looks.
    look(begun.load(Ordering::Relaxed));
    if status.success() {
        Filled::Done(started.elapsed().as_secs())
    } else if status.code() == Some(TOO_SOON.into()) {
        Filled::TooSoon
    } else {
        Filled::Failed(why(status, &said))
    }
}

/// Why a child that ended with `status` failed: the last it `said`, if anything.
fn why(status: ExitStatus, said: &[u8]) -> Reason {
    let text = String::from_utf8_lossy(said);
    let text = text.trim();
    let tail = text
        .char_indices()
        .find(|(i, _)| text.len() - i <= REASON_BYTES)
        .map_or("", |(i, _)| &text[i..]);
    if tail.is_empty() {
        Reason::Ended(status)
    } else {
        Reason::Said(tail.to_owned())
    }
}

/// What is said of a seed that has run for `gone`: how long, and how much is in `dir`.
pub(super) fn still(gone: Duration, dir: &Path) -> Event {
    // Files come and go while the database writes: one that is gone counts nothing.
    let bytes: u64 = std::fs::read_dir(dir).map_or(0, |files| {
        (files.flatten())
            .filter_map(|f| f.metadata().ok())
            .filter(std::fs::Metadata::is_file)
            .map(|m| m.len())
            .sum()
    });
    Event::StillSeeding {
        minutes: gone.as_secs() / 60,
        mib: bytes >> 20,
    }
}

/// The child's exit, or `None` once `stop` killed it; calls `look` while it waits.
fn wait(
    child: &mut Child,
    stop: &AtomicBool,
    look: &mut dyn FnMut(),
) -> Option<std::io::Result<ExitStatus>> {
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        match child.try_wait() {
            Ok(Some(status)) => return Some(Ok(status)),
            Ok(None) => {
                look();
                std::thread::sleep(LOOK);
            }
            Err(e) => return Some(Err(e)),
        }
    }
}

/// `radixd index-seed …` when `argv` (the whole command line) asks for it: the seed `radixd
/// run` starts in a child process. `None` for any other command.
pub(crate) fn seed_child(argv: impl IntoIterator<Item = OsString>) -> Option<ExitCode> {
    let argv: Vec<OsString> = argv.into_iter().collect();
    (argv.get(1)? == SEED_COMMAND).then(|| child_main(&argv[2..]))
}

/// `radixd index-seed <index dir> <node db> <secondary dir> <parent pid>`: seeds the empty
/// index from the node's database and exits; on failure says why on standard error, which
/// the parent hands to the operator in their language.
pub(crate) fn child_main(args: &[OsString]) -> ExitCode {
    ExitCode::from(exit_code(seed_here(args)))
}

/// Why the child did not seed.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NotSeeded {
    TooSoon,
    Failed(String),
}

impl From<String> for NotSeeded {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

/// The code the child leaves with, once it has said why it failed.
pub(super) fn exit_code(result: Result<(), NotSeeded>) -> u8 {
    match result {
        Ok(()) => 0,
        Err(NotSeeded::TooSoon) => TOO_SOON,
        Err(NotSeeded::Failed(reason)) => {
            eprintln!("{reason}");
            1
        }
    }
}

/// Tells the parent that the filling begins.
pub(super) fn say_begun() {
    // A parent that is gone hears nothing, and ends this process by itself.
    let _ = writeln!(std::io::stdout(), "{BEGUN}");
}

pub(super) fn seed_here(args: &[OsString]) -> Result<(), NotSeeded> {
    let [dir, node_db, secondary, parent] = args else {
        return Err(format!("expected 4 arguments, got {}", args.len()).into());
    };
    // Dies with `radixd run`, so a parent killed outright (out of memory, SIGKILL) leaves no
    // seed holding the index's lock. The signal follows the parent's thread that started
    // this child, which waits for it.
    rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))
        .map_err(|e| e.to_string())?;
    let parent = parent.to_string_lossy();
    let alive =
        rustix::process::getppid().is_some_and(|p| p.as_raw_nonzero().to_string() == parent);
    if !alive {
        return Err(format!("ParentGone({parent})").into());
    }
    // RocksDB's first file: without it the node has not made its database yet. Any other
    // trouble with it (permissions, a disk) is for the opening below to tell.
    let first = std::fs::metadata(Path::new(node_db).join("CURRENT"));
    if first.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Err(NotSeeded::TooSoon);
    }
    let store = Store::open(Path::new(dir), false).map_err(|e| e.to_string())?;
    let view = radixd_state_seed::node_db::NodeDb::open_secondary(
        Path::new(node_db),
        Path::new(secondary),
    )
    .map_err(|e| e.to_string())?;
    let failed = |e: radixd_state_seed::SeedFailure| e.to_string();
    if !radixd_state_seed::ready(&view, SEED_EPOCH_SEARCH).map_err(failed)? {
        return Err(NotSeeded::TooSoon);
    }
    say_begun();
    radixd_state_seed::seed(&view, &store, SEED_EPOCH_SEARCH).map_err(failed)?;
    Ok(())
}
