use super::*;

fn ok(rule: &HostRule, host: &str) -> bool {
    rule.allows(Some(host.as_bytes()))
}

#[test]
fn this_machine_is_answered_with_or_without_a_port() {
    let rule = HostRule::default();
    for host in [
        "localhost",
        "LOCALHOST:14730",
        "localhost.",
        "node.localhost:80",
        "127.0.0.1",
        "127.0.0.1:14730",
        "127.1.2.3",
        "[::1]",
        "[::1]:14730",
        "::1",
    ] {
        assert!(ok(&rule, host), "{host}");
    }
    // No Host header: no browser sent it.
    assert!(rule.allows(None));
}

#[test]
fn other_names_and_addresses_are_refused() {
    let rule = HostRule::default();
    for host in [
        "attacker.example",
        "attacker.example:14730",
        "localhost.attacker.example",
        "notlocalhost",
        "192.0.2.10:14730",
        "[2001:db8::1]:14730",
        "",
        ":14730",
        "localhost:port",
    ] {
        assert!(!ok(&rule, host), "{host}");
    }
    assert!(!rule.allows(Some(b"local\xffhost")));
}

#[test]
fn the_operator_adds_names_or_answers_any() {
    let rule = HostRule::new(&["Radix.Lan.".to_owned(), "198.51.100.5".to_owned()]);
    assert!(ok(&rule, "radix.lan:14730"));
    assert!(ok(&rule, "198.51.100.5:14730"));
    assert!(ok(&rule, "localhost"));
    assert!(!ok(&rule, "other.lan"));
    assert!(!ok(&rule, "198.51.100.6"));
    let any = HostRule::new(&["*".to_owned()]);
    assert!(ok(&any, "attacker.example"));
    assert!(any.allows(Some(b"\xff")));
}
