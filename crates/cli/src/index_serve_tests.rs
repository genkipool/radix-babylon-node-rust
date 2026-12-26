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

#[test]
fn only_a_client_with_a_budget_has_a_limit_of_connections() {
    let budget = Budget {
        per_second: Duration::from_millis(1),
        saved: Duration::from_millis(1),
    };
    assert_eq!(public_limits(Some(budget)).per_ip, LIMITS.per_ip);
    assert_eq!(public_limits(None).per_ip, usize::MAX);
}

#[test]
fn an_address_that_cannot_be_taken_never_becomes_every_address() {
    // Not this machine's (reserved for documentation).
    let elsewhere = listen_to_all("192.0.2.1:0".parse().unwrap());
    assert_eq!(
        elsewhere.unwrap_err().kind(),
        io::ErrorKind::AddrNotAvailable
    );
    // Taken for IPv6 only: every IPv4 one is free, and still it is said.
    let Ok(taken) = TcpListener::bind("[::1]:0") else {
        return; // a machine without IPv6
    };
    let port = taken.local_addr().unwrap().port();
    let every = listen_to_all((std::net::Ipv6Addr::UNSPECIFIED, port).into());
    assert_eq!(every.unwrap_err().kind(), io::ErrorKind::AddrInUse);
}

/// Looked at every minute, a certificate that stays wrong would fill the log.
#[test]
fn a_certificate_that_stays_wrong_is_told_once_for_each_reason() {
    let files = tempfile::tempdir().unwrap();
    let [chain, key] = ["chain.pem", "key.pem"].map(|name| files.path().join(name));
    let certificate = Certificate::new(chain.clone(), key);
    let events = Mutex::default();
    let mut looks = Looks::new(Event::NewCertificate);
    let mut told = || {
        looks.look(&certificate, &events);
        std::mem::take(&mut *events.lock().unwrap())
    };
    assert!(matches!(
        told().as_slice(),
        [Event::CertificateError { kept: false, .. }]
    ));
    assert_eq!(told(), []);
    std::fs::write(&chain, "").unwrap();
    assert_eq!(told().len(), 1);
    assert_eq!(told(), []);
}
