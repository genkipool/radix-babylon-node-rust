#![allow(clippy::unwrap_used, reason = "test")]

use super::*;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn client(proxies: &[(&str, u8)], peer: &str, forwarded: &[&str]) -> IpAddr {
    let proxies = Proxies::new(proxies.iter().map(|&(a, bits)| (ip(a), bits)).collect());
    let mut headers = HeaderMap::new();
    for line in forwarded {
        headers.append(FORWARDED, line.parse().unwrap());
    }
    proxies.client(ip(peer), &headers)
}

#[test]
fn only_a_believed_proxy_says_who_the_client_is() {
    let own = [("198.51.100.0", 24), ("2001:db8:1::", 48)];
    for (peer, forwarded, expected) in [
        // Anyone else's word is not taken.
        ("192.0.2.1", &["203.0.113.9"][..], "192.0.2.1"),
        ("192.0.2.9", &["203.0.113.9"], "192.0.2.9"),
        ("198.51.100.3", &["203.0.113.9"], "203.0.113.9"),
        ("2001:db8:1::1", &["203.0.113.9"], "203.0.113.9"),
        (
            "::ffff:198.51.100.3",
            &["::ffff:203.0.113.9"],
            "203.0.113.9",
        ),
        // This machine's own proxy needs no naming.
        ("127.0.0.1", &["203.0.113.9"], "203.0.113.9"),
        ("::1", &["2001:db8:9::7"], "2001:db8:9::7"),
        // What the client wrote comes before what the proxy added.
        ("198.51.100.3", &["192.0.2.66, 203.0.113.9"], "203.0.113.9"),
        (
            "198.51.100.3",
            &["192.0.2.66", "203.0.113.9"],
            "203.0.113.9",
        ),
        // A proxy behind another.
        ("127.0.0.1", &["203.0.113.9, 198.51.100.7"], "203.0.113.9"),
        ("198.51.100.3", &["203.0.113.9:4711"], "203.0.113.9"),
        ("198.51.100.3", &["[2001:db8:9::7]:4711"], "2001:db8:9::7"),
        // Nothing said, or nothing that reads: the last one known.
        ("198.51.100.3", &[], "198.51.100.3"),
        ("198.51.100.3", &["203.0.113.9, unknown"], "198.51.100.3"),
        ("198.51.100.3", &["203.0.113.9,"], "198.51.100.3"),
    ] {
        assert_eq!(
            client(&own, peer, forwarded),
            ip(expected),
            "{peer} {forwarded:?}"
        );
    }
    assert_eq!(
        client(&[], "198.51.100.3", &["203.0.113.9"]),
        ip("198.51.100.3")
    );
    assert_eq!(
        client(&[("0.0.0.0", 0)], "192.0.2.9", &["203.0.113.9"]),
        ip("203.0.113.9")
    );
    // A network of one family says nothing of the other.
    assert_eq!(
        client(&[("0.0.0.0", 0)], "2001:db8:9::7", &["203.0.113.9"]),
        ip("2001:db8:9::7")
    );
}

#[test]
fn a_subscriber_is_an_ipv4_address_or_an_ipv6_64() {
    for (address, expected) in [
        ("192.0.2.200", "192.0.2.200"),
        ("::ffff:192.0.2.200", "192.0.2.200"),
        ("2001:db8:1:2:3:4:5:6", "2001:db8:1:2::"),
    ] {
        assert_eq!(subscriber(ip(address)), ip(expected));
    }
    assert_eq!(first_bits(ip("192.0.2.255"), 25), ip("192.0.2.128"));
    assert_eq!(first_bits(ip("192.0.2.255"), 32), ip("192.0.2.255"));
    assert_eq!(first_bits(ip("ffff::ffff"), 128), ip("ffff::ffff"));
    assert_eq!(first_bits(ip("ffff::ffff"), 0), ip("::"));
}
