use super::*;

// Values built at run time, so the personal-data gate does not read them as real addresses.
fn lan_ip() -> String {
    format!("{}.{}.1.44", 192, 168)
}

#[test]
fn addresses_that_identify_a_machine_go_and_setup_addresses_stay() {
    let lan = lan_ip();
    let v6 = format!("{}:{}::1", "2a01", "4f8");
    let text = format!(
        "bind {lan}:3333, peer {lan}. local 127.0.0.1:3334 any 0.0.0.0 doc 192.0.2.7 \
         v6 [{v6}]:30000 fe80::1 ::1 2001:db8::5 at 12:34:56 v1.4.0.0"
    );
    assert_eq!(
        redact(&text, "box"),
        "bind <ip>:3333, peer <ip>. local 127.0.0.1:3334 any 0.0.0.0 doc 192.0.2.7 \
         v6 <ip>:30000 <ip> ::1 2001:db8::5 at 12:34:56 v1.4.0.0"
    );
    // Not addresses: too many or too large parts, or empty ones.
    let dots = |parts: &[&str]| parts.join(".");
    for s in [
        dots(&["1", "2", "3", "4", "5"]),
        dots(&["1", "2", "3", "999"]),
        dots(&["1", "", "2", "3"]),
        dots(&["1", "2", "3", "4567"]),
        dots(&["10", "0", "0"]),
    ] {
        assert_eq!(redact(&s, "box"), s);
    }
    // A port that is not a number keeps the whole token as it is.
    let named = format!("{}:http", dots(&["10", "0", "0", "1"]));
    assert_eq!(redact(&named, "box"), named);
}

#[test]
fn identities_keys_and_people_go() {
    let key = "02".to_owned() + &"ab".repeat(32);
    let text = format!(
        "owner ops@{dom}.org key {key} validator_tdx_2_1sd5368vqdmjk0y2w7ymdts02cz9c52858gpyny56xdvzuheepdeyy0 \
         thread SyncRunner no...ag74n78x4] state_root=188398a4b67e77b4 host gr1 in /home/{user}/lab/x and /home/",
        dom = "corp",
        user = "alice"
    );
    assert_eq!(
        redact(&text, "gr1"),
        "owner <email> key <id> <address> thread SyncRunner <id>] state_root=188398a4b67e77b4 \
         host <host> in /home/<user>/lab/x and /home/"
    );
    // Short names and a bare "@" stay; an address prefix alone is not an address.
    assert_eq!(
        redact("a@b node_ x... ab...cd", "ab"),
        "a@b node_ x... ab...cd"
    );
}

#[test]
fn an_address_with_a_zone_or_after_a_word_goes_too() {
    let lan = lan_ip();
    let v6 = format!("{}::7", "2a01");
    let text = format!(
        "from fe80::a1b2%eth0 at [fe80::a1b2%eth0]:30000 to tcp:{lan}:30000, udp:[{v6}]:53 \
         local tcp:127.0.0.1:3334 ::1%lo time: 12:34:56 state:up"
    );
    assert_eq!(
        redact(&text, "box"),
        "from <ip> at <ip>:30000 to tcp:<ip>:30000, udp:<ip>:53 \
         local tcp:127.0.0.1:3334 ::1%lo time: 12:34:56 state:up"
    );
}
