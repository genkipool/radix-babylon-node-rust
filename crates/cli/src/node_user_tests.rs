use std::process::Command;

use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, catalog};
use crate::{DEFAULT_CONFIG, exit};

#[test]
fn releases_leave_a_folder_the_node_s_user_can_change() {
    let h = FakeHost::new();
    assert_eq!(release_home(Some("radixd"), "/srv/n/", &h), "/srv/n");
    for asked in ["/srv/n/dist", "/srv/n"] {
        let h = FakeHost::new();
        h.open
            .borrow_mut()
            .insert(format!("radixd {asked}"), "/srv".into());
        assert_eq!(release_home(Some("radixd"), "/srv/n", &h), RELEASES_DIR);
        // A node that runs as root can do anything already.
        assert_eq!(release_home(None, "/srv/n", &h), "/srv/n");
    }
}

#[test]
fn a_service_that_names_no_user_or_root_is_root_s() {
    for (said, user) in [("\n", None), ("root\n", None), ("radixd\n", Some("radixd"))] {
        let h = FakeHost::new();
        h.commands
            .borrow_mut()
            .insert("systemctl show -p User --value radixd".into(), said.into());
        assert_eq!(unit_user(Service::First, &h).unwrap().as_deref(), user);
    }
    // No answer is not root: what asks stops there.
    assert!(unit_user(Service::First, &FakeHost::new()).is_err());
}

/// The real `find`, on links of this test's user. Where that is root (the QA runs the tests in a
/// user namespace, as its root), the link is root's own and is passed over.
#[test]
fn a_link_root_did_not_make_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let h = FakeHost::new();
    let ask = |h: &FakeHost| {
        let words = format!("{path}/ -maxdepth 1 -type l ! -user root -print -quit");
        let out = Command::new("find")
            .args(words.split(' '))
            .output()
            .unwrap();
        let said = String::from_utf8(out.stdout).unwrap();
        h.commands
            .borrow_mut()
            .insert(format!("find {words}"), said);
        planted_link(path, h).unwrap()
    };
    assert_eq!(ask(&h), None);
    std::os::unix::fs::symlink("/etc", dir.path().join("work")).unwrap();
    let another_s = !rustix::process::geteuid().is_root();
    assert_eq!(ask(&h), another_s.then(|| format!("{path}/work")));
    assert!(planted_link(path, &FakeHost::new()).is_err());
}

fn init(h: &FakeHost, words: &[&str]) -> crate::Outcome {
    crate::init_cmd::init("b", words, &catalog(Lang::En), h)
}

fn machine() -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    h.files
        .borrow_mut()
        .insert("/opt/node/bin/core".into(), Ok(String::new()));
    h.modes
        .borrow_mut()
        .insert("/opt/node/libcorerust.so".into(), 0o644);
    h
}

/// `install -d -o USER` through a link would give that user the folder it points to.
#[test]
fn init_makes_no_folder_through_a_link_left_in_the_node_s() {
    let h = machine();
    let find = "find /srv/radixd/ -maxdepth 1 -type l ! -user root -print -quit";
    h.commands
        .borrow_mut()
        .insert(find.into(), "/srv/radixd/work\n".into());
    let out = init(&h, &["--network=mainnet", "--dist=/opt/node"]);
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains("/srv/radixd/work"), "{out:?}");
    let ran = h.ran.borrow();
    let made: Vec<_> = ran.iter().filter(|r| r.starts_with("install")).collect();
    assert_eq!(made, ["install -d -m 0750 -o root -g radixd /srv/radixd"]);
    assert!(h.mode(DEFAULT_CONFIG).is_none());
}

/// Such as a folder that is root's but lets the node's group add names (`chmod 1770`), or one of
/// root's inside another of that user's, as babylon-nodecli leaves its own. The folder of a first
/// node becomes root's: what is asked is the one above.
#[test]
fn no_node_is_written_where_its_user_can_change_files() {
    let second = ["--network=mainnet", "--type=validator", "--dist=/opt/node"];
    let inside = ["--network=mainnet", "--dir=/data/node/", "--dist=/opt/node"];
    for (words, asked, open) in [
        (second, "/srv/radixd", "/srv/radixd"),
        (second, "/srv/radixd", "/srv"),
        (inside, "/data", "/data"),
    ] {
        let h = machine();
        if words == second {
            assert_eq!(init(&h, &["--network=mainnet", "--dist=/opt/node"]).code, 0);
        }
        let of = format!("radixd {asked}");
        h.open.borrow_mut().insert(of, open.to_owned());
        h.ran.borrow_mut().clear();
        h.written.borrow_mut().clear();
        let out = init(&h, &words);
        assert_eq!(out.code, exit::CRITICAL, "{out:?}");
        let advice = format!("chmod 0750 {open};");
        assert!(out.stderr.contains(&advice), "{out:?}");
        assert!(h.written.borrow().is_empty());
        let ran = h.ran.borrow();
        assert!(
            !ran.iter()
                .any(|r| r.starts_with("install") || r.starts_with("ch"))
        );
    }
}

/// Such as `/tmp`: the advice is another folder, never to close that one.
#[test]
fn a_folder_everybody_uses_is_not_to_be_closed() {
    let h = machine();
    h.open
        .borrow_mut()
        .insert("radixd /shared".into(), "/shared".into());
    h.modes.borrow_mut().insert("/shared".into(), 0o777);
    // Refused before radixd itself is put in place.
    h.modes.borrow_mut().remove(crate::install::RADIXD_BINARY);
    let out = init(
        &h,
        &["--network=mainnet", "--dir=/shared/n", "--dist=/opt/node"],
    );
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains("--dir="), "{out:?}");
    assert!(!out.stderr.contains("chmod"), "{out:?}");
    assert!(h.written.borrow().is_empty());
}

/// The release goes where the node's user cannot reach, and the node is told so.
#[test]
fn init_downloads_nothing_in_a_folder_the_node_s_user_can_change() {
    let h = machine();
    let dist = format!("{RELEASES_DIR}/dist/v1.4.0.0");
    h.open
        .borrow_mut()
        .insert("radixd /srv/radixd".into(), "/srv/radixd".into());
    h.files
        .borrow_mut()
        .insert(format!("{dist}/bin/core"), Ok(String::new()));
    h.modes
        .borrow_mut()
        .insert(format!("{dist}/libcorerust.so"), 0o644);
    let out = init(&h, &["--network=mainnet", "--version=v1.4.0.0"]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    let toml = h.get(DEFAULT_CONFIG);
    assert!(toml.contains(&format!("dist_dir = \"{dist}\"")), "{toml}");
    let env = h.get("/srv/radixd/environment");
    assert!(env.contains(&format!("library.path={dist}")), "{env}");
}

/// Beside a ledger whose parent folder is the node's user's, root would download through any link
/// left under the archive's name.
#[test]
fn a_snapshot_is_downloaded_as_the_node_s_user_in_that_user_s_folder() {
    let h = crate::snapshot_cmd::tests::host();
    let sha = crate::snapshot_cmd::tests::SHA;
    let work = "/srv/radixd/snapshot-download";
    let mut c = h.commands.borrow_mut();
    c.insert(
        "systemctl show -p User --value radixd".into(),
        "radixd\n".into(),
    );
    h.open
        .borrow_mut()
        .insert(format!("radixd {work}"), "/srv/radixd".into());
    c.insert(
        format!("runuser -u radixd -- test -w {work}"),
        String::new(),
    );
    drop(c);
    let words = [
        "--from=https://h.example/s.tar.zst",
        &format!("--sha256={sha}"),
    ];
    let en = catalog(Lang::En);
    let _ = crate::snapshot_fetch::fetch("radix-cli", &words, Vec::new(), &en, &h);
    let ran = h.ran.borrow();
    for made in ["mkdir -p", "rm -f", "curl -o"] {
        let as_user = format!("runuser -u radixd -- {made} {work}");
        assert!(
            ran.iter().any(|r| r.starts_with(&as_user)),
            "{made}: {ran:?}"
        );
    }
    assert!(!ran.iter().any(|r| r.starts_with("curl -o")), "{ran:?}");
}

/// Not knowing whose folder it is, nothing is downloaded, as root or as anybody.
#[test]
fn no_snapshot_is_downloaded_when_systemd_does_not_say_whose_the_node_is() {
    let h = crate::snapshot_cmd::tests::host();
    let asked = "systemctl show -p User --value radixd";
    h.commands
        .borrow_mut()
        .insert(asked.into(), crate::tests::FAILS.into());
    let sha = format!("--sha256={}", crate::snapshot_cmd::tests::SHA);
    let words = ["--from=https://h.example/s.tar.zst", &sha];
    let en = catalog(Lang::En);
    let out = crate::snapshot_fetch::fetch("radix-cli", &words, Vec::new(), &en, &h);
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains(asked), "{out:?}");
    assert!(!h.ran.borrow().iter().any(|r| r.contains("curl -o")));
}
