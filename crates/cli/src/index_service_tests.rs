use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use super::*;

fn settings(dir: &str, api_bind: &str, node: &str) -> Settings {
    Settings {
        network: Network::Stokenet,
        dir: dir.to_owned(),
        api_bind: api_bind.to_owned(),
        core_api: node.to_owned(),
        system_api: node.to_owned(),
        start: IndexStart::Genesis,
        node_db: None,
        seeder: stub_seeder(""),
    }
}

/// The name of [`seed_child_stub`] as the test harness knows it.
const STUB: &str = "index_service::tests::seed_child_stub";
/// What [`seed_child_stub`] does in the child: the real seed, or a stand-in.
const STUB_MODE: &str = "RADIXD_SEED_STUB";

/// This test binary run as the seed's child, doing `mode` (empty: the real seed).
fn stub_seeder(mode: &str) -> Seeder {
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
            let store = Store::open(Path::new(&words[0]), true).unwrap();
            store.commit(&radixd_index_store::Batch::new(7, 7)).unwrap();
            Ok(())
        }
        // A seed that takes far longer than any test.
        "hangs" => {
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
            std::fs::remove_dir_all(&words[0]).unwrap();
            std::fs::write(&words[0], "not an index").unwrap();
            Ok(())
        }
        // A seed that fails without a word.
        "silent" => std::process::exit(3),
        other => Err(format!("unknown mode {other}")),
    };
    match result {
        Ok(()) => std::process::exit(0),
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(1);
        }
    }
}

/// The events until `enough` says so, or 20 s.
fn events_until(index: &IndexService, enough: impl Fn(&[Event]) -> bool) -> Vec<Event> {
    let until = Instant::now() + Duration::from_secs(20);
    let mut events = Vec::new();
    while !enough(&events) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
        events.extend(index.take_events());
    }
    events
}

/// A node that answers every request with `200 {}`, which no page check accepts.
fn broken_node() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0_u8; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\
                  Connection: close\r\n\r\n{}",
            );
        }
    });
    url
}

#[test]
fn a_busy_api_address_is_refused_before_anything_runs() {
    let dir = tempfile::tempdir().unwrap();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = taken.local_addr().unwrap().to_string();
    let started = start(&settings(
        dir.path().to_str().unwrap(),
        &bind,
        &broken_node(),
    ));
    assert!(matches!(started, Err(StartError::Listen(_))));
}

#[test]
fn an_index_that_cannot_be_opened_is_refused() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let started = start(&settings(
        file.path().to_str().unwrap(),
        "127.0.0.1:0",
        &broken_node(),
    ));
    assert!(matches!(started, Err(StartError::Store(_))));
}

#[test]
fn it_serves_reports_a_refused_page_and_stops_promptly() {
    let dir = tempfile::tempdir().unwrap();
    let index = start(&settings(
        dir.path().to_str().unwrap(),
        "127.0.0.1:0",
        &broken_node(),
    ))
    .unwrap();
    assert_eq!(index.indexed_version(), None);
    // The refused page is reported, not skipped: the index stays where it was.
    let until = Instant::now() + Duration::from_secs(20);
    let mut events = Vec::new();
    while events.is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
        events = index.take_events();
    }
    assert!(
        matches!(events.as_slice(), [Event::SyncError(_), ..]),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
    // The API answers from the same process.
    let url = format!("http://{}/status/network-configuration", index.api_addr());
    let mut answer = ureq::post(&url)
        .header("Content-Type", "application/json")
        .send("{}")
        .unwrap();
    let body = answer.body_mut().read_to_string().unwrap();
    assert!(body.contains("stokenet"), "{body}");
    // Stopping does not wait out the 5 s pause before the next attempt.
    let asked = Instant::now();
    drop(index);
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "{:?}",
        asked.elapsed()
    );
}

#[test]
fn an_empty_index_without_a_node_database_is_neither_seeded_nor_followed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path().to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.start = IndexStart::Seed;
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| !e.is_empty());
    assert_eq!(events, [Event::NoNodeDb]);
    // Not followed from genesis instead: no page is asked for, so no sync error ever comes.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(index.take_events(), []);
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn a_seed_that_fails_leaves_the_index_empty_unfollowed_and_no_scratch_files() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("index");
    let node = root.path().join("node-without-a-database");
    std::fs::create_dir(&node).unwrap();
    // Left by an earlier seed that was cut short.
    std::fs::create_dir(root.path().join("index-seed")).unwrap();
    std::fs::write(root.path().join("index-seed/LOG"), "old").unwrap();
    let mut s = settings(dir.to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.start = IndexStart::Seed;
    s.node_db = Some(node.to_str().unwrap().to_owned());
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    let node_db = node.to_str().unwrap().to_owned();
    assert!(
        matches!(events.as_slice(), [Event::Seeding { node_db: a }, Event::SeedError { node_db: b, .. }] if *a == node_db && *b == node_db),
        "{events:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(index.take_events(), []);
    assert_eq!(index.indexed_version(), None);
    assert!(!root.path().join("index-seed").exists());
}

/// A seed cut short leaves rows without a cursor; the next start deletes them before it
/// seeds again, so a row for state gone since that seed's tip cannot stay.
#[test]
fn rows_left_by_a_seed_cut_short_are_deleted_before_anything_starts() {
    let dir = tempfile::tempdir().unwrap();
    let table = radixd_index_store::Table::NfOrder;
    {
        let store = Store::open(dir.path(), true).unwrap();
        store.seed(&[(table, vec![1; 40], vec![1])]).unwrap();
    }
    let mut s = settings(dir.path().to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.start = IndexStart::Seed;
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert_eq!(events, [Event::ClearedLeftovers, Event::NoNodeDb]);
    let store = index.store.get().unwrap();
    assert_eq!(store.scan_prefix(table, b"").unwrap(), []);
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn an_index_with_a_cursor_is_followed_not_seeded_again() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = Store::open(dir.path(), true).unwrap();
        store.commit(&radixd_index_store::Batch::new(1, 1)).unwrap();
    }
    let mut s = settings(dir.path().to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.start = IndexStart::Seed;
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| !e.is_empty());
    assert!(
        matches!(events.as_slice(), [Event::SyncError(_), ..]),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), Some(1));
}

/// Every event reads in each language with its values in place: no message missing, no
/// variable left unfilled, and a seed's seconds rounded up to whole minutes.
#[test]
fn every_event_is_told_in_each_language() {
    for lang in radixd_i18n::Lang::ALL {
        let catalog = Catalog::new(lang).unwrap();
        let told = |event: Event, ids: &[&str]| {
            let text = describe(event, &catalog);
            assert!(!text.starts_with("run-index-"), "{lang:?}: {text}");
            assert!(
                !text.contains("{$") && !text.contains("{ $"),
                "{lang:?}: {text}"
            );
            for id in ids {
                assert!(text.contains(id), "{lang:?}: {id} not in {text}");
            }
        };
        told(Event::SyncError("refused".into()), &["refused"]);
        told(
            Event::Seeding {
                node_db: "/db/x".into(),
            },
            &["/db/x"],
        );
        told(
            Event::Seeded {
                version: 575_632_398,
                seconds: 61,
            },
            &["575632398", "2 min"],
        );
        told(
            Event::Seeded {
                version: 7,
                seconds: 120,
            },
            &["7", "2 min"],
        );
        told(
            Event::SeedError {
                node_db: "/db/y".into(),
                reason: "locked".into(),
            },
            &["/db/y", "locked"],
        );
        told(Event::NoNodeDb, &["db.location"]);
        told(Event::ClearedLeftovers, &[]);
        told(Event::ClearError("busy".into()), &["busy"]);
        told(Event::ReopenError("gone".into()), &["gone"]);
    }
}

/// Settings that seed the empty index at `root/index` with `seeder`, from a node database
/// directory that exists.
fn seeding(root: &Path, seeder: Seeder) -> Settings {
    let node = root.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let mut s = settings(
        root.join("index").to_str().unwrap(),
        "127.0.0.1:0",
        &broken_node(),
    );
    s.start = IndexStart::Seed;
    s.node_db = Some(node.to_str().unwrap().to_owned());
    s.seeder = seeder;
    s
}

fn post(index: &IndexService, route: &str) -> (u16, String) {
    let url = format!("http://{}{route}", index.api_addr());
    let answer = ureq::post(&url)
        .config()
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .send("{}")
        .unwrap();
    let status = answer.status().as_u16();
    (status, answer.into_body().read_to_string().unwrap())
}

#[test]
fn a_seed_in_its_own_process_is_followed_from_where_it_ended() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("seeds"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 3);
    assert!(
        matches!(
            events.as_slice(),
            [
                Event::Seeding { .. },
                Event::Seeded { version: 7, .. },
                Event::SyncError(_),
                ..
            ]
        ),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), Some(7));
    assert!(!root.path().join("index-seed").exists());
    // Served from the index now, not the waiting answer.
    let (status, body) = post(&index, "/status/network-configuration");
    assert_eq!(status, 200, "{body}");
}

#[test]
fn while_the_child_seeds_the_api_waits_and_a_stop_ends_the_child() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("hangs"))).unwrap();
    let events = events_until(&index, |e| !e.is_empty());
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }]),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
    let (status, body) = post(&index, "/status/network-configuration");
    assert_eq!(status, 503, "{body}");
    assert!(body.contains("NotSyncedUpError"), "{body}");
    let asked = Instant::now();
    drop(index);
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "{:?}",
        asked.elapsed()
    );
    // The child is gone: nothing holds the index's lock any more.
    Store::open(&root.path().join("index"), false).unwrap();
}

#[test]
fn a_child_whose_parent_is_not_the_one_named_does_not_seed() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("orphan"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }, Event::SeedError { reason, .. }] if reason.ends_with("is gone")),
        "{events:?}"
    );
}

#[test]
fn a_child_that_fails_without_a_word_is_reported_by_its_exit_status() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("silent"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }, Event::SeedError { reason, .. }] if reason.contains('3')),
        "{events:?}"
    );
}

#[test]
fn a_seeder_that_does_not_start_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let missing = Seeder {
        program: root.path().join("no-such-program").into_os_string(),
        args: Vec::new(),
    };
    let index = start(&seeding(root.path(), missing)).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(
            events.as_slice(),
            [Event::Seeding { .. }, Event::SeedError { .. }]
        ),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn an_index_that_does_not_open_after_the_seed_is_reported_not_followed() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("breaks"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(
            events.as_slice(),
            [Event::Seeding { .. }, Event::ReopenError(_)]
        ),
        "{events:?}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(index.take_events(), []);
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn the_seed_command_wants_its_four_words() {
    assert_eq!(
        seed::seed_here(&[]),
        Err("expected 4 arguments, got 0".to_owned())
    );
}
