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
    h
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
    let h = host(
        "network.id=2\ndb.location=/srv/data\napi.core.bind_address=127.0.0.1\n",
        "JAVA_OPTS=\"-Xmx2g\"\n",
        0o600,
    );
    h.free
        .borrow_mut()
        .insert("/srv/data".into(), 100_000_000_000);
    h.http
        .borrow_mut()
        .insert(HEALTH.into(), r#"{"status":"UP"}"#.into());
    let out = run(&h, Lang::En);
    assert_eq!(out.code, exit::OK, "{}", out.stdout);
    assert!(
        out.stdout.lines().all(|l| l.starts_with("[ok] ")),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("100 GB free"));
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
        "[crítico] Otros pueden leer /srv/environment (permisos 644)",
        "chmod 600 /srv/environment",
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
    for a in ["127.0.0.1", "127.1.2.3", "::1", "[::1]", "localhost"] {
        assert!(is_loopback(a), "{a}");
    }
    for a in ["0.0.0.0", "::", "192.0.2.1", "fd00::1"] {
        assert!(!is_loopback(a), "{a}");
    }
    assert_eq!(disk_finding("/d", None).id, "doctor-disk-unknown");
    assert_eq!(disk_finding("/d", Some(1)).level, Level::Critical);
}
