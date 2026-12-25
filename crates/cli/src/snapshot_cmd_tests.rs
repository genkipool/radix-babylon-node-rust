use radixd_i18n::Lang;

use super::*;
use crate::snapshot_shell::{LIST, PACK};
use crate::tests::{FAILS, FakeHost, catalog};

pub(crate) const LEDGER: &str = "/srv/radixd/ledger";
pub(crate) const SHA: &str = "2dadb6563b804bed8679ecc4a010377ba5ec93c8b103989b765ef51f9d22c428";
const CORE: &str = "http://127.0.0.1:3333/core/status/network-status";
const TIP: &str = r#"{"current_state_identifier":{"state_version":217479,"state_tree_hash":"9f"}}"#;

pub(crate) fn bash(script: &str, args: &[&str]) -> String {
    format!("bash -c {script} bash {}", args.join(" "))
}

/// A mainnet full node on its first unit, answering, whose commands all work.
pub(crate) fn host() -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    h.now = 1000;
    let toml = "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\n[java]\n\
                dist_dir = \"/d\"\nconfig_file = \"/n.config\"\nenvironment_file = \"/env\"\n";
    let mut f = h.files.borrow_mut();
    f.insert(crate::DEFAULT_CONFIG.into(), Ok(toml.into()));
    f.insert(
        "/n.config".into(),
        Ok(format!(
            "db.location={LEDGER}/\napi.core.bind_address=0.0.0.0\n"
        )),
    );
    drop(f);
    let mut web = h.http.borrow_mut();
    web.insert(
        radixd_config::DEFAULT_HEALTH_URL.into(),
        r#"{"status":"SYNCING"}"#.into(),
    );
    web.insert(
        "http://127.0.0.1:3334/system/version".into(),
        r#"{"version":"v1.4.0.0"}"#.into(),
    );
    drop(web);
    let curl = format!(
        "curl -fsS --max-time 10 -H Content-Type: application/json -d {{\"network\":\"mainnet\"}} {CORE}"
    );
    let mut c = h.commands.borrow_mut();
    c.insert(curl, TIP.into());
    c.insert(format!("du -sb {LEDGER}/state_manager"), "3000\tx\n".into());
    c.insert(
        bash(PACK, &[LEDGER, "/out/snapshot-mainnet-217479.tar.zst"]),
        format!("{SHA}\n2000\n"),
    );
    drop(c);
    h.modes.borrow_mut().insert("/out".into(), 0o755);
    h.free.borrow_mut().insert("/out".into(), 10_000);
    h
}

fn create_with(h: &FakeHost, words: &[&str]) -> Outcome {
    snapshot_create("radix-cli", words, Vec::new(), &catalog(Lang::En), h)
}

#[test]
fn a_snapshot_is_packed_with_the_node_stopped_and_described() {
    let h = host();
    let out = create_with(&h, &["/out/", "--yes"]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(
        out.stdout.contains("/out/snapshot-mainnet-217479.json"),
        "{out:?}"
    );
    let ran = h.ran.borrow();
    let at = |c: &str| ran.iter().position(|r| r == c);
    let packed = at(&bash(
        PACK,
        &[LEDGER, "/out/snapshot-mainnet-217479.tar.zst"],
    ));
    assert!(at("systemctl stop radixd") < packed);
    assert!(packed < at("systemctl enable --now radixd"));
    let tee = ran.iter().find(|r| r.starts_with("tee ")).cloned();
    let text = tee.unwrap_or_default();
    assert!(text.contains(r#""state_version": 217479"#), "{text}");
    assert!(text.contains(r#""node_version": "v1.4.0.0""#), "{text}");
    assert!(text.contains(r#""unpacked_bytes": 3000"#), "{text}");
    assert!(text.contains(SHA));
}

#[test]
fn create_refuses_before_stopping_anything() {
    let usage = host();
    assert_eq!(create_with(&usage, &[]).code, exit::USAGE);
    assert_eq!(create_with(&usage, &["/out", "a", "b"]).code, exit::USAGE);
    // A flag given twice, or one it does not know.
    for twice in [&["/out", "--yes", "--yes"][..], &["/out", "--force"]] {
        assert_eq!(create_with(&usage, twice).code, exit::USAGE, "{twice:?}");
    }
    let ask = host();
    let out = create_with(&ask, &["/out"]);
    assert!(out.stderr.contains("--yes"), "{out:?}");
    // A folder inside the ledger is refused even when it exists, and so is the ledger itself.
    let inside = host();
    for dir in [
        format!("{LEDGER}/x"),
        LEDGER.to_owned(),
        format!("{LEDGER}/"),
    ] {
        inside
            .modes
            .borrow_mut()
            .insert(dir.trim_end_matches('/').to_owned(), 0o755);
        let out = create_with(&inside, &[&dir, "--yes"]);
        assert!(out.stderr.contains("outside the ledger"), "{dir}: {out:?}");
    }
    let full = host();
    full.free.borrow_mut().insert("/out".into(), 10);
    let out = create_with(&full, &["/out", "--yes"]);
    assert!(out.stderr.contains("no room"), "{out:?}");
    let no_zstd = host();
    no_zstd
        .commands
        .borrow_mut()
        .insert("zstd --version".into(), FAILS.into());
    assert!(
        create_with(&no_zstd, &["/out", "--yes"])
            .stderr
            .contains("zstd")
    );
    let silent = host();
    silent.http.borrow_mut().clear();
    let out = create_with(&silent, &["/out", "--yes"]);
    assert!(out.stderr.contains("does not answer"), "{out:?}");
    let other = host();
    let out = create_with(&other, &["/out", "--yes", "/etc/other.toml"]);
    assert!(out.stderr.contains("not run by a radixd unit"), "{out:?}");
    for h in [usage, ask, inside, full, no_zstd, silent, other] {
        assert!(!h.ran.borrow().iter().any(|r| r.contains("stop")));
    }
}

#[test]
fn a_failed_pack_removes_the_archive_and_starts_the_node_again() {
    let h = host();
    h.commands.borrow_mut().insert(
        bash(PACK, &[LEDGER, "/out/snapshot-mainnet-217479.tar.zst"]),
        FAILS.into(),
    );
    let out = create_with(&h, &["/out", "--yes"]);
    assert_eq!(out.code, exit::CRITICAL);
    let ran = h.ran.borrow();
    assert!(ran.contains(&"rm -f /out/snapshot-mainnet-217479.tar.zst".to_owned()));
    assert!(ran.contains(&"systemctl enable --now radixd".to_owned()));
}

#[test]
fn a_manifest_that_cannot_be_written_or_a_node_that_does_not_come_back_is_reported() {
    let h = host();
    h.commands
        .borrow_mut()
        .insert("tee /out/snapshot-mainnet-217479.json".into(), FAILS.into());
    let out = create_with(&h, &["/out", "--yes"]);
    assert!(
        out.stderr.contains("manifest could not be written"),
        "{out:?}"
    );
    let down = host();
    down.commands
        .borrow_mut()
        .insert("systemctl enable --now radixd".into(), FAILS.into());
    let out = create_with(&down, &["/out", "--yes"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("Snapshot of version"), "{out:?}");
}

#[test]
fn the_ledger_must_be_named_in_the_node_s_config() {
    let h = host();
    h.files
        .borrow_mut()
        .insert("/n.config".into(), Ok("network.id=1\n".into()));
    let out = create_with(&h, &["/out", "--yes"]);
    assert!(out.stderr.contains("db.location"), "{out:?}");
    h.files.borrow_mut().remove("/n.config");
    assert_eq!(create_with(&h, &["/out", "--yes"]).code, exit::CRITICAL);
    for unset in ["config_file = \"\"\n", ""] {
        let h = host();
        let toml = h
            .get(crate::DEFAULT_CONFIG)
            .replace("config_file = \"/n.config\"\n", unset);
        h.files
            .borrow_mut()
            .insert(crate::DEFAULT_CONFIG.into(), Ok(toml));
        let out = create_with(&h, &["/out", "--yes"]);
        assert_eq!(out.code, exit::CRITICAL, "{unset:?}");
        assert!(out.stderr.contains("[java] config_file"), "{out:?}");
        assert!(!h.ran.borrow().iter().any(|r| r.contains("stop")));
    }
}

fn manifest_text(network: &str, sha: &str) -> String {
    format!(
        r#"{{"format":1,"network":"{network}","node_version":"v1.4.0.0","state_version":5,
        "state_tree_hash":"9f","created_unix":1,"archive":{{"name":"snapshot-{network}-5.tar.zst",
        "bytes":20,"sha256":"{sha}"}},"unpacked_bytes":30,"signed":false}}"#
    )
}

#[test]
fn verify_checks_the_hash_and_what_the_archive_holds() {
    let archive = "/out/snapshot-mainnet-5.tar.zst";
    let h = host();
    h.files
        .borrow_mut()
        .insert("/out/m.json".into(), Ok(manifest_text("mainnet", SHA)));
    let mut c = h.commands.borrow_mut();
    c.insert(
        format!("sha256sum {archive}"),
        format!("{SHA}  {archive}\n"),
    );
    c.insert(
        bash(LIST, &[archive, "zstd"]),
        "state_manager/\nstate_manager/CURRENT\n".into(),
    );
    drop(c);
    let check = |h: &FakeHost, path: &str| snapshot_verify(path, &catalog(Lang::En), h);
    let out = check(&h, "/out/m.json");
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("mainnet, version 5"), "{out:?}");
    h.commands
        .borrow_mut()
        .insert(bash(LIST, &[archive, "zstd"]), "address_book/x\n".into());
    assert!(check(&h, "/out/m.json").stderr.contains("address_book/x"));
    h.commands
        .borrow_mut()
        .insert(bash(LIST, &[archive, "zstd"]), FAILS.into());
    assert!(check(&h, "/out/m.json").stderr.contains("not an archive"));
    h.commands
        .borrow_mut()
        .insert(format!("sha256sum {archive}"), "00  x\n".into());
    assert!(check(&h, "/out/m.json").stderr.contains("not the expected"));
    h.commands
        .borrow_mut()
        .insert("zstd --version".into(), FAILS.into());
    assert!(check(&h, "/out/m.json").stderr.contains("not installed"));
    assert!(
        check(&h, "/out/none.json")
            .stderr
            .contains("does not exist")
    );
    h.files
        .borrow_mut()
        .insert("/out/bad.json".into(), Ok("{}".into()));
    assert!(
        check(&h, "/out/bad.json")
            .stderr
            .contains("not a snapshot manifest")
    );
    assert_eq!(
        check_archive(&h, "/x.zip", SHA).map_err(|e| e.id),
        Err("snapshot-bad-archive")
    );
}

#[test]
fn a_log_in_both_places_packs_nothing_says_why_and_starts_the_node_again() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = dir.path().display().to_string();
    let wal = dir.path().join("state_manager/wal");
    std::fs::create_dir_all(&wal).unwrap();
    std::fs::write(wal.join("000001.log"), b"a").unwrap();
    std::fs::write(dir.path().join("state_manager/000001.log"), b"b").unwrap();
    let h = host();
    h.files
        .borrow_mut()
        .insert("/n.config".into(), Ok(format!("db.location={ledger}\n")));
    h.commands
        .borrow_mut()
        .insert(format!("du -sb {ledger}/state_manager"), "3000\tx\n".into());
    let out = create_with(&h, &["/out/", "--yes"]);
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains("both in"), "{out:?}");
    let ran = h.ran.borrow();
    assert!(!ran.iter().any(|r| r.contains("tar --sort")), "{ran:?}");
    assert!(
        ran.iter().any(|r| r == "systemctl enable --now radixd"),
        "{ran:?}"
    );
}

/// A node that did not really stop (another process still holds the database) keeps its logs:
/// moving them under it would break its next log.
#[test]
fn a_database_still_open_packs_nothing_says_why_and_starts_the_node_again() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = dir.path().display().to_string();
    let db = dir.path().join("state_manager");
    std::fs::create_dir_all(db.join("wal")).unwrap();
    std::fs::write(db.join("wal/000001.log"), b"a").unwrap();
    std::fs::write(db.join("LOCK"), b"").unwrap();
    let mut holder = crate::wal_layout::tests::hold_lock(&db.join("LOCK"));
    let h = host();
    h.files
        .borrow_mut()
        .insert("/n.config".into(), Ok(format!("db.location={ledger}\n")));
    h.commands
        .borrow_mut()
        .insert(format!("du -sb {ledger}/state_manager"), "3000\tx\n".into());
    let out = create_with(&h, &["/out/", "--yes"]);
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains("LOCK is held"), "{out:?}");
    assert!(db.join("wal/000001.log").exists());
    let ran = h.ran.borrow();
    assert!(!ran.iter().any(|r| r.contains("tar --sort")), "{ran:?}");
    assert!(
        ran.iter().any(|r| r == "systemctl enable --now radixd"),
        "{ran:?}"
    );
}

#[test]
fn exactly_enough_room_is_enough() {
    let just = host();
    just.free.borrow_mut().insert("/out".into(), 3000);
    assert_eq!(create_with(&just, &["/out", "--yes"]).code, exit::OK);
    let short = host();
    short.free.borrow_mut().insert("/out".into(), 2999);
    let out = create_with(&short, &["/out", "--yes"]);
    assert!(out.stderr.contains("no room"), "{out:?}");
}

#[test]
fn a_core_api_on_every_address_is_asked_on_loopback() {
    for (bind, url) in [
        ("::", "http://[::1]:3333/core/status/network-status"),
        ("[::]", "http://[::1]:3333/core/status/network-status"),
        ("localhost", CORE),
        ("[::1]", "http://[::1]:3333/core/status/network-status"),
        (
            "fd00::5",
            "http://[fd00::5]:3333/core/status/network-status",
        ),
        (
            "192.0.2.3",
            "http://192.0.2.3:3333/core/status/network-status",
        ),
    ] {
        let h = host();
        h.files.borrow_mut().insert(
            "/n.config".into(),
            Ok(format!(
                "db.location={LEDGER}/\napi.core.bind_address={bind}\n"
            )),
        );
        let _ = create_with(&h, &["/out", "--yes"]);
        let ran = h.ran.borrow();
        assert!(
            ran.iter()
                .any(|r| r.starts_with("curl ") && r.ends_with(url)),
            "{bind}: {ran:?}"
        );
    }
}
