use super::*;

const SHA: &str = "2dadb6563b804bed8679ecc4a010377ba5ec93c8b103989b765ef51f9d22c428";

fn manifest() -> Manifest {
    Manifest {
        format: FORMAT,
        network: "mainnet".into(),
        node_version: "v1.4.0.0".into(),
        state_version: 42,
        state_tree_hash: "ab".into(),
        created_unix: 7,
        archive: Archive {
            name: archive_name("mainnet", 42),
            bytes: 10,
            sha256: SHA.into(),
        },
        unpacked_bytes: 30,
        signed: false,
    }
}

#[test]
fn only_state_manager_may_be_in_an_archive() {
    let good = "./\n./state_manager/\n./state_manager/000012.sst\nstate_manager/CURRENT\n";
    assert_eq!(foreign_entry(good), None);
    for bad in [
        "state_manager/x\naddress_book/LOG\n",
        "./consensus_safety_store/CURRENT\n",
        "/etc/passwd\n",
        "state_manager/../keystore.ks\n",
        "state_manager_old/x\n",
        "node.config\n",
    ] {
        assert!(foreign_entry(bad).is_some(), "{bad}");
    }
}

#[test]
fn packing_follows_the_name() {
    assert_eq!(Packing::of("a.tar.zst"), Some(Packing::Zstd));
    assert_eq!(Packing::of("a.tar.lz4").map(Packing::program), Some("lz4"));
    assert_eq!(Packing::of("a.tar.gz").map(Packing::program), Some("gzip"));
    assert_eq!(Packing::of("a.tar.gz"), Some(Packing::Gzip));
    assert_eq!(Packing::Zstd.program(), "zstd");
    assert_eq!(Packing::of("a.zip"), None);
}

#[test]
fn names_and_urls() {
    assert_eq!(archive_name("stokenet", 5), "snapshot-stokenet-5.tar.zst");
    assert_eq!(
        manifest_name("snapshot-stokenet-5.tar.zst"),
        "snapshot-stokenet-5.json"
    );
    assert_eq!(manifest_name("x.tar.lz4"), "x.json");
    assert_eq!(manifest_name("x.tar.gz"), "x.json");
    assert_eq!(manifest_name("x"), "x.json");
    assert_eq!(
        archive_url("https://h.example/s/m.json", "a.tar.zst"),
        "https://h.example/s/a.tar.zst"
    );
    assert_eq!(archive_url("m.json", "a.tar.zst"), "a.tar.zst");
}

#[test]
fn a_sha256_is_64_lowercase_hex_digits() {
    assert!(is_sha256(SHA));
    assert!(!is_sha256(&SHA.to_uppercase()));
    assert!(!is_sha256(&SHA[1..]));
    assert!(!is_sha256(&SHA.replace('a', "g")));
}

#[test]
fn the_tip_is_read_from_network_status() {
    let body = r#"{"current_state_identifier":{"state_version":217479,"state_tree_hash":"9f"}}"#;
    assert_eq!(tip(body), Some((217_479, "9f".to_owned())));
    assert_eq!(tip("{}"), None);
    assert_eq!(tip("nope"), None);
}

#[test]
fn a_manifest_round_trips_and_a_bad_one_is_refused() {
    let m = manifest();
    let text = serde_json::to_string(&m).unwrap_or_default();
    assert_eq!(parse_manifest(&text), Some(m.clone()));
    let mut other = m.clone();
    other.format = 2;
    let mut slash = m.clone();
    slash.archive.name = "../x.tar.zst".into();
    let mut sha = m;
    sha.archive.sha256 = "zz".into();
    for bad in [other, slash, sha] {
        let text = serde_json::to_string(&bad).unwrap_or_default();
        assert_eq!(parse_manifest(&text), None);
    }
    assert_eq!(parse_manifest("{"), None);
}
