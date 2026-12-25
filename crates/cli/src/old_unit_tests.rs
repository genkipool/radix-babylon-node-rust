use super::*;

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
