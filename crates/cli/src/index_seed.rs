//! Seeding an empty index from the node's own database, before following starts.
//!
//! The seed runs in a child process (`radixd index-seed`, the same binary): its peak (2.2 GiB
//! on mainnet) and the heap glibc keeps after it (1.24 GiB measured with the seed in the
//! following process, `registro-mediciones.md`, "Memoria retenida tras sembrar") go back to
//! the system when the child exits, so the process that follows and serves stays at its
//! steady size. The child holds the index's lock while it seeds; this process opens the index
//! only after the child is gone.

use std::ffi::OsString;
use std::io::Read as _;
use std::process::{Child, Command, ExitCode, Stdio};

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

/// Seeds the empty index at `dir` in a child process, waiting for it; the seconds it took, if
/// following may start. One that goes on is told every `tell_every`. On `stop` the child is killed: its rows stay without a cursor, and the
/// next start deletes them before seeding again.
pub(crate) fn fill(
    (dir, tell_every): (&str, Duration),
    seed: &Seed,
    seeder: &Seeder,
    stop: &AtomicBool,
    events: &Mutex<Vec<Event>>,
) -> Option<u64> {
    let say = |e: Event| {
        events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(e);
    };
    say(Event::Seeding {
        node_db: seed.node_db.clone(),
    });
    let started = Instant::now();
    let mut next = tell_every;
    let result = run_child(dir, seed, seeder, stop, &mut || {
        let gone = started.elapsed();
        if gone >= next {
            next = gone + tell_every;
            say(still(gone, Path::new(dir)));
        }
    });
    // The secondary's scratch files are of no use once the seed is over, whichever way.
    let _ = std::fs::remove_dir_all(&seed.secondary);
    match result {
        Ok(()) => Some(started.elapsed().as_secs()),
        Err(None) => None,
        Err(Some(reason)) => {
            say(Event::SeedError {
                node_db: seed.node_db.clone(),
                reason,
            });
            None
        }
    }
}

/// Runs the child to its end; `Err(None)` when stopped, `Err(Some(reason))` when it failed.
fn run_child(
    dir: &str,
    seed: &Seed,
    seeder: &Seeder,
    stop: &AtomicBool,
    look: &mut dyn FnMut(),
) -> Result<(), Option<String>> {
    let mut child = Command::new(&seeder.program)
        .args(&seeder.args)
        .args([dir, &seed.node_db, &seed.secondary])
        .arg(rustix::process::getpid().as_raw_nonzero().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Some(e.to_string()))?;
    let said = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = pipe.read_to_end(&mut text);
            text
        })
    });
    let status = wait(&mut child, stop, look);
    let said = said
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    match status {
        None => Err(None),
        Some(Ok(status)) if status.success() => Ok(()),
        Some(Ok(status)) => {
            let text = String::from_utf8_lossy(&said);
            let text = text.trim();
            let tail = text
                .char_indices()
                .find(|(i, _)| text.len() - i <= REASON_BYTES)
                .map_or("", |(i, _)| &text[i..]);
            Err(Some(if tail.is_empty() {
                status.to_string()
            } else {
                tail.to_owned()
            }))
        }
        Some(Err(e)) => Err(Some(e.to_string())),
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
) -> Option<std::io::Result<std::process::ExitStatus>> {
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
    match seed_here(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}

pub(super) fn seed_here(args: &[OsString]) -> Result<(), String> {
    let [dir, node_db, secondary, parent] = args else {
        return Err(format!("expected 4 arguments, got {}", args.len()));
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
        return Err(format!("ParentGone({parent})"));
    }
    let store = Store::open(Path::new(dir), false).map_err(|e| format!("{e:?}"))?;
    let view = radixd_state_seed::node_db::NodeDb::open_secondary(
        Path::new(node_db),
        Path::new(secondary),
    )
    .map_err(|e| e.to_string())?;
    radixd_state_seed::seed(&view, &store, SEED_EPOCH_SEARCH).map_err(|e| format!("{e:?}"))?;
    Ok(())
}
