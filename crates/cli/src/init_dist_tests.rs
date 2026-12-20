use super::*;
use crate::init_cmd::init;
use crate::tests::FakeHost;
use crate::{DEFAULT_CONFIG, exit};
use radixd_i18n::{Catalog, Lang};

const WORK: &str = "/srv/radixd/dist/.v1.4.0.0.download";
const DIST: &str = "/srv/radixd/dist/v1.4.0.0";

fn v14() -> &'static Release {
    release("v1.4.0.0").unwrap()
}

/// The pinned digest of v1.4.0.0's library for `arch`.
fn lib(arch: &str) -> &'static str {
    v14()
        .library_sha256
        .iter()
        .find(|(a, _)| *a == arch)
        .unwrap()
        .1
}

/// The tests fetch for `x86_64` whatever machine runs them.
fn fetch(release: &Release, dir: &str, host: &dyn Host) -> Result<String, Refusal> {
    fetch_for(release, "x86_64", dir, host)
}

/// A host where every command works and `sha256sum` answers the given digests.
fn host(dist_sha: &str, library_sha: &str) -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    let mut c = h.commands.borrow_mut();
    c.insert(
        format!("sha256sum {WORK}/dist.zip"),
        format!("{dist_sha}  {WORK}/dist.zip\n"),
    );
    c.insert(
        format!("sha256sum {WORK}/library.zip"),
        format!("{library_sha}  {WORK}/library.zip\n"),
    );
    drop(c);
    h
}

fn good() -> FakeHost {
    host(v14().dist_sha256, lib("x86_64"))
}

#[test]
fn a_release_is_fetched_over_https_checked_and_only_then_moved_into_place() {
    let h = good();
    assert_eq!(fetch(v14(), "/srv/radixd", &h), Ok(DIST.to_owned()));
    let base = "https://github.com/radixdlt/babylon-node/releases/download/v1.4.0.0";
    let curl = "curl --proto =https --tlsv1.2 -fsSL --retry 3 -o";
    assert_eq!(
        *h.ran.borrow(),
        [
            "unzip -v".to_owned(),
            format!("install -d -m 0755 {WORK}"),
            format!("{curl} {WORK}/dist.zip {base}/babylon-node-v1.4.0.0.zip"),
            format!("sha256sum {WORK}/dist.zip"),
            format!(
                "{curl} {WORK}/library.zip {base}/babylon-node-rust-arch-linux-x86_64-release-v1.4.0.0.zip"
            ),
            format!("sha256sum {WORK}/library.zip"),
            format!("unzip -o -q {WORK}/dist.zip -d {WORK}"),
            format!("unzip -o -q {WORK}/library.zip libcorerust.so -d {WORK}/core-v1.4.0.0"),
            format!("mv -T {WORK}/core-v1.4.0.0 {DIST}"),
            format!("rm -rf {WORK}"),
        ]
    );
}

#[test]
fn a_file_that_does_not_match_is_removed_and_nothing_is_unpacked() {
    for (h, bad) in [
        (host(&"0".repeat(64), lib("x86_64")), "dist.zip"),
        (host(v14().dist_sha256, "tampered"), "library.zip"),
    ] {
        let Refusal { id, value: url, .. } = fetch(v14(), "/srv/radixd", &h).unwrap_err();
        assert_eq!(id, "init-bad-hash");
        assert!(url.starts_with("https://github.com/radixdlt/babylon-node/"));
        let ran = h.ran.borrow();
        assert_eq!(ran.last().unwrap(), &format!("rm -f {WORK}/{bad}"));
        assert!(!ran.iter().any(|r| r.starts_with("unzip -o")));
    }
}

#[test]
fn an_empty_or_failed_checksum_stops_too() {
    let h = good();
    h.commands
        .borrow_mut()
        .insert(format!("sha256sum {WORK}/dist.zip"), String::new());
    assert_eq!(
        fetch(v14(), "/srv/radixd", &h).unwrap_err().id,
        "init-bad-hash"
    );
    let mut h = good();
    h.commands_succeed = false;
    h.commands
        .borrow_mut()
        .insert("unzip -v".to_owned(), String::new());
    // The work folder is the first command left without an answer: it "fails".
    let Refusal {
        id, value: shown, ..
    } = fetch(v14(), "/srv/radixd", &h).unwrap_err();
    assert_eq!(id, "step-failed");
    assert!(shown.starts_with("install -d"));
}

#[test]
fn a_checksum_command_that_fails_is_named_as_the_failed_step() {
    let mut h = good();
    h.commands_succeed = false;
    let base = "https://github.com/radixdlt/babylon-node/releases/download/v1.4.0.0";
    let curl = "curl --proto =https --tlsv1.2 -fsSL --retry 3 -o";
    let mut c = h.commands.borrow_mut();
    c.remove(&format!("sha256sum {WORK}/dist.zip"));
    for ran in [
        "unzip -v".to_owned(),
        format!("install -d -m 0755 {WORK}"),
        format!("{curl} {WORK}/dist.zip {base}/babylon-node-v1.4.0.0.zip"),
    ] {
        c.insert(ran, String::new());
    }
    drop(c);
    assert_eq!(
        fetch(v14(), "/srv/radixd", &h),
        Err(Refusal::new(
            "step-failed",
            "command",
            format!("sha256sum {WORK}/dist.zip")
        ))
    );
    assert!(!h.ran.borrow().iter().any(|r| r.starts_with("rm ")));
}

#[test]
fn without_unzip_nothing_is_downloaded() {
    let mut h = good();
    h.commands_succeed = false;
    assert_eq!(
        fetch(v14(), "/srv/radixd", &h).unwrap_err(),
        Refusal::new("init-no-unzip", "command", "unzip".to_owned())
    );
    assert_eq!(*h.ran.borrow(), ["unzip -v"]);
}

#[test]
fn a_release_already_in_place_is_not_fetched_again() {
    let h = good();
    h.files
        .borrow_mut()
        .insert(format!("{DIST}/bin/core"), Ok("#!/bin/sh\n".to_owned()));
    assert_eq!(fetch(v14(), "/srv/radixd", &h), Ok(DIST.to_owned()));
    assert!(h.ran.borrow().is_empty());
}

#[test]
fn only_known_releases_are_offered() {
    assert!(release("v1.3.0.4").is_none());
    assert_eq!(known_versions(), "v1.4.0.0, v1.3.0.5");
    assert_eq!(release_dir("/x", "v9"), "/x/dist/v9");
}

fn es() -> Catalog {
    Catalog::new(Lang::Es).unwrap()
}

#[test]
fn init_with_a_version_uses_the_fetched_release() {
    let h = good();
    h.files
        .borrow_mut()
        .insert(format!("{DIST}/bin/core"), Ok("#!/bin/sh\n".to_owned()));
    h.modes
        .borrow_mut()
        .insert(format!("{DIST}/libcorerust.so"), 0o755);
    let out = init(
        "b",
        &["--network=stokenet", "--version=v1.4.0.0"],
        &es(),
        &h,
    );
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(
        h.get(DEFAULT_CONFIG)
            .contains(&format!("dist_dir = \"{DIST}\""))
    );
}

#[test]
fn init_refuses_an_unknown_version_or_both_sources() {
    let h = good();
    let out = init("b", &["--network=stokenet", "--version=v0.1"], &es(), &h);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("v0.1"), "{out:?}");
    assert!(out.stderr.contains("v1.4.0.0"), "{out:?}");
    for args in [
        ["--network=stokenet", "--version=v1.4.0.0", "--dist=/opt/n"],
        ["--network=stokenet", "--version=", "--type=full"],
    ] {
        assert_eq!(init("b", &args, &es(), &h).code, exit::USAGE);
    }
    assert!(h.ran.borrow().is_empty());
    let out = init(
        "b",
        &["--network=stokenet", "--version=v1.3.0.5"],
        &es(),
        &h,
    );
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("no puede unirse a stokenet"), "{out:?}");
    assert!(release("v1.3.0.5").is_some_and(|r| r.runs_on("mainnet")));
    assert!(h.ran.borrow().is_empty());
}

#[test]
fn a_failed_download_stops_init_before_any_file_is_written() {
    let h = good();
    h.commands
        .borrow_mut()
        .insert(format!("sha256sum {WORK}/dist.zip"), "bad".to_owned());
    let out = init("b", &["--network=mainnet", "--version=v1.4.0.0"], &es(), &h);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("no es el publicado"), "{out:?}");
    assert!(h.mode(DEFAULT_CONFIG).is_none());
    assert!(!h.ran.borrow().iter().any(|r| r.contains("/etc/radixd")));
}

#[test]
fn an_arm_machine_gets_the_arm_library() {
    let h = host(v14().dist_sha256, lib("aarch64"));
    assert_eq!(
        fetch_for(v14(), "aarch64", "/srv/radixd", &h),
        Ok(DIST.to_owned())
    );
    assert!(
        h.ran
            .borrow()
            .iter()
            .any(|c| c.ends_with("/babylon-node-rust-arch-linux-aarch64-release-v1.4.0.0.zip"))
    );
    // The x86_64 digest does not pass for the ARM file.
    let wrong = host(v14().dist_sha256, lib("x86_64"));
    let Refusal { id, value: url, .. } =
        fetch_for(v14(), "aarch64", "/srv/radixd", &wrong).unwrap_err();
    assert_eq!(id, "init-bad-hash");
    assert!(url.contains("aarch64"));
}

#[test]
fn a_processor_without_an_official_library_is_refused_before_any_download() {
    let h = good();
    assert_eq!(
        fetch_for(v14(), "riscv64", "/srv/radixd", &h),
        Err(Refusal::new(
            "init-no-processor",
            "arch",
            "riscv64".to_owned()
        ))
    );
    assert!(h.ran.borrow().is_empty());
    assert!(MACHINE == "x86_64" || MACHINE == "aarch64" || !MACHINE.is_empty());
}
