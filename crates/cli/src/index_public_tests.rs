use radixd_api_compat::public::{Budget, Proxies};

use super::*;

/// The index of a fresh directory, its API open to others at `bind` with `budget`.
fn open_at(bind: &str, budget: Option<Budget>) -> (tempfile::TempDir, IndexService) {
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path().to_str().unwrap(), "127.0.0.1:0", &broken_node());
    s.public = Some(PublicSettings {
        bind: bind.to_owned(),
        budget,
        proxies: Proxies::default(),
        certificate: None,
    });
    let index = start(&s).unwrap();
    (dir, index)
}

/// The statuses of `times` requests in a row to `address`, naming a host that is not this one.
fn statuses(address: SocketAddr, times: usize) -> Vec<u16> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let url = format!("http://{address}/status/network-configuration");
    (0..times)
        .map(|_| {
            let request = agent.post(&url).header("Host", "node.example");
            let request = request.header("Content-Type", "application/json");
            request.send("{}").unwrap().status().as_u16()
        })
        .collect()
}

#[test]
fn other_machines_are_answered_until_they_spend_their_share() {
    let budget = Budget {
        per_second: Duration::from_millis(1),
        saved: Duration::from_millis(1),
    };
    let (_dir, index) = open_at("127.0.0.1:0", Some(budget));
    let public = opened(&index);
    assert_ne!(public, index.api_addr());
    let answers = statuses(public, 20);
    assert_eq!(answers[0], 200);
    assert!(answers.contains(&429), "{answers:?}");
    // This machine's own address has no share to spend, and still checks the name.
    assert_eq!(statuses(index.api_addr(), 1), [403]);
    for _ in 0..20 {
        let line = status_for_host(&index, Some("localhost"));
        assert!(line.contains(" 200 "), "{line}");
    }
    let asked = Instant::now();
    drop(index);
    assert!(asked.elapsed() < Duration::from_secs(2));
}

#[test]
fn without_limits_everyone_is_answered_on_every_address() {
    let (_dir, index) = open_at("[::]:0", None);
    let port = opened(&index).port();
    let answers = statuses(SocketAddr::from(([127, 0, 0, 1], port)), 20);
    assert_eq!(answers, [200; 20]);
}

/// The public address `index` says it answers at.
fn opened(index: &IndexService) -> SocketAddr {
    match next_event(index) {
        Event::PublicOpen { address, .. } => address,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_public_address_that_is_taken_is_taken_once_free_and_this_machine_s_works_meanwhile() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap();
    for wanted in [&*address.to_string(), "nowhere"] {
        let (_dir, index) = open_at(wanted, None);
        let Event::NoPublic { bind, again, .. } = next_event(&index) else {
            panic!("{wanted}");
        };
        assert_eq!((&*bind, again), (wanted, Duration::from_millis(100)));
        let line = status_for_host(&index, Some("localhost"));
        assert!(line.contains(" 200 "), "{line}");
        // A stop does not wait for the next try.
        let asked = Instant::now();
        drop(index);
        assert!(asked.elapsed() < Duration::from_secs(2));
    }
    let (_dir, index) = open_at(&address.to_string(), None);
    assert!(matches!(next_event(&index), Event::NoPublic { .. }));
    drop(taken);
    let until = Instant::now() + Duration::from_secs(20);
    let event = loop {
        match next_event(&index) {
            Event::NoPublic { .. } => assert!(Instant::now() < until),
            other => break other,
        }
    };
    let https = false;
    let work = None;
    assert_eq!(
        event,
        Event::PublicOpen {
            address,
            https,
            work
        }
    );
    assert_eq!(statuses(address, 1), [200]);
}

/// Waits for the next event of `index`.
fn next_event(index: &IndexService) -> Event {
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        let mut events = index.take_events();
        // The node of these tests answers nothing, which is told too.
        events.retain(|e| !matches!(e, Event::SyncError(_) | Event::NoNodeDb));
        if !events.is_empty() {
            let event = events.remove(0);
            for later in events {
                say(&index.events, later);
            }
            return event;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("nothing happened");
}

/// The status `curl` gets over HTTPS trusting only the certificate at `chain`, or `None`.
fn https_status(address: SocketAddr, chain: &Path) -> Option<String> {
    let out = std::process::Command::new("curl")
        .args(["-s", "-o", "/dev/null", "-w", "%{http_code}", "--cacert"])
        .arg(chain)
        .args([
            "--resolve",
            &format!("node.example:{}:127.0.0.1", address.port()),
        ])
        .args(["-H", "Content-Type: application/json", "-d", "{}"])
        .arg(format!(
            "https://node.example:{}/status/network-configuration",
            address.port()
        ))
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).unwrap())
}

/// An index in `dir`, open to others with the certificate of these files.
fn start_with_certificate(dir: &Path, chain: &Path, key: &Path) -> IndexService {
    let text = |path: &Path| path.to_str().unwrap().to_owned();
    let mut s = settings(&text(dir), "127.0.0.1:0", &broken_node());
    s.public = Some(PublicSettings {
        bind: "127.0.0.1:0".to_owned(),
        budget: None,
        proxies: Proxies::default(),
        certificate: Some((text(chain), text(key))),
    });
    start(&s).unwrap()
}

#[test]
fn a_certificate_put_right_or_renewed_is_used_without_a_restart() {
    let files = tempfile::tempdir().unwrap();
    let [chain, key] = ["chain.pem", "key.pem"].map(|name| files.path().join(name));
    let put = || {
        let new = rcgen::generate_simple_self_signed(["node.example".to_owned()]).unwrap();
        std::fs::write(&key, new.signing_key.serialize_pem()).unwrap();
        // In one step, as nobody reads it half written.
        let whole = files.path().join("whole.pem");
        std::fs::write(&whole, new.cert.pem()).unwrap();
        std::fs::rename(&whole, &chain).unwrap();
    };
    let dir = tempfile::tempdir().unwrap();
    let index = start_with_certificate(dir.path(), &chain, &key);
    let missing = next_event(&index);
    let Event::CertificateError {
        error: TlsError::Read { path, .. },
        kept: false,
    } = &missing
    else {
        panic!("{missing:?}");
    };
    assert_eq!(path, &chain);

    // Open only once there is a certificate to answer with.
    put();
    let public = opened(&index);
    assert_eq!(https_status(public, &chain).as_deref(), Some("200"));
    let old = files.path().join("old.pem");
    std::fs::copy(&chain, &old).unwrap();

    std::fs::write(&chain, "").unwrap();
    let broken = next_event(&index);
    let error = TlsError::NoCertificate(chain.clone());
    assert_eq!(broken, Event::CertificateError { error, kept: true });
    assert_eq!(https_status(public, &old).as_deref(), Some("200"));

    // The same one put back: nothing changes hands, and the warning is over.
    let back = files.path().join("back.pem");
    std::fs::copy(&old, &back).unwrap();
    std::fs::rename(&back, &chain).unwrap();
    assert_eq!(next_event(&index), Event::CertificateRestored);

    put();
    assert_eq!(next_event(&index), Event::NewCertificate);
    assert_eq!(https_status(public, &chain).as_deref(), Some("200"));
    assert_eq!(https_status(public, &old), None);
}

#[test]
fn a_certificate_whose_dates_are_against_it_is_used_and_said_once() {
    let files = tempfile::tempdir().unwrap();
    let [chain, key] = ["chain.pem", "key.pem"].map(|name| files.path().join(name));
    let mut params = rcgen::CertificateParams::new(["node.example".to_owned()]).unwrap();
    params.not_after = rcgen::date_time_ymd(2020, 1, 1);
    let pair = rcgen::KeyPair::generate().unwrap();
    let old = params.self_signed(&pair).unwrap();
    std::fs::write(&key, pair.serialize_pem()).unwrap();
    std::fs::write(&chain, old.pem()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let index = start_with_certificate(dir.path(), &chain, &key);
    opened(&index);
    assert_eq!(next_event(&index), Event::CertificateDates(Standing::Over));

    // The same key, for longer: what is said next is that it is new, not the old dates again.
    std::thread::sleep(Duration::from_millis(300));
    params.not_after = rcgen::date_time_ymd(2999, 1, 1);
    let new = params.self_signed(&pair).unwrap();
    std::fs::write(&chain, new.pem()).unwrap();
    assert_eq!(next_event(&index), Event::NewCertificate);
}
