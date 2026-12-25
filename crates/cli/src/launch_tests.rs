use radixd_i18n::Lang;

use crate::launch::{add_keystore_password, add_keystore_password_file};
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
    for e in [
        WriteError::PermissionDenied,
        WriteError::Redirected,
        WriteError::Changed,
        WriteError::Other,
    ] {
        let text = c.text(e.message_id(), &[("path", radixd_i18n::Arg::Text("f"))]);
        assert!(!text.starts_with("write-"), "{text}");
    }
}

#[test]
fn the_keystore_password_comes_from_one_place_only() {
    let text = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
        dist_dir = \"/d\"\nconfig_file = \"/c\"\n";
    let config = radixd_config::check(text, []).unwrap().config;
    let mut launch = plan_launch(&config, Some("JAVA_OPTS=\"-Xmx2g\"\n")).unwrap();
    add_keystore_password(&mut launch, "s3cret\n", false).unwrap();
    assert_eq!(
        launch.env.last().unwrap(),
        &(KEYSTORE_PASSWORD_VAR.to_owned(), "s3cret".to_owned())
    );
    for (credential, password) in [("a\r\n", "a"), ("a", "a"), ("a\n\n", "a\n")] {
        let mut l = plan_launch(&config, None).unwrap();
        add_keystore_password(&mut l, credential, false).unwrap();
        assert_eq!(l.env[0].1, password);
    }
    // Still in the environment file, or in radixd's own environment: refused.
    let mut twice = plan_launch(&config, Some("RADIX_NODE_KEYSTORE_PASSWORD=old\n")).unwrap();
    assert_eq!(
        add_keystore_password(&mut twice, "new", false),
        Err(LaunchError::PasswordTwice)
    );
    let mut inherited = plan_launch(&config, None).unwrap();
    assert_eq!(
        add_keystore_password(&mut inherited, "new", true),
        Err(LaunchError::PasswordTwice)
    );
    for lang in [Lang::En, Lang::Es] {
        let text = launch_refusal("/r.toml", &LaunchError::PasswordTwice, &catalog(lang));
        assert!(text.contains("RADIX_NODE_KEYSTORE_PASSWORD") && text.contains("/r.toml"));
    }
}

#[test]
fn a_node_that_reads_the_file_gets_its_path_and_never_the_password() {
    let config = || {
        let text = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
            dist_dir = \"/d\"\nconfig_file = \"/c\"\nkeystore_password_file = true\n";
        radixd_config::check(text, []).unwrap().config
    };
    assert_eq!(config().java.keystore_password_file, Some(true));
    let mut launch = plan_launch(&config(), None).unwrap();
    add_keystore_password_file(
        &mut launch,
        "/run/credentials/radixd.service/keystore-password",
        false,
    )
    .unwrap();
    assert_eq!(
        launch.env.last().unwrap(),
        &(
            KEYSTORE_PASSWORD_FILE_VAR.to_owned(),
            "/run/credentials/radixd.service/keystore-password".to_owned()
        )
    );
    assert!(!launch.env.iter().any(|(k, _)| k == KEYSTORE_PASSWORD_VAR));
    for taken in [KEYSTORE_PASSWORD_VAR, KEYSTORE_PASSWORD_FILE_VAR] {
        let mut twice = plan_launch(&config(), Some(&format!("{taken}=x\n"))).unwrap();
        assert_eq!(
            add_keystore_password_file(&mut twice, "/f", false),
            Err(LaunchError::PasswordTwice)
        );
    }
    let mut inherited = plan_launch(&config(), None).unwrap();
    assert_eq!(
        add_keystore_password_file(&mut inherited, "/f", true),
        Err(LaunchError::PasswordTwice)
    );
}
