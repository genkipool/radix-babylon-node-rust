use super::{UnitSpec, unit};

#[test]
fn the_unit_runs_radixd_with_an_orderly_stop_and_hardening() {
    let text = unit(&UnitSpec {
        binary: "/usr/local/bin/radixd",
        config: "/etc/radixd/radixd.toml",
        user: "radixd",
        stop_grace_seconds: 60,
    });
    for line in [
        "ExecStart=/usr/local/bin/radixd run /etc/radixd/radixd.toml",
        "User=radixd",
        "KillMode=mixed",
        "TimeoutStopSec=90",
        "RuntimeDirectory=radixd",
        "NoNewPrivileges=true",
        "ProtectSystem=full",
    ] {
        assert!(text.lines().any(|l| l == line), "missing {line}");
    }
    assert!(
        !text.contains("MemoryDenyWriteExecute"),
        "the JVM needs executable mappings"
    );
}

#[test]
fn systemd_unit_takes_the_grace_from_the_configuration_and_the_user_from_the_environment() {
    use crate::tests::{FakeHost, argv, catalog};
    use crate::{exit, run};
    let host = FakeHost::of(
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\nstop_grace_seconds = 120\n",
    );
    let c = catalog(radixd_i18n::Lang::En);
    let out = run(
        argv(&["b", "systemd", "unit", "--user=divi", "/f"]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(out.code, exit::OK);
    assert!(out.stdout.contains("TimeoutStopSec=150") && out.stdout.contains("User=divi"));
    assert!(
        out.stdout
            .contains("ExecStart=/usr/local/bin/radixd run /f")
    );
    let out = run(
        argv(&["b", "systemd", "unit", "/missing"]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(out.code, exit::CRITICAL);
    let out = run(argv(&["b", "systemd", "unit"]), vec![], &c, &host);
    assert_eq!(out.code, exit::CRITICAL);
    for bad in [
        &["b", "systemd", "unit", "--user="][..],
        &["b", "systemd", "unit", "a", "b"],
    ] {
        assert_eq!(
            run(argv(bad), vec![], &c, &host).code,
            exit::USAGE,
            "{bad:?}"
        );
    }
}
