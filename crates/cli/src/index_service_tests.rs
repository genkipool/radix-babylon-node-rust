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
    }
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
