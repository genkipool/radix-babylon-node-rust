use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, argv, catalog};

/// The unit `babylon-nodecli` writes (`templates/systemd.service.j2`), filled in.
const NODECLI_UNIT: &str = "[Unit]\nDescription=Radix DLT Validator\n\n[Service]\n\
    EnvironmentFile=/etc/radixdlt/node/secrets/environment\nUser=radixdlt\n\
    LimitNOFILE=65536\nWorkingDirectory=/etc/radixdlt/node\n\
    ExecStart=/etc/radixdlt/node/v1.4.0.0/bin/core\nSuccessExitStatus=143\n\n\
    [Install]\nWantedBy=multi-user.target\n";

const VALIDATOR_CONFIG: &str = "network.id=2\nconsensus.validator_address=validator_tdx_2_1x\n\
    db.location=/srv/radixdlt/babylon-ledger\napi.system.port=3334\n\
    api.system.bind_address=0.0.0.0\n";

fn host(files: &[(&str, &str)]) -> FakeHost {
    let h = FakeHost::new();
    for (p, t) in files {
        h.files.borrow_mut().insert((*p).into(), Ok((*t).into()));
    }
    h
}

#[test]
fn a_babylon_nodecli_unit_becomes_a_radixd_toml_that_radixd_accepts() {
    let h = host(&[
        ("/etc/systemd/system/radixdlt-node.service", NODECLI_UNIT),
        ("/etc/radixdlt/node/default.config", VALIDATOR_CONFIG),
    ]);
    let c = catalog(Lang::En);
    let out = crate::run(argv(&["b", "import"]), vec![], &c, &h);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    for line in [
        "network = \"stokenet\"",
        "node_type = \"validator\"",
        "dist_dir = \"/etc/radixdlt/node/v1.4.0.0\"",
        "config_file = \"/etc/radixdlt/node/default.config\"",
        "environment_file = \"/etc/radixdlt/node/secrets/environment\"",
        "working_dir = \"/etc/radixdlt/node\"",
        "health_url = \"http://127.0.0.1:3334/system/health\"",
        "class_data_archive = \"/var/lib/radixd/classes.jsa\"",
    ] {
        assert!(out.stdout.lines().any(|l| l == line), "missing {line}");
    }
    // The steps, as comments, stop the old service before the new one starts.
    assert!(out.stdout.contains(
        "#   sudo systemctl disable --now radixdlt-node.service && sudo systemctl enable --now radixd"
    ));
    assert!(out.stdout.contains("--user=radixdlt"));
    let checked = radixd_config::check(&out.stdout, []).unwrap();
    assert!(checked.config.java.working_dir.is_some());
}

#[test]
fn a_unit_with_a_config_argument_and_its_dist_as_working_directory() {
    let unit = "[Service]\nEnvironmentFile=-/srv/env\nUser=divi\n\
        WorkingDirectory=/opt/node/core\n\
        ExecStart=/opt/node/core/bin/core -config=/srv/mainnet.config\n";
    let h = host(&[
        ("/u.service", unit),
        (
            "/srv/mainnet.config",
            "network.id=1\napi.system.bind_address=192.0.2.4\n",
        ),
    ]);
    let out = crate::run(
        argv(&["b", "import", "--unit=/u.service"]),
        vec![],
        &catalog(Lang::Es),
        &h,
    );
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(out.stdout.contains("node_type = \"full\""));
    assert!(out.stdout.contains("environment_file = \"/srv/env\""));
    assert!(
        !out.stdout.contains("working_dir"),
        "the dist is already the default"
    );
    assert!(out.stdout.contains("http://192.0.2.4:3334/system/health"));
    assert!(out.stdout.starts_with("# "));
}

#[test]
fn the_config_argument_is_relative_to_the_working_directory() {
    let u = OldUnit {
        config_arg: Some("node.config".into()),
        working_dir: Some("/w/".into()),
        ..OldUnit::default()
    };
    assert_eq!(u.node_config_path().unwrap(), "/w/node.config");
    let none = OldUnit {
        config_arg: Some("node.config".into()),
        ..OldUnit::default()
    };
    assert_eq!(none.node_config_path(), Err(ImportError::NoNodeConfig));
}

#[test]
fn units_radixd_cannot_take_over_are_refused_with_their_reason() {
    for (unit, err) in [
        ("[Service]\nUser=x\n", ImportError::NoExecStart),
        (
            "[Service]\nExecStart=/usr/bin/java -jar x\n",
            ImportError::NotTheJavaNode,
        ),
        (
            "[Service]\nExecStart=/d/bin/core\nEnvironment=A=1\n",
            ImportError::InlineEnvironment,
        ),
        (
            "[Service]\nEnvironmentFile=/a\nEnvironmentFile=/b\nExecStart=/d/bin/core\n",
            ImportError::SeveralEnvironmentFiles,
        ),
        // Keys outside [Service] are not the service's.
        ("[Unit]\nExecStart=/d/bin/core\n", ImportError::NoExecStart),
    ] {
        assert_eq!(parse_unit(unit), Err(err));
    }
    let comments = "[Service]\n# ExecStart=/x\n; User=y\nExecStart=-/d/bin/core\nno equals\n";
    assert_eq!(parse_unit(comments).unwrap().program, "/d/bin/core");
}

#[test]
fn every_refusal_has_its_sentence_and_names_the_file() {
    let c = catalog(Lang::Es);
    // No unit at all.
    let out = crate::run(argv(&["b", "import"]), vec![], &c, &FakeHost::new());
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("--unit="), "{}", out.stderr);
    // A unit given but missing.
    let out = crate::run(
        argv(&["b", "import", "--unit=/nope"]),
        vec![],
        &c,
        &FakeHost::new(),
    );
    assert!(out.stderr.contains("/nope"));
    // A unit that is not the node's.
    let h = host(&[("/u", "[Service]\nExecStart=/bin/true\n")]);
    let out = crate::run(argv(&["b", "import", "--unit=/u"]), vec![], &c, &h);
    assert!(out.stderr.contains("/u"));
    // No way to find the node's .config.
    let h = host(&[("/u", "[Service]\nExecStart=/d/bin/core\n")]);
    assert_eq!(
        crate::run(argv(&["b", "import", "--unit=/u"]), vec![], &c, &h).code,
        exit::CRITICAL
    );
    // The .config is missing.
    let h = host(&[("/u", "[Service]\nExecStart=/d/bin/core -config=/n.config\n")]);
    let out = crate::run(argv(&["b", "import", "--unit=/u"]), vec![], &c, &h);
    assert!(out.stderr.contains("/n.config"));
    // A network radixd does not know.
    let h = host(&[
        ("/u", "[Service]\nExecStart=/d/bin/core -config=/n.config\n"),
        ("/n.config", "network.id=7\n"),
    ]);
    let out = crate::run(argv(&["b", "import", "--unit=/u"]), vec![], &c, &h);
    assert!(out.stderr.contains("/n.config"));
    for e in [
        ImportError::NoUnit,
        ImportError::NoExecStart,
        ImportError::NotTheJavaNode,
        ImportError::NoNodeConfig,
        ImportError::InlineEnvironment,
        ImportError::SeveralEnvironmentFiles,
        ImportError::UnknownNetwork,
    ] {
        for lang in [Lang::En, Lang::Es] {
            let text =
                catalog(lang).text(e.message_id(), &[("path", radixd_i18n::Arg::Text("/p"))]);
            assert!(!text.contains("import-"), "{text}");
        }
    }
}

#[test]
fn a_unit_without_a_user_runs_as_root() {
    let h = host(&[
        ("/u", "[Service]\nExecStart=/d/bin/core -config=/n.config\n"),
        ("/n.config", "network.id=2\n"),
    ]);
    let out = crate::run(
        argv(&["b", "import", "--unit=/u"]),
        vec![],
        &catalog(Lang::En),
        &h,
    );
    assert!(out.stdout.contains("--user=root"));
}

#[test]
fn paths_are_quoted_as_toml_strings() {
    assert_eq!(quoted("/a \"b\"\\c\u{7}"), "\"/a \\\"b\\\"\\\\c\\u0007\"");
}

#[path = "import_pair_tests.rs"]
mod pair;
