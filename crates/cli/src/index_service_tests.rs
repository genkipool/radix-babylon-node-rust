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

#[path = "index_stub_tests.rs"]
mod stub;
use stub::{after_a_try, seeded_at, stub_seeder};

/// How long a test waits for what must happen: far more than it takes, also on a busy computer.
const PATIENCE: Duration = Duration::from_secs(60);

/// The events until `enough` says so, or until [`PATIENCE`] ends.
pub(super) fn events_until(index: &IndexService, enough: impl Fn(&[Event]) -> bool) -> Vec<Event> {
    let until = Instant::now() + PATIENCE;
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
    answer_all(listener, status, body);
    url
}

/// Answers whoever asks at `listener` with `status` and `body`, from now on.
fn answer_all(listener: TcpListener, status: &str, body: &str) {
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
            // Closed with a part of the request unread, the system would drop the answer.
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
        }
    });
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
    let until = Instant::now() + PATIENCE;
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
fn a_seed_that_fails_is_tried_again_and_leaves_no_scratch_files() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("index");
    let node = root.path().join("node-with-a-broken-database");
    std::fs::create_dir(&node).unwrap();
    std::fs::write(node.join("CURRENT"), "no manifest\n").unwrap();
    // Left by an earlier seed that was cut short.
    std::fs::create_dir(root.path().join("index-seed")).unwrap();
    std::fs::write(root.path().join("index-seed/LOG"), "old").unwrap();
    let mut s = settings(dir.to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.start = IndexStart::Seed;
    s.node_db = Some(node.to_str().unwrap().to_owned());
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    let node = node.to_str().unwrap();
    // Never told as being filled: it did not get that far.
    let failed = |e: &Event| matches!(e, Event::SeedError { node_db, .. } if node_db == node);
    assert!(events.len() >= 2 && events.iter().all(failed), "{events:?}");
    assert_eq!(index.indexed_version(), None);
    drop(index);
    assert!(!root.path().join("index-seed").exists());
}

/// Starts over the index at `dir`, which holds an `NfOrder` row: it says `why`, and nothing stays.
fn assert_emptied(dir: &Path, why: Event) {
    let mut s = settings(dir.to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.start = IndexStart::Seed;
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert_eq!(events, [why, Event::NoNodeDb]);
    let store = index.store().unwrap();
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
    // A start whose address is taken leaves it as it was, for the next one to tell.
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = busy.local_addr().unwrap().to_string();
    let taken = start(&settings(
        dir.path().to_str().unwrap(),
        &addr,
        &broken_node(),
    ));
    assert!(matches!(taken, Err(StartError::Listen(_))));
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

#[path = "index_refill_tests.rs"]
mod refill_tests;

#[path = "index_fed_tests.rs"]
mod fed_tests;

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
