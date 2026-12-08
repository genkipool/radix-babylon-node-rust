//! `radixd run` with `[java] keystore_password_credential`: the password reaches the node from
//! systemd's credentials directory, and never from two places.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure there is the test failing"
)]

use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A dist whose `bin/core` records the password it was given, and a configuration that takes it
/// from a credential.
fn setup(dir: &Path, env_file: &str) {
    setup_with(dir, env_file, "");
}

/// [`setup`] with more `[java]` lines.
fn setup_with(dir: &Path, env_file: &str, java: &str) {
    std::fs::create_dir_all(dir.join("dist/bin")).unwrap();
    let core = dir.join("dist/bin/core");
    std::fs::write(
        &core,
        format!(
            "#!/bin/sh\necho \"[$RADIX_NODE_KEYSTORE_PASSWORD][$RADIX_NODE_KEYSTORE_PASSWORD_FILE]\" >> {}\n\
             exec sleep 30\n",
            dir.join("got").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("environment"), env_file).unwrap();
    std::fs::write(
        dir.join("radixd.toml"),
        format!(
            "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
             dist_dir = \"{d}/dist\"\nconfig_file = \"{d}/node.config\"\n\
             environment_file = \"{d}/environment\"\n\
             health_url = \"http://127.0.0.1:9/system/health\"\nstop_grace_seconds = 2\n\
             keystore_password_credential = \"/etc/radixd/keystore-password.cred\"\n{java}\
             [admin]\nsocket = \"{d}/admin.sock\"\n",
            d = dir.display()
        ),
    )
    .unwrap();
}

/// Runs radixd with `credentials` as systemd's credentials directory; stops it once the node
/// started. Returns the exit code, what radixd said and what the node got.
fn run(dir: &Path, credentials: Option<&Path>) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_radixd"));
    cmd.args(["run", dir.join("radixd.toml").to_str().unwrap()])
        .env("LANG", "C")
        .env_remove("RADIX_NODE_KEYSTORE_PASSWORD")
        .env_remove("CREDENTIALS_DIRECTORY")
        .stderr(Stdio::piped());
    if let Some(c) = credentials {
        cmd.env("CREDENTIALS_DIRECTORY", c);
    }
    let mut child = cmd.spawn().unwrap();
    let got = dir.join("got");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if child.try_wait().unwrap().is_some() || got.exists() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "radixd neither started the node nor exited"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    if child.try_wait().unwrap().is_none() {
        let pid = rustix::process::Pid::from_child(&child);
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    }
    let status = child.wait().unwrap();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    (
        status.code().unwrap_or(-1),
        err,
        std::fs::read_to_string(got).unwrap_or_default(),
    )
}

#[test]
fn the_password_reaches_the_node_from_the_credential() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path(), "JAVA_OPTS=\"-Xmx1g\"\n");
    let creds = dir.path().join("creds");
    std::fs::create_dir(&creds).unwrap();
    std::fs::write(creds.join("keystore-password"), "s3cret\n").unwrap();
    let (code, err, got) = run(dir.path(), Some(&creds));
    assert_eq!(code, 0, "{err}");
    assert_eq!(got, "[s3cret][]\n");
    assert!(!err.contains("s3cret"), "the password is never printed");
}

#[test]
fn without_the_credential_or_with_a_plain_copy_left_the_node_is_not_started() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path(), "JAVA_OPTS=\"-Xmx1g\"\n");
    // Not started by the unit that loads it.
    let (code, err, got) = run(dir.path(), None);
    assert_eq!(code, 2);
    assert!(err.contains("systemd credential"), "{err}");
    assert!(got.is_empty());
    // The unit loads it, but the file is missing.
    let empty = dir.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let (code, err, _) = run(dir.path(), Some(&empty));
    assert_eq!(code, 2);
    assert!(err.contains("keystore-password"), "{err}");
    // The environment file still holds the plain password.
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path(), "RADIX_NODE_KEYSTORE_PASSWORD=old\n");
    let creds = dir.path().join("creds");
    std::fs::create_dir(&creds).unwrap();
    std::fs::write(creds.join("keystore-password"), "new").unwrap();
    let (code, err, got) = run(dir.path(), Some(&creds));
    assert_eq!(code, 2);
    assert!(err.contains("Remove that line"), "{err}");
    assert!(got.is_empty());
}

#[test]
fn a_node_that_reads_the_file_gets_only_its_path() {
    let dir = tempfile::tempdir().unwrap();
    setup_with(
        dir.path(),
        "JAVA_OPTS=\"-Xmx1g\"\n",
        "keystore_password_file = true\n",
    );
    let creds = dir.path().join("creds");
    std::fs::create_dir(&creds).unwrap();
    std::fs::write(creds.join("keystore-password"), "s3cret\n").unwrap();
    let (code, err, got) = run(dir.path(), Some(&creds));
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        got,
        format!("[][{}]\n", creds.join("keystore-password").display())
    );
}
