//! How `init` seals the keystore password: with the TPM2 when it may, never by `auto`.

use super::*;

const SEALED: &str = "systemd-creds encrypt --with-key=host+tpm2 --name=keystore-password - /srv/radixd/keystore-password.cred";
const HOST: &str = "systemd-creds encrypt --with-key=host --name=keystore-password - /srv/radixd/keystore-password.cred";

fn encrypts(h: &FakeHost) -> Vec<String> {
    h.ran
        .borrow()
        .iter()
        .filter(|r| r.starts_with("systemd-creds encrypt"))
        .map(|r| r.split(" <").next().unwrap().to_owned())
        .collect()
}

/// A host where everything works except sealing to a TPM2.
fn no_tpm2() -> FakeHost {
    let mut h = host();
    h.commands_succeed = false;
    let ok = host();
    let _ = init_with(&ok, &["--network=stokenet", &format!("--dist={DIST}")]);
    for r in ok.ran.borrow().iter() {
        let r = r.split(" <").next().unwrap();
        if r != SEALED {
            h.commands.borrow_mut().insert(r.to_owned(), String::new());
        }
    }
    for extra in [HOST, "rm -f /srv/radixd/keystore-password.cred"] {
        h.commands
            .borrow_mut()
            .insert(extra.to_owned(), String::new());
    }
    h
}

#[test]
fn a_full_node_is_sealed_to_the_tpm2_when_it_works_and_says_so() {
    let h = host();
    let out = init_with(&h, &["--network=stokenet", &format!("--dist={DIST}")]);
    assert_eq!(encrypts(&h), [SEALED]);
    assert!(out.stdout.contains("TPM2"), "{out:?}");
}

#[test]
fn a_full_node_without_tpm2_falls_back_to_the_machine_key() {
    let h = no_tpm2();
    let out = init_with(&h, &["--network=stokenet", &format!("--dist={DIST}")]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert_eq!(encrypts(&h), [SEALED, HOST]);
    assert!(!out.stdout.contains("TPM2"));
    let ran = h.ran.borrow();
    let rm = ran.iter().position(|r| r.starts_with("rm -f")).unwrap();
    assert!(ran[rm + 1].starts_with(HOST));
}

#[test]
fn a_validator_uses_the_tpm2_only_when_asked() {
    let h = host();
    let args = ["--network=stokenet", "--type=validator", "--dist=/opt/node"];
    assert_eq!(init_with(&h, &args).code, exit::OK);
    assert_eq!(encrypts(&h), [HOST]);
    let h = host();
    let out = init_with(&h, &[args[0], args[1], args[2], "--tpm2"]);
    assert_eq!(out.code, exit::OK);
    assert_eq!(encrypts(&h), [SEALED]);
    assert!(out.stdout.contains("TPM2"));
}

#[test]
fn asking_for_tpm2_where_it_cannot_be_used_stops_before_the_config() {
    let h = no_tpm2();
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node", "--tpm2"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("--tpm2"), "{out:?}");
    assert!(h.mode(DEFAULT_CONFIG).is_none());
    // Older systemd (no systemd-creds) cannot seal at all.
    let old = old_systemd();
    let out = init_with(&old, &["--network=stokenet", "--dist=/opt/node", "--tpm2"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("systemd-creds"), "{out:?}");
    assert!(old.mode("/srv/radixd/keystore-password").is_none());
}

/// A host with systemd older than `systemd-creds`, where every other step works.
fn old_systemd() -> FakeHost {
    let mut old = host();
    old.commands_succeed = false;
    let ok = host();
    let _ = init_with(&ok, &["--network=stokenet", "--dist=/opt/node"]);
    for r in ok.ran.borrow().iter() {
        if !r.starts_with("systemd-creds") {
            old.commands.borrow_mut().insert(r.clone(), String::new());
        }
    }
    old
}

#[test]
fn a_plain_password_file_already_there_is_not_replaced() {
    // Older systemd keeps the password in a plain file; one left by an earlier attempt is the
    // operator's, never overwritten.
    let old = old_systemd();
    old.files.borrow_mut().insert(
        "/srv/radixd/keystore-password".to_owned(),
        Ok("theirs".to_owned()),
    );
    let out = init_with(&old, &["--network=stokenet", "--dist=/opt/node"]);
    assert_eq!(out.code, exit::CRITICAL);
    let exists = es().text(
        "create-exists",
        &[("path", Arg::Text("/srv/radixd/keystore-password"))],
    );
    assert!(out.stderr.contains(&exists), "{out:?}");
    assert_eq!(old.get("/srv/radixd/keystore-password"), "theirs");
    assert!(old.mode(UNIT_PATH).is_none() && old.read(UNIT_PATH).is_err());
}

#[test]
fn without_randomness_no_password_is_made() {
    let mut h = host();
    h.no_random = true;
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("/dev/urandom"), "{out:?}");
    assert!(
        !h.ran
            .borrow()
            .iter()
            .any(|r| r.starts_with("systemd-creds encrypt"))
    );
    assert!(h.read(UNIT_PATH).is_err());
}
