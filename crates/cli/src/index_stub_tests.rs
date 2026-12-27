//! The seed's child in the tests: this test binary run again, as the real seed or a stand-in.

use super::*;

/// The name of [`seed_child_stub`] as the test harness knows it.
const STUB: &str = "index_service::tests::stub::seed_child_stub";
/// What [`seed_child_stub`] does in the child: the real seed, or a stand-in.
const STUB_MODE: &str = "RADIXD_SEED_STUB";

/// This test binary run as the seed's child, doing `mode` (empty: the real seed).
pub(super) fn stub_seeder(mode: &str) -> Seeder {
    // Run as `<program> <args> <dir> <node db> <secondary> <pid>`: the harness takes the four
    // after `--` as name filters too, which match no test.
    Seeder {
        program: std::env::current_exe().unwrap().into_os_string(),
        args: ["--exact", STUB, "--nocapture", "--test-threads=1", "--"]
            .iter()
            .map(Into::into)
            .collect(),
    }
    .with_mode(mode)
}

impl Seeder {
    /// Passes `mode` through the environment of `env` (a program that sets it and runs this).
    fn with_mode(mut self, mode: &str) -> Self {
        let program = std::mem::replace(&mut self.program, "env".into());
        let mut args = vec![format!("{STUB_MODE}={mode}").into(), program];
        args.append(&mut self.args);
        self.args = args;
        self
    }
}

/// The process, started by this one, that fills an index under `root`, if one runs.
fn seeding_child(root: &str) -> Option<String> {
    // A thread, or a child, that ends meanwhile has nothing left to read.
    let read = |path: String| std::fs::read(path).unwrap_or_default();
    (std::fs::read_dir("/proc/self/task").unwrap().flatten())
        .map(|thread| read(format!("{}/children", thread.path().display())))
        .flat_map(|pids| {
            let pids = String::from_utf8(pids).unwrap();
            pids.split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .find(|pid| String::from_utf8_lossy(&read(format!("/proc/{pid}/cmdline"))).contains(root))
}

/// Waits until a child that fills the index under `root` has just ended, so that a stop finds the
/// index in its pause: one killed while it leaves cuts the coverage profile it is writing, and
/// the whole report fails.
pub(super) fn after_a_try(root: &Path) {
    let until = Instant::now() + Duration::from_secs(20);
    let pause = || {
        assert!(Instant::now() < until, "waited for a try to end");
        std::thread::sleep(Duration::from_millis(1));
    };
    let child = loop {
        match seeding_child(root.to_str().unwrap()) {
            Some(child) => break child,
            None => pause(),
        }
    };
    // Ended: gone, or a zombie its parent has not looked at yet.
    let runs = |stat: String| !stat.contains(") Z ");
    while std::fs::read_to_string(format!("/proc/{child}/stat")).is_ok_and(runs) {
        pause();
    }
}

/// The batch that ends a seed taken at `version`.
pub(super) fn seeded_at(version: u64) -> radixd_index_store::Batch {
    use radixd_index_store::{SEEDED_AT, Table, u64_value};
    let mut batch = radixd_index_store::Batch::new(version, version);
    batch.put(Table::Checkpoint, SEEDED_AT.to_vec(), u64_value(version));
    batch
}

/// Not a test of its own: the body of the seed's child when this binary is started as one.
#[test]
fn seed_child_stub() {
    let Ok(mode) = std::env::var(STUB_MODE) else {
        return;
    };
    let words: Vec<std::ffi::OsString> = std::env::args_os()
        .skip_while(|a| a != "--")
        .skip(1)
        .collect();
    let result = match mode.as_str() {
        "" => seed::seed_here(&words),
        // A seed that gets in: a cursor at version 7.
        "seeds" => {
            seed::say_begun();
            let store = Store::open(Path::new(&words[0]), true).unwrap();
            store.commit(&radixd_index_store::Batch::new(7, 7)).unwrap();
            Ok(())
        }
        // As the real one ends: at version 7, with where it was seeded written down.
        "at-seven" => {
            seed::say_begun();
            let store = Store::open(Path::new(&words[0]), true).unwrap();
            store.commit(&seeded_at(7)).unwrap();
            Ok(())
        }
        // A node's database that is not there yet, and a seed that gets in once it is.
        "late" => {
            if Path::new(&words[1]).join("CURRENT").exists() {
                let store = Store::open(Path::new(&words[0]), true).unwrap();
                store.commit(&radixd_index_store::Batch::new(7, 7)).unwrap();
                Ok(())
            } else {
                Err(seed::NotSeeded::TooSoon)
            }
        }
        // A seed that fails halfway the first time, and gets in the second.
        "halfway" => {
            seed::say_begun();
            let store = Store::open(Path::new(&words[0]), true).unwrap();
            let mark = Path::new(&words[1]).join("tried");
            if mark.exists() {
                store.commit(&radixd_index_store::Batch::new(7, 7)).unwrap();
                Ok(())
            } else {
                std::fs::write(mark, "").unwrap();
                let row = (radixd_index_store::Table::NfOrder, vec![1; 40], vec![1]);
                store.seed(&[row]).unwrap();
                Err("disk full".to_owned().into())
            }
        }
        // A seed that says it is done and left nothing.
        "nothing" => Ok(()),
        // A seed the system kills, as it does when memory runs out.
        "killed" => {
            let me = rustix::process::getpid();
            rustix::process::kill_process(me, rustix::process::Signal::KILL).unwrap();
            Ok(())
        }
        // A seed that takes far longer than any test.
        "hangs" => {
            seed::say_begun();
            let _store = Store::open(Path::new(&words[0]), true).unwrap();
            std::thread::sleep(Duration::from_secs(120));
            Ok(())
        }
        // A parent that is not the one named.
        "orphan" => {
            let mut words = words;
            words[3] = "1".into();
            seed::seed_here(&words)
        }
        // A seed that leaves something that is not an index where the index was.
        "breaks" => {
            seed::say_begun();
            std::fs::remove_dir_all(&words[0]).unwrap();
            std::fs::write(&words[0], "not an index").unwrap();
            Ok(())
        }
        // A seed that fails without a word.
        "silent" => std::process::exit(3),
        other => Err(format!("unknown mode {other}").into()),
    };
    std::process::exit(seed::exit_code(result).into());
}
