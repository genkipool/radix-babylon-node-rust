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
    let public = *index.public_addr().unwrap().as_ref().unwrap();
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
    let port = index.public_addr().unwrap().as_ref().unwrap().port();
    let answers = statuses(SocketAddr::from(([127, 0, 0, 1], port)), 20);
    assert_eq!(answers, [200; 20]);
}

#[test]
fn a_public_address_that_is_taken_leaves_this_machine_s_working() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    for bind in [&*taken.local_addr().unwrap().to_string(), "nowhere"] {
        let (_dir, index) = open_at(bind, None);
        assert!(index.public_addr().unwrap().is_err(), "{bind}");
        let line = status_for_host(&index, Some("localhost"));
        assert!(line.contains(" 200 "), "{line}");
    }
}
