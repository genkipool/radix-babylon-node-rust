use std::os::unix::fs::PermissionsExt as _;
use std::process::Command;

use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, catalog};
use crate::{DEFAULT_CONFIG, exit};

/// The question `CHANGES` as asked of `paths` by this test's user.
fn asked(paths: &[&str]) -> String {
    let out = Command::new("sh")
        .args(["-c", CHANGES, "sh"])
        .args(paths)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// Asked of real folders: this user's own, root's, and the shared sticky one.
#[test]
fn a_folder_its_user_owns_or_writes_in_can_be_changed() {
    let dir = tempfile::tempdir().unwrap();
    let mine = dir.path().join("mine");
    std::fs::create_dir(&mine).unwrap();
    // Owning it is enough: the owner can give itself the permission back.
    std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert_ne!(asked(&["/proc", mine.to_str().unwrap()]), "no");
    assert_eq!(
        asked(&["/proc", "/proc/nothing/here", "/proc//./sys/.."]),
        "no"
    );
    // Any user can add a name to a sticky folder, but not rename what root has in it.
    let sticky =
        std::fs::metadata("/dev/shm").is_ok_and(|m| m.permissions().mode() & 0o1002 == 0o1002);
    if sticky {
        assert_eq!(asked(&["/proc", "/dev/shm"]), "/dev/shm");
        assert_eq!(asked(&["/dev/shm/nothing"]), "no");
    }
}

/// The folder asked about is root's (`/proc/PID/root` is `/`), one above it is this user's: that
/// is enough to put another in its place, and it is the one named.
#[test]
fn a_folder_above_that_its_user_can_change_is_named() {
    let mine = format!("/proc/{}", std::process::id());
    assert_eq!(asked(&[&format!("{mine}/root/proc")]), mine);
}

/// A link in a sticky folder, asked about by the user who made it and by `another` (its `id` says
/// so): the first can make it lead elsewhere, the second only owns where it leads.
#[test]
fn a_link_is_one_s_own_or_is_followed_to_where_it_leads() {
    let shm = std::path::Path::new("/dev/shm");
    if !std::fs::metadata(shm).is_ok_and(|m| m.permissions().mode() & 0o1002 == 0o1002) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let id = dir.path().join("id");
    std::fs::write(&id, "#!/bin/sh\necho 4242\n").unwrap();
    std::fs::set_permissions(&id, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", dir.path().display());
    let link = shm.join(format!("radixd-link-{}", std::process::id()));
    let _ = std::fs::remove_file(&link);
    let mine = format!("/proc/{}", std::process::id());
    std::os::unix::fs::symlink(format!("{mine}/root"), &link).unwrap();
    let asked_of = format!("{}/proc", link.display());
    let own = asked(&[&asked_of]);
    let out = Command::new("sh")
        .args(["-c", CHANGES, "sh", &asked_of])
        .env("PATH", path)
        .output()
        .unwrap();
    std::fs::remove_file(&link).unwrap();
    assert_eq!(own, link.to_str().unwrap());
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), mine);
}

fn question(user: &str, dirs: &str) -> String {
    format!("runuser -u {user} -- sh -c {CHANGES} sh {dirs}")
}

#[test]
fn releases_leave_a_folder_the_node_s_user_can_change() {
    let ask = question("radixd", "/srv/n/dist /srv/n");
    for (said, home) in [
        ("no\n", "/srv/n"),
        ("/srv\n", RELEASES_DIR),
        ("", RELEASES_DIR),
    ] {
        let h = FakeHost::new();
        h.commands.borrow_mut().insert(ask.clone(), said.into());
        assert_eq!(
            release_home(Some("radixd"), "/srv/n/", &h),
            home,
            "{said:?}"
        );
        assert_eq!(*h.ran.borrow(), std::slice::from_ref(&ask));
    }
    // No answer is no permission; a node that runs as root needs none.
    let h = FakeHost::new();
    assert_eq!(release_home(Some("radixd"), "/srv/n", &h), RELEASES_DIR);
    assert_eq!(release_home(None, "/srv/n", &h), "/srv/n");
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
/// root's inside another of that user's, as babylon-nodecli leaves `/etc/radixdlt`.
#[test]
fn no_second_node_is_written_where_the_first_one_s_user_can_change_files() {
    for open in ["/srv/radixd", "/srv"] {
        let h = machine();
        assert_eq!(init(&h, &["--network=mainnet", "--dist=/opt/node"]).code, 0);
        h.commands
            .borrow_mut()
            .insert(question("radixd", "/srv/radixd"), format!("{open}\n"));
        h.ran.borrow_mut().clear();
        h.written.borrow_mut().clear();
        let second = ["--network=mainnet", "--type=validator", "--dist=/opt/node"];
        let out = init(&h, &second);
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

/// The release goes where the node's user cannot reach, and the node is told so.
#[test]
fn init_downloads_nothing_in_a_folder_the_node_s_user_can_change() {
    let h = machine();
    let dist = format!("{RELEASES_DIR}/dist/v1.4.0.0");
    let ask = question("radixd", "/srv/radixd/dist /srv/radixd");
    h.commands.borrow_mut().insert(ask, "/srv/radixd\n".into());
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
    let (work, above) = ("/srv/radixd/snapshot-download", "/srv/radixd");
    let mut c = h.commands.borrow_mut();
    c.insert(
        "systemctl show -p User --value radixd".into(),
        "radixd\n".into(),
    );
    c.insert(
        question("radixd", &format!("{work} {above}")),
        "/srv/radixd\n".into(),
    );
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
