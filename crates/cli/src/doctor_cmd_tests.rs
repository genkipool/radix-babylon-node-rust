use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, argv, catalog};

const HEALTH: &str = "http://127.0.0.1:3334/system/health";

/// An installation with the given node `.config` and environment file.
fn host(node_config: &str, env: &str, env_mode: u32) -> FakeHost {
    let h = FakeHost::new();
    let put = |p: &str, t: &str| h.files.borrow_mut().insert(p.into(), Ok(t.into()));
    put(
        "/etc/radixd/radixd.toml",
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
         config_file = \"/srv/node.config\"\nenvironment_file = \"/srv/environment\"\n",
    );
    put("/srv/node.config", node_config);
    put("/srv/environment", env);
    h.modes
        .borrow_mut()
        .insert("/srv/environment".into(), env_mode);
    // A sound machine: memory to spare, clock synchronised, P2P port 30000 (7530) listening,
    // and a running node (process 42) allowed 65536 files.
    put(
        "/proc/meminfo",
        "MemTotal: 16000000 kB\nMemAvailable: 8000000 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
    );
    put(
        "/proc/net/tcp",
        "  sl  local_address rem_address   st\n   0: 00000000:7530 00000000:0000 0A\n",
    );
    put(
        "/proc/42/limits",
        "Max open files            65536                65536                files\n",
    );
    h.commands.borrow_mut().insert(
        "timedatectl show -p NTPSynchronized --value".into(),
        "yes\n".into(),
    );
    h
}

/// The service's status answer for a node running as process 42.
fn running_42() -> String {
    r#"{"schema":1,"version":"0","phase":"running","health":"up","pid":42,"restarts":0,"uptime_seconds":1}"#.into()
}

fn run(h: &FakeHost, lang: Lang) -> Outcome {
    crate::run(
        argv(&["b", "doctor", "/etc/radixd/radixd.toml"]),
        vec![],
        &catalog(lang),
        h,
    )
}

#[test]
fn a_healthy_installation_is_all_ok() {
    let mut h = host(
        "network.id=2\ndb.location=/srv/data\napi.core.bind_address=127.0.0.1\n",
        "JAVA_OPTS=\"-Xmx2g\"\n",
        0o600,
    );
    h.answer = Ok(running_42());
    h.free
        .borrow_mut()
        .insert("/srv/data".into(), 100_000_000_000);
    // The node's database is there, so the empty index will be seeded from it.
    h.files.borrow_mut().insert(
        "/srv/data/state_manager/CURRENT".into(),
        Ok("MANIFEST-000001\n".into()),
    );
    h.http
        .borrow_mut()
        .insert(HEALTH.into(), r#"{"status":"UP"}"#.into());
    let out = run(&h, Lang::En);
    // A build without the index warns that a full node's index is missing, and only that.
    let (code, index) = if cfg!(feature = "index") {
        (
            exit::OK,
            "seed it from the node's database (/srv/data/state_manager)",
        )
    } else {
        (
            exit::WARNING,
            "[warning] [index] enabled is set, but this radixd was built",
        )
    };
    assert_eq!(out.code, code, "{}", out.stdout);
    assert!(
        out.stdout
            .lines()
            .all(|l| l.starts_with("[ok] ") || l.starts_with(&index[..9])),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("100 GB free"));
    for text in [
        "clock is synchronised",
        "P2P port 30000",
        "open 65536 files",
        "15.2 GiB in all",
        index,
    ] {
        assert!(out.stdout.contains(text), "missing {text}:\n{}", out.stdout);
    }
}

#[test]
fn json_lists_every_finding_with_its_level_id_and_sentence() {
    let mut h = host(
        "network.p2p.listen_port=30001\ndb.location=/srv/data\n",
        "",
        0o600,
    );
    h.answer = Ok(running_42());
    h.http
        .borrow_mut()
        .insert(HEALTH.into(), r#"{"status":"UP"}"#.into());
    h.files.borrow_mut().insert(
        "/proc/42/limits".into(),
        Ok("Max open files            1024                 4096                 files\n".into()),
    );
    let out = crate::run(
        argv(&["b", "doctor", "--json", "/etc/radixd/radixd.toml"]),
        vec![],
        &catalog(Lang::Es),
        &h,
    );
    assert_eq!(out.code, exit::WARNING, "{}", out.stdout);
    let doc: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(doc["worst"], "warning");
    let items = doc["findings"].as_array().unwrap();
    let by_id = |id: &str| items.iter().find(|f| f["id"] == id).cloned().unwrap();
    assert_eq!(by_id("doctor-p2p-closed")["args"]["port"], "30001");
    assert_eq!(by_id("doctor-files-low")["level"], "warning");
    assert!(
        by_id("doctor-files-low")["message"]
            .as_str()
            .unwrap()
            .contains("LimitNOFILE=65536")
    );
    // With the default path too; nothing that does not answer is probed for P2P or files.
    let quiet = host("", "", 0o600);
    let out = crate::run(
        argv(&["b", "doctor", "--json"]),
        vec![],
        &catalog(Lang::En),
        &quiet,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert!(!out.stdout.contains("doctor-p2p") && !out.stdout.contains("doctor-files"));
}

#[test]
fn problems_are_named_with_their_fix_and_the_worst_sets_the_exit() {
    let h = host(
        "db.location=/srv/data\napi.core.bind_address=0.0.0.0\napi.system.bind_address=192.0.2.4\n",
        "RADIX_NODE_KEYSTORE_PASSWORD=x\n",
        0o644,
    );
    h.free
        .borrow_mut()
        .insert("/srv/data".into(), 12_000_000_000);
    h.http
        .borrow_mut()
        .insert(HEALTH.into(), r#"{"status":"SYNCING"}"#.into());
    let out = run(&h, Lang::Es);
    assert_eq!(out.code, exit::CRITICAL, "{}", out.stdout);
    for text in [
        "[aviso] La API core escucha en 0.0.0.0",
        "[aviso] La API system escucha en 192.0.2.4",
        "[crítico] Cualquiera en esta máquina puede leer /srv/environment (permisos 644)",
        "chmod o-rwx /srv/environment",
        "[aviso] /srv/environment guarda la contraseña del keystore en texto claro",
        "[aviso] Solo quedan 12 GB libres",
        "[aviso] El nodo responde, pero su salud es SYNCING",
    ] {
        assert!(out.stdout.contains(text), "missing {text}:\n{}", out.stdout);
    }
    assert!(
        !out.stdout.contains("RADIX_NODE_KEYSTORE_PASSWORD=x"),
        "never prints the secret"
    );
}

#[test]
fn warnings_alone_exit_one() {
    let h = host("db.location=/srv/data\n", "", 0o600);
    h.free
        .borrow_mut()
        .insert("/srv/data".into(), 15_000_000_000);
    h.http
        .borrow_mut()
        .insert(HEALTH.into(), r#"{"status":"UP"}"#.into());
    assert_eq!(run(&h, Lang::En).code, exit::WARNING);
}

#[test]
fn a_node_that_does_not_answer_or_a_missing_config_is_critical() {
    let h = host("", "", 0o600);
    let out = run(&h, Lang::En);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(
        out.stdout
            .contains("does not answer its health check at http://127.0.0.1:3334/system/health")
    );

    let missing = FakeHost::new();
    missing.files.borrow_mut().insert(
        "/r.toml".into(),
        Ok(
            "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
            config_file = \"/gone.config\"\nenvironment_file = \"/gone.env\"\n"
                .into(),
        ),
    );
    let out = crate::run(
        argv(&["b", "doctor", "/r.toml"]),
        vec![],
        &catalog(Lang::En),
        &missing,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stdout.contains("/gone.config") && out.stdout.contains("/gone.env"));

    let unset = FakeHost::of("schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n");
    let out = crate::run(
        argv(&["b", "doctor", "/f"]),
        vec![],
        &catalog(Lang::Es),
        &unset,
    );
    assert!(
        out.stdout
            .contains("[crítico] /f no indica el .config del nodo"),
        "{}",
        out.stdout
    );
    // The configuration itself cannot be read: its own refusal.
    let out = crate::run(
        argv(&["b", "doctor", "/nope.toml"]),
        vec![],
        &catalog(Lang::En),
        &FakeHost::new(),
    );
    assert_eq!(out.code, exit::CRITICAL);
}

#[test]
fn loopback_is_recognised_in_its_spellings() {
    for a in [
        "127.0.0.1",
        "127.1.2.3",
        "::1",
        "[::1]",
        "localhost",
        "0:0:0:0:0:0:0:1",
    ] {
        assert!(is_local_host(a), "{a}");
    }
    for a in [
        "0.0.0.0",
        "::",
        "192.0.2.1",
        "fd00::1",
        "127.example",
        "localhost.example",
    ] {
        assert!(!is_local_host(a), "{a}");
    }
    assert_eq!(disk_finding("/d", None).id, "doctor-disk-unknown");
    assert_eq!(disk_finding("/d", Some(1)).level, Level::Critical);
}

#[test]
fn a_node_that_answers_is_never_called_unreachable() {
    let level = |body: Option<&str>| {
        let f = health_finding(HEALTH, body);
        (f.level, f.id)
    };
    assert_eq!(level(None), (Level::Critical, "doctor-health-unreachable"));
    assert_eq!(
        level(Some(r#"{"status":"UP"}"#)),
        (Level::Ok, "doctor-health-up")
    );
    assert_eq!(
        level(Some(r#"{"status":"SYNCING"}"#)),
        (Level::Warning, "doctor-health-other")
    );
    // The supervisor counts these as answered (Health::Unknown), and so does doctor.
    for body in ["<html>proxy</html>", "", "{}", r#"{"status":1}"#] {
        assert_eq!(
            level(Some(body)),
            (Level::Warning, "doctor-health-unreadable"),
            "{body:?}"
        );
        assert_eq!(
            radixd_supervisor::parse_health(body),
            radixd_supervisor::Health::Unknown
        );
    }
}

#[test]
fn free_space_is_judged_at_5_and_20_gb() {
    let level = |free| disk_finding("/d", Some(free)).level;
    assert_eq!(level(4_999_999_999), Level::Critical);
    assert_eq!(level(5_000_000_000), Level::Warning);
    assert_eq!(level(19_999_999_999), Level::Warning);
    assert_eq!(level(20_000_000_000), Level::Ok);
}

/// Without inbound peers, a mainnet node is warned; a Stokenet one, where they are few, is not.
#[test]
fn only_a_mainnet_node_is_warned_that_no_peer_reaches_it() {
    for (network, warned) in [(1, true), (2, false)] {
        let h = host(&format!("network.id={network}\n"), "", 0o600);
        let mut http = h.http.borrow_mut();
        http.insert(HEALTH.into(), r#"{"status":"UP"}"#.into());
        http.insert(
            crate::node_config::read_properties("").system_peers_url(),
            r#"{"peers":[{"channels":[{"type":"OUT"}]}]}"#.into(),
        );
        drop(http);
        let out = run(&h, Lang::En);
        let line = out.stdout.lines().find(|l| l.contains("outgoing"));
        assert_eq!(
            line.map(|l| l.starts_with("[warning]")),
            Some(warned),
            "{network}: {}",
            out.stdout
        );
    }
}
