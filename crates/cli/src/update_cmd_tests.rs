use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;

use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, catalog};

const OLD: &str = "/srv/radixd/dist/v1.3.0.5";
const NEW: &str = "/srv/radixd/dist/v1.4.0.0";
const VERSION_URL: &str = "http://127.0.0.1:3334/system/version";

fn toml(kind: &str) -> String {
    format!(
        "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"{kind}\"\n[java]\n\
         dist_dir = \"{OLD}\"\nconfig_file = \"/n.config\"\nenvironment_file = \"/env\"\n"
    )
}

fn env_text(library: &str) -> String {
    format!(
        "MALLOC_ARENA_MAX=2\nJAVA_OPTS=\"-Djava.library.path={library}:/usr/lib/jni -server\"\n"
    )
}

/// A machine whose node answers `running`, with v1.4.0.0 already downloaded, where every
/// command works.
fn host(kind: &str, running: Option<&str>) -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    let mut f = h.files.borrow_mut();
    f.insert(crate::DEFAULT_CONFIG.into(), Ok(toml(kind)));
    f.insert("/env".into(), Ok(env_text(OLD)));
    f.insert(format!("{NEW}/bin/core"), Ok("#!/bin/sh\n".into()));
    drop(f);
    h.http.borrow_mut().insert(
        radixd_config::DEFAULT_HEALTH_URL.into(),
        r#"{"status":"SYNCING"}"#.into(),
    );
    if let Some(v) = running {
        h.http
            .borrow_mut()
            .insert(VERSION_URL.into(), format!(r#"{{"version":"{v}"}}"#));
    }
    h
}

fn apply(h: &FakeHost, words: &[&str]) -> Outcome {
    update_apply("radix-cli", words, Vec::new(), &catalog(Lang::En), h)
}

#[test]
fn the_library_path_s_first_folder_is_found_and_replaced() {
    let env = env_text(OLD);
    assert_eq!(library_dir(&env).map(|(_, d)| d), Some(OLD));
    assert_eq!(with_library(&env, NEW), env_text(NEW));
    assert_eq!(
        library_dir("JAVA_OPTS=-Djava.library.path=/a/b"),
        Some((30, "/a/b"))
    );
    assert_eq!(library_dir("X=1\n"), None);
    assert_eq!(with_library("X=1\n", NEW), "X=1\n");
    let base = |dist, user| release_base(dist, user, &FakeHost::new());
    assert_eq!(base("/srv/radixd/dist/v1.3.0.5/", None), "/srv/radixd");
    // Not a `dist` folder of radixd's, even where root's download would be safe.
    assert_eq!(base("/opt/node/v1", None), "/var/lib/radixd-releases");
    // A node that `import` brought, or one whose folder its user may change: never radixd's
    // state folder, which is that user's too.
    for dist in [
        "/etc/radixdlt/babylon/node/core",
        "core",
        "/srv/radixd/dist/v1",
    ] {
        assert_eq!(base(dist, Some("radixd")), "/var/lib/radixd-releases");
    }
}

#[test]
fn an_update_switches_both_files_and_restarts() {
    let h = host("full", Some("v1.4.0.0"));
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(out.stdout.starts_with("Updated to v1.4.0.0"));
    assert!(out.stdout.contains(OLD));
    assert!(
        h.get(crate::DEFAULT_CONFIG)
            .contains(&format!("dist_dir = \"{NEW}\""))
    );
    assert_eq!(h.get("/env"), env_text(NEW));
    assert!(
        h.ran
            .borrow()
            .contains(&"systemctl restart radixd".to_owned())
    );
}

#[test]
fn a_node_that_does_not_come_back_on_the_new_version_goes_back() {
    let h = host("full", Some("v1.3.0.5"));
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(
        out.stderr.contains("so the node is back on"),
        "{}",
        out.stderr
    );
    assert_eq!(h.get(crate::DEFAULT_CONFIG), toml("full"));
    assert_eq!(h.get("/env"), env_text(OLD));
    let restarts = h
        .ran
        .borrow()
        .iter()
        .filter(|c| *c == "systemctl restart radixd")
        .count();
    assert_eq!(restarts, 2);
}

#[test]
fn a_failed_way_back_says_how_to_put_it_back_by_hand() {
    let h = host("full", None);
    h.http.borrow_mut().clear();
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(
        out.stderr.contains("going back failed too"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains(&format!("dist_dir = {OLD}")));
    let mut ro = host("full", Some("v1.3.0.5"));
    ro.fail_writes = true;
    let out = apply(&ro, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert_eq!(ro.get(crate::DEFAULT_CONFIG), toml("full"));
}

/// An update where these writes fail, each on the given run.
fn with_failed_writes(h: FakeHost, writes: &[(&str, usize)]) -> (FakeHost, Outcome) {
    for (path, run) in writes {
        h.write_fails_at
            .borrow_mut()
            .insert(((*path).to_owned(), *run));
    }
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::CRITICAL);
    (h, out)
}

/// The folders of the native library and of the Java code.
fn versions(h: &FakeHost) -> (String, bool) {
    let library = library_dir(&h.get("/env")).unwrap().1.to_owned();
    (library, h.get(crate::DEFAULT_CONFIG) == toml("full"))
}

#[test]
fn a_second_file_that_cannot_be_written_gives_the_first_one_back() {
    let config = crate::DEFAULT_CONFIG;
    let (h, out) = with_failed_writes(host("full", Some("v1.3.0.5")), &[(config, 1)]);
    assert_eq!(versions(&h), (OLD.to_owned(), true));
    assert!(out.stderr.contains("Nothing was changed"), "{out:?}");
    assert!(!h.ran.borrow().iter().any(|r| r.contains("restart")));
}

#[test]
fn a_first_file_that_cannot_be_given_back_is_told() {
    let config = crate::DEFAULT_CONFIG;
    let writes = [(config, 1), ("/env", 2)];
    let (h, out) = with_failed_writes(host("full", Some("v1.3.0.5")), &writes);
    assert_eq!(versions(&h), (NEW.to_owned(), true));
    assert!(!out.stderr.contains("Nothing was changed"), "{out:?}");
    for says in ["Do not restart", OLD, "/env", config] {
        assert!(out.stderr.contains(says), "{says}: {out:?}");
    }
    assert!(!h.ran.borrow().iter().any(|r| r.contains("restart")));
}

#[test]
fn a_way_back_that_cannot_be_written_leaves_both_files_on_one_version() {
    let config = crate::DEFAULT_CONFIG;
    for failed in ["/env", config] {
        let (h, out) = with_failed_writes(host("full", Some("v1.3.0.5")), &[(failed, 2)]);
        assert_eq!(versions(&h), (NEW.to_owned(), false), "{failed}");
        assert!(out.stderr.contains("going back failed too"), "{out:?}");
        assert!(out.stderr.contains(failed), "{out:?}");
    }
}

#[test]
fn requests_that_must_not_switch_change_nothing() {
    let cases: [(&str, Option<&str>, &[&str], &str); 6] = [
        ("full", Some("v1.4.0.0"), &[], "Usage: update"),
        (
            "full",
            Some("v1.4.0.0"),
            &["v9.9.9.9"],
            "does not carry the checksums of v9.9.9.9",
        ),
        (
            "validator",
            Some("v1.3.0.5"),
            &["v1.4.0.0"],
            "This is a validator",
        ),
        (
            "full",
            Some("v1.5.0.0"),
            &["v1.4.0.0"],
            "older than the running version",
        ),
        ("full", Some("v1.4.0.0"), &["a", "b", "c"], "Usage: update"),
        (
            "full",
            Some("v1.3.0.5"),
            &["v1.4.0.0", "/nothing.toml"],
            "/nothing.toml",
        ),
    ];
    for (kind, running, words, says) in cases {
        let h = host(kind, running);
        let out = apply(&h, words);
        assert_ne!(out.code, exit::OK, "{words:?}");
        assert!(out.stderr.contains(says), "{words:?}: {}", out.stderr);
        assert_eq!(h.get(crate::DEFAULT_CONFIG), toml(kind));
        assert!(h.ran.borrow().is_empty(), "{words:?}");
    }
    // A validator goes ahead with --yes.
    let h = host("validator", Some("v1.4.0.0"));
    assert_eq!(apply(&h, &["--yes", "v1.4.0.0"]).code, exit::OK);
}

#[test]
fn the_same_version_is_not_installed_twice() {
    let h = host("full", Some("v1.4.0.0"));
    h.files.borrow_mut().insert(
        crate::DEFAULT_CONFIG.into(),
        Ok(toml("full").replace(OLD, NEW)),
    );
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::OK);
    assert!(out.stdout.contains("already runs v1.4.0.0"));
}

#[test]
fn a_flag_given_twice_or_unknown_is_a_usage_error() {
    let h = host("full", Some("v1.3.0.5"));
    for words in [
        &["v1.4.0.0", "--yes", "--yes"][..],
        &["v1.4.0.0", "--force"],
        &["--yes"],
    ] {
        let out = apply(&h, words);
        assert_eq!(out.code, exit::USAGE, "{words:?}");
        assert!(out.stderr.contains("update apply"), "{}", out.stderr);
    }
}

#[test]
fn a_library_loaded_from_elsewhere_is_left_alone() {
    for env in [env_text("/opt/fork"), "X=1\n".to_owned()] {
        let h = host("full", Some("v1.3.0.5"));
        h.files.borrow_mut().insert("/env".into(), Ok(env.clone()));
        let out = apply(&h, &["v1.4.0.0"]);
        assert_eq!(out.code, exit::USAGE);
        assert!(out.stderr.contains("native library"), "{}", out.stderr);
        assert_eq!(h.get("/env"), env);
    }
    let h = host("full", Some("v1.3.0.5"));
    h.files.borrow_mut().remove("/env");
    assert_eq!(apply(&h, &["v1.4.0.0"]).code, exit::CRITICAL);
}

#[test]
fn a_release_the_node_s_user_cannot_open_is_not_switched_to() {
    let mut h = host("full", Some("v1.3.0.5"));
    h.commands_succeed = false;
    h.commands.borrow_mut().insert(
        "systemctl show -p User --value radixd".into(),
        "radixd\n".into(),
    );
    let changes = crate::node_user::CHANGES;
    let folders = "/srv/radixd/dist /srv/radixd -- /srv /";
    h.commands.borrow_mut().insert(
        format!("runuser -u radixd -- sh -c {changes} sh {folders}"),
        "no\n".into(),
    );
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("cannot open"), "{}", out.stderr);
    assert_eq!(h.get(crate::DEFAULT_CONFIG), toml("full"));
}

#[test]
fn a_failed_download_switches_nothing() {
    let mut h = host("full", Some("v1.3.0.5"));
    h.commands_succeed = false;
    h.files.borrow_mut().remove(&format!("{NEW}/bin/core"));
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert_eq!(h.get(crate::DEFAULT_CONFIG), toml("full"));
}

#[test]
fn a_java_section_written_inline_is_refused_and_nothing_switches() {
    // Valid TOML that radixd reads, but `dist_dir` cannot change without rewriting the
    // operator's line: neither file is touched and the node is not restarted.
    let inline = format!(
        "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\njava = {{ \
         dist_dir = \"{OLD}\", config_file = \"/n.config\", environment_file = \"/env\" }}\n"
    );
    let h = host("full", Some("v1.4.0.0"));
    h.files
        .borrow_mut()
        .insert(crate::DEFAULT_CONFIG.into(), Ok(inline.clone()));
    let out = apply(&h, &["v1.4.0.0"]);
    assert_eq!(out.code, exit::CRITICAL, "{}", out.stdout);
    let refused = catalog(Lang::En).text(
        "api-config-refused",
        &[("path", Arg::Text(crate::DEFAULT_CONFIG))],
    );
    assert!(out.stderr.contains(&refused), "{}", out.stderr);
    assert_eq!(h.get(crate::DEFAULT_CONFIG), inline);
    assert_eq!(h.get("/env"), env_text(OLD));
    assert!(!h.ran.borrow().iter().any(|r| r.contains("restart")));
}

#[test]
fn a_variable_that_is_not_text_stops_update() {
    let h = host("full", Some("v1.3.0.5"));
    let vars = vec![(OsString::from("RADIXD_X"), OsString::from_vec(vec![0xff]))];
    let out = update_apply(
        "radix-cli",
        &["v1.4.0.0", crate::DEFAULT_CONFIG],
        vars,
        &catalog(Lang::En),
        &h,
    );
    assert_eq!(out.code, exit::CRITICAL);
}

#[test]
fn the_second_node_s_unit_is_the_one_restarted() {
    let h = host("full", Some("v1.4.0.0"));
    let text = h.get(crate::DEFAULT_CONFIG);
    h.files
        .borrow_mut()
        .insert("/etc/radixd/full.toml".into(), Ok(text));
    let out = apply(&h, &["v1.4.0.0", "/etc/radixd/full.toml"]);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(
        h.ran
            .borrow()
            .contains(&"systemctl restart radixd-full".to_owned())
    );
    assert!(
        h.ran
            .borrow()
            .contains(&"systemctl show -p User --value radixd-full".to_owned())
    );
}

#[test]
fn a_release_is_not_put_on_a_network_it_cannot_join() {
    let h = host("full", Some("v1.4.0.0"));
    let stokenet = toml("full").replace("mainnet", "stokenet");
    h.files
        .borrow_mut()
        .insert(crate::DEFAULT_CONFIG.into(), Ok(stokenet.clone()));
    let out = apply(&h, &["v1.3.0.5", "--yes"]);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("cannot join stokenet"), "{out:?}");
    assert_eq!(h.get(crate::DEFAULT_CONFIG), stokenet);
    assert!(h.ran.borrow().is_empty());
}
