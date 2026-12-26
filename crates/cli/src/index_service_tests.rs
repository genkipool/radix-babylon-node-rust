use radixd_index_store::Rows;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use super::*;

pub(super) fn settings(dir: &str, api_bind: &str, node: &str) -> Settings {
    Settings {
        network: Network::Stokenet,
        dir: dir.to_owned(),
        api_bind: api_bind.to_owned(),
        api_hosts: Vec::new(),
        api_read_threads: 1,
        public: None,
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
pub(super) fn events_until(index: &IndexService, enough: impl Fn(&[Event]) -> bool) -> Vec<Event> {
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
    node_answering("200 OK", "{}")
}

/// A node that answers every request with `status` and `body`.
pub(super) fn node_answering(status: &str, body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0_u8; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(answer.as_bytes());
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

/// Starts over the index at `dir`, which holds an `NfOrder` row: it says `why`, and nothing stays.
fn assert_emptied(dir: &Path, why: Event) {
    let mut s = settings(dir.to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.start = IndexStart::Seed;
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert_eq!(events, [why, Event::NoNodeDb]);
    let store = index.store.get().unwrap();
    let table = radixd_index_store::Table::NfOrder;
    assert_eq!(store.scan_prefix(table, b"").unwrap(), []);
    assert_eq!(index.indexed_version(), None);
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
    assert_emptied(dir.path(), Event::ClearedLeftovers);
}

/// An index another `radixd` wrote (no format, as those before it was kept) is not followed on:
/// its tables that are new here would lack all that came before.
#[test]
fn an_index_of_another_format_is_deleted_and_filled_again() {
    let dir = tempfile::tempdir().unwrap();
    let table = radixd_index_store::Table::NfOrder;
    {
        let store = Store::open(dir.path(), true).unwrap();
        store.seed(&[(table, vec![1; 40], vec![1])]).unwrap();
        store.commit(&radixd_index_store::Batch::new(1, 1)).unwrap();
        drop(store);
        let options = rocksdb::Options::default();
        let names = rocksdb::DB::list_cf(&options, dir.path()).unwrap();
        let db = rocksdb::DB::open_cf(&options, dir.path(), names).unwrap();
        db.delete_cf(db.cf_handle("meta").unwrap(), b"format")
            .unwrap();
    }
    assert_emptied(dir.path(), Event::ClearedOtherFormat);
}

/// A node that takes each connection and never answers.
fn silent_node() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
        }
    });
    url
}

#[test]
fn a_follower_stuck_on_a_silent_node_holds_the_stop_for_no_more_than_the_wait() {
    let dir = tempfile::tempdir().unwrap();
    let index = start(&settings(
        dir.path().to_str().unwrap(),
        "127.0.0.1:0",
        &silent_node(),
    ))
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let asked = Instant::now();
    drop(index);
    let took = asked.elapsed();
    assert!(
        took >= STOP_WAIT && took < STOP_WAIT + Duration::from_secs(1),
        "{took:?}"
    );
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
    // The follower tries again after `RETRY`, meets the same refusal and does not tell it again.
    std::thread::sleep(RETRY + Duration::from_secs(1));
    assert_eq!(index.take_events(), []);
}

#[path = "index_seed_tests.rs"]
mod seed_tests;

/// The status line of a raw request to the API naming `host` (none: no `Host` header).
fn status_for_host(index: &IndexService, host: Option<&str>) -> String {
    let mut stream = std::net::TcpStream::connect(index.api_addr()).unwrap();
    let host = host.map_or_else(String::new, |h| format!("Host: {h}\r\n"));
    write!(
        stream,
        "POST /status/network-configuration HTTP/1.1\r\n{host}Content-Type: application/json\r\n\
         Content-Length: 2\r\nConnection: close\r\n\r\n{{}}"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer.lines().next().unwrap_or_default().to_owned()
}

/// Against DNS rebinding: a request naming another host is refused before any route, while
/// the index is open or not; this machine's names and the operator's are answered.
#[test]
fn a_request_naming_another_host_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path().to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.api_hosts = vec!["radix.lan".into()];
    let index = start(&s).unwrap();
    for host in ["attacker.example", "attacker.example:80", "192.0.2.10"] {
        let line = status_for_host(&index, Some(host));
        assert!(line.contains(" 403 "), "{host}: {line}");
    }
    for host in [
        Some("localhost"),
        Some("127.0.0.1:1"),
        Some("radix.lan"),
        None,
    ] {
        let line = status_for_host(&index, host);
        assert!(line.contains(" 200 "), "{host:?}: {line}");
    }
}

#[test]
fn each_network_reads_with_its_own_definition() {
    for (network, id) in [
        (Network::Mainnet, 1),
        (Network::Stokenet, 2),
        (Network::Localnet, 240),
    ] {
        let (found, name) = definition(network);
        assert_eq!((found.id, name), (id, network.name()));
    }
}

#[path = "index_public_tests.rs"]
mod public_tests;
