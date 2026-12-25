//! A node on a local port, answering what the test says and counting what it was asked.
#![allow(
    clippy::unwrap_used,
    unreachable_pub,
    dead_code,
    reason = "test helpers outside #[test] functions, and not every test file uses them all"
)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use radixd_index_store::Store;
use radixd_indexer::Pipeline;
use radixd_sync::Source;

/// A running node: its URL and how many requests it has answered.
pub struct Node {
    pub url: String,
    asked: Arc<AtomicUsize>,
}

impl Node {
    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// Answers every request with what `answer` makes of its body: the status and the body.
    pub fn answering(answer: impl Fn(&[u8]) -> (&'static str, String) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut request = vec![0; length];
                reader.read_exact(&mut request).unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                let (status, body) = answer(&request);
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                // A follower that ended does not read its last answer.
                let _ = stream.write_all((head + &body).as_bytes());
            }
        });
        Self { url, asked }
    }

    /// Answers every request with `status` and `body`.
    pub fn always(status: &'static str, body: &'static str) -> Self {
        Self::answering(move |_| (status, body.to_owned()))
    }

    /// A mainnet node whose ledger ends with `genesis`, the page of versions 1 to 9.
    pub fn with_genesis(genesis: String) -> Self {
        Self::answering(move |request| {
            let asked: serde_json::Value = serde_json::from_slice(request).unwrap();
            let body = if asked["from_state_version"] == 1 {
                genesis.clone()
            } else {
                r#"{"from_state_version":10,"max_ledger_state_version":9,"transactions":[]}"#
                    .to_owned()
            };
            ("200 OK", body)
        })
    }
}

/// Mainnet's genesis page, versions 1 to 9.
pub fn genesis() -> String {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    String::from_utf8(body).unwrap()
}

/// Reading `core_api` as mainnet, one attempt per page.
pub fn source(core_api: &str) -> Source {
    Source {
        core_api: core_api.to_owned(),
        network: "mainnet".into(),
        limit: 1000,
        max_page_bytes: 1 << 25,
        ahead: 2,
        system_api: None,
        attempts: 1,
    }
}

/// An empty index and a pipeline at its start; the folder lives as long as the test keeps it.
pub fn empty_index() -> (tempfile::TempDir, Arc<Store>, Pipeline) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let pipeline = Pipeline::resume(Arc::clone(&store), 16).unwrap();
    (dir, store, pipeline)
}
