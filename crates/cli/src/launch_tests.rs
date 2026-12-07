use radixd_i18n::Lang;

use crate::tests::catalog;
use crate::*;

#[test]
fn a_launch_is_worked_out_from_the_java_section_and_its_environment_file() {
    let text = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
        dist_dir = \"/opt/node/\"\nconfig_file = \"/srv/node.config\"\nstop_grace_seconds = 30\n";
    let config = radixd_config::check(text, []).unwrap().config;
    let launch = plan_launch(&config, Some("JAVA_OPTS=\"-Xmx2g\"\n")).unwrap();
    assert_eq!(launch.program, "/opt/node/bin/core");
    assert_eq!(launch.args, ["-config=/srv/node.config"]);
    assert_eq!(launch.cwd, "/opt/node/");
    assert_eq!(launch.env, [("JAVA_OPTS".to_owned(), "-Xmx2g".to_owned())]);
    assert_eq!(launch.health_url, radixd_config::DEFAULT_HEALTH_URL);
    assert_eq!(launch.stop_grace_ms, 30_000);
    assert_eq!(plan_launch(&config, None).unwrap().env, []);
    let elsewhere = radixd_config::check(&format!("{text}working_dir = \"/srv/node\"\n"), [])
        .unwrap()
        .config;
    assert_eq!(plan_launch(&elsewhere, None).unwrap().cwd, "/srv/node");
    assert_eq!(
        plan_launch(&config, Some("ok=1\nbroken\n")),
        Err(LaunchError::EnvFile { line: 2 })
    );
}

#[test]
fn a_launch_without_paths_is_refused_in_the_reader_s_language() {
    let base = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
    let none = radixd_config::check(base, []).unwrap().config;
    assert_eq!(plan_launch(&none, None), Err(LaunchError::NoDistDir));
    let dist_only = radixd_config::check(&format!("{base}[java]\ndist_dir = \"/d\"\n"), [])
        .unwrap()
        .config;
    assert_eq!(
        plan_launch(&dist_only, None),
        Err(LaunchError::NoConfigFile)
    );
    let es = catalog(Lang::Es);
    for (e, words) in [
        (LaunchError::NoDistDir, "dist_dir"),
        (LaunchError::NoConfigFile, "config_file"),
        (LaunchError::EnvFile { line: 3 }, "línea 3"),
    ] {
        let text = launch_refusal("r.toml", &e, &es);
        assert!(text.contains(words) && !text.starts_with("run-"), "{text}");
    }
}

#[test]
fn write_errors_have_their_own_sentences() {
    let c = catalog(Lang::En);
    for e in [WriteError::PermissionDenied, WriteError::Other] {
        let text = c.text(e.message_id(), &[("path", radixd_i18n::Arg::Text("f"))]);
        assert!(!text.starts_with("write-"), "{text}");
    }
}
