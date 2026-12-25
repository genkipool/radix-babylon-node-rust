//! SIGKILL the writer at any moment: after reopening, the tables hold exactly the batches up to
//! the cursor (each one whole) and nothing of any later batch.

use std::process::Command;
use std::time::Duration;

use radixd_index_store::{Batch, Rows, Store, Table};

const KEYS_PER_BATCH: u64 = 200;

fn key(batch: u64, n: u64) -> Vec<u8> {
    [batch.to_be_bytes(), n.to_be_bytes()].concat()
}

/// The child: writes batch after batch until killed. Does nothing in a normal test run.
#[test]
fn writer_child() {
    let Ok(dir) = std::env::var("RADIXD_KILL_DIR") else {
        return;
    };
    let store = Store::open(std::path::Path::new(&dir), false).unwrap();
    let mut next = store.cursor().unwrap().map_or(1, |c| c + 1);
    loop {
        let mut b = Batch::new(next, next);
        for n in 0..KEYS_PER_BATCH {
            b.put(Table::EntityTx, key(next, n), next.to_be_bytes().to_vec());
        }
        store.commit(&b).unwrap();
        next += 1;
    }
}

#[test]
fn killed_at_any_moment_the_tables_match_the_cursor() {
    let exe = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut last_cursor = 0;
    for round in 0..15u64 {
        let mut child = Command::new(&exe)
            .args(["--exact", "writer_child", "--nocapture", "--test-threads=1"])
            .env("RADIXD_KILL_DIR", dir.path())
            .spawn()
            .unwrap();
        // Spread the kills: some during start-up, most in the middle of writes.
        std::thread::sleep(Duration::from_millis(150 + (round * 37) % 250));
        child.kill().unwrap();
        child.wait().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let cursor = store.cursor().unwrap().unwrap_or(0);
        assert!(
            cursor >= last_cursor,
            "the cursor went back: {last_cursor} -> {cursor}"
        );
        let rows = store.scan_prefix(Table::EntityTx, b"").unwrap();
        assert_eq!(
            rows.len() as u64,
            cursor * KEYS_PER_BATCH,
            "round {round}: whole batches only"
        );
        for (k, v) in &rows {
            let batch = u64::from_be_bytes(k[..8].try_into().unwrap());
            assert!(batch >= 1 && batch <= cursor);
            assert_eq!(v.as_slice(), batch.to_be_bytes());
        }
        last_cursor = cursor;
    }
    assert!(last_cursor > 0, "the writer never got to write");
    eprintln!("15 kills, {last_cursor} batches of {KEYS_PER_BATCH} keys, every one whole");
}
