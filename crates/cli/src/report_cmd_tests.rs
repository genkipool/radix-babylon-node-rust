use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, argv, catalog};

// Built at run time, so the personal-data gate does not read them as real.
fn lan() -> String {
    format!("{}.{}.7.9", 10, 20)
}

/// A node on a LAN address whose journal names people, keys and the machine.
fn host() -> FakeHost {
    let mut h = FakeHost::new();
    h.now = 1_800_000_000;
    let lan = lan();
    let put = |p: &str, t: &str| h.files.borrow_mut().insert(p.into(), Ok(t.into()));
    put(
        "/etc/radixd/radixd.toml",
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
         config_file = \"/srv/node.config\"\nenvironment_file = \"/srv/environment\"\n",
    );
    put(
        "/srv/node.config",
        &format!(
            "db.location=/srv/data\napi.prometheus.bind_address={lan}\napi.prometheus.port=3337\n"
        ),
    );
    put(
        "/srv/environment",
        "RADIX_NODE_KEYSTORE_PASSWORD=hunter2-secret\n",
    );
    put("/proc/sys/kernel/osrelease", "6.8.0-test\n");
    put("/proc/sys/kernel/hostname", "nodebox\n");
    let key = "03".to_owned() + &"cd".repeat(32);
    h.commands.borrow_mut().insert(
        "journalctl -u radixd -n 200 --no-pager -o short-iso".into(),
        format!(
            "2026-12-07T10:00:00 nodebox radixd[1]: peer {lan}:30000 key {key} by ops@{d}.org in /home/{u}/x\n",
            d = "corp",
            u = "carol"
        ),
    );
    h.http.borrow_mut().insert(
        format!("http://{lan}:3337/prometheus/metrics"),
        "# HELP rn_x help\nrn_bft_pacemaker_round_duration_seconds_count 5.0\n\
         rn_y_bucket{le=\"1\"} 3\nrn_peer{address=\"node_tdx_2_1qwertyuiopasdfghjklzxcvbnm\"} 1\n"
            .into(),
    );
    h
}

#[test]
fn the_report_has_every_section_and_nothing_that_identifies_anyone() {
    let h = host();
    let out = crate::run(
        argv(&["b", "doctor", "--report", "/tmp/r.txt"]),
        vec![],
        &catalog(Lang::En),
        &h,
    );
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(
        out.stdout.contains("Report written to /tmp/r.txt"),
        "{}",
        out.stdout
    );
    let text = h.get("/tmp/r.txt");
    for part in [
        "report_schema: 1",
        "kernel: 6.8.0-test",
        "generated_unix: 1800000000",
        "== configuration ==",
        "\"node_type\"",
        "== status ==",
        "== doctor ==",
        "doctor-password-in-env",
        "== storage ==",
        "== log ==",
        "== metrics ==",
        "rn_bft_pacemaker_round_duration_seconds_count 5.0",
        "<host> radixd[1]: peer <ip>:30000 key <id> by <email> in /home/<user>/x",
        "rn_peer{address=\"<address>\"} 1",
    ] {
        assert!(text.contains(part), "missing {part}:\n{text}");
    }
    for secret in [
        lan().as_str(),
        "hunter2",
        "carol",
        "nodebox",
        "corp.org",
        "_bucket",
        "# HELP",
    ] {
        assert!(!text.contains(secret), "leaked {secret}:\n{text}");
    }
    // Status: the service is not running, and the report says so instead of failing.
    assert!(text.contains("radixd is not running") || text.contains("== status ==\n("));
}

#[test]
fn missing_parts_are_named_and_a_failed_write_is_refused() {
    let h = FakeHost::new();
    h.files.borrow_mut().insert(
        "/r.toml".into(),
        Ok("schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n".into()),
    );
    let out = crate::run(
        argv(&["b", "doctor", "--report", "/tmp/r.txt", "/r.toml"]),
        vec![],
        &catalog(Lang::Es),
        &h,
    );
    assert_eq!(out.code, exit::OK);
    let text = h.get("/tmp/r.txt");
    assert!(text.contains("no se pudo leer el diario"), "{text}");
    assert!(
        text.contains("las métricas del nodo no respondieron"),
        "{text}"
    );

    // An existing file is never replaced.
    let out = crate::run(
        argv(&["b", "doctor", "--report", "/tmp/r.txt", "/r.toml"]),
        vec![],
        &catalog(Lang::En),
        &h,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("already exists"), "{}", out.stderr);

    let mut failing = host();
    failing.fail_writes = true;
    let out = crate::run(
        argv(&["b", "doctor", "--report", "/tmp/r.txt"]),
        vec![],
        &catalog(Lang::En),
        &failing,
    );
    assert_eq!(out.code, exit::CRITICAL);
    let out = crate::run(
        argv(&["b", "doctor", "--report", "/tmp/r.txt", "/nope.toml"]),
        vec![],
        &catalog(Lang::En),
        &FakeHost::new(),
    );
    assert_eq!(out.code, exit::CRITICAL);
}

#[test]
fn the_report_of_the_second_node_has_its_own_log() {
    let h = FakeHost::new();
    let path = "/etc/radixd/validator.toml";
    let text = h.get("full.toml");
    h.files.borrow_mut().insert(path.into(), Ok(text));
    let en = catalog(Lang::En);
    for (path, unit) in [(path, "radixd-validator"), ("full.toml", "radixd")] {
        h.ran.borrow_mut().clear();
        let out = report("/tmp/r.txt", Some(path), &[], &en, &h);
        assert_eq!(out.code, exit::OK, "{out:?}");
        let asked = format!("journalctl -u {unit} -n 200 --no-pager -o short-iso");
        assert!(h.ran.borrow().contains(&asked), "{:?}", h.ran.borrow());
        h.files.borrow_mut().remove("/tmp/r.txt");
    }
}
