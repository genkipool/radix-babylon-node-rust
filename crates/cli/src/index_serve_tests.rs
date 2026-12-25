use std::sync::atomic::AtomicUsize;

use super::*;

/// The most index reads `api_runtime(read_threads)` runs at once, out of 8 started together that
/// each hold their thread for 100 ms.
fn most_at_once(read_threads: usize) -> usize {
    let runtime = api_runtime(read_threads).unwrap();
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    runtime.block_on(async {
        let reads: Vec<_> = (0..8)
            .map(|_| {
                let (now, most) = (Arc::clone(&now), Arc::clone(&most));
                tokio::task::spawn_blocking(move || {
                    let running = now.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(running, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(100));
                    now.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for read in reads {
            read.await.unwrap();
        }
    });
    most.load(Ordering::SeqCst)
}

#[test]
fn index_reads_never_take_more_threads_than_allowed() {
    assert_eq!(most_at_once(1), 1);
    assert_eq!(most_at_once(3), 3);
    // 0 is refused by the configuration; here it still means one thread, never tokio's 512.
    assert_eq!(most_at_once(0), 1);
    // Without the cap all 8 would run at once: the test can tell.
    assert_eq!(most_at_once(8), 8);
}
