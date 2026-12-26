use std::os::unix::process::ExitStatusExt as _;

use super::*;

const FILE: &str = "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n";

/// Hands `test` a runner whose node is `child`.
fn with_runner(child: Option<Child>, test: impl FnOnce(&mut Runner<'_>)) {
    let dir = tempfile::tempdir().unwrap();
    let launch = Launch {
        program: "/nowhere/bin/core".into(),
        args: Vec::new(),
        cwd: "/".into(),
        env: Vec::new(),
        health_url: "http://127.0.0.1:9/system/health".into(),
        stop_grace_ms: 1000,
    };
    let catalog = Catalog::new(radixd_i18n::Lang::En).unwrap();
    let config = radixd_config::check(FILE, Vec::new()).unwrap().config;
    let socket = dir.path().join("admin.sock");
    test(&mut Runner {
        launch: &launch,
        catalog: &catalog,
        index: crate::index_keep::Index::start(&config, None, &catalog),
        agent: ureq::Agent::new_with_defaults(),
        supervisor: Supervisor::new(Policy::default()),
        child,
        forced: false,
        epoch: Instant::now(),
        next_probe: 0,
        last_probe: None,
        answered: false,
        held: false,
        failed_start: None,
        admin: crate::admin_server::AdminServer::bind(socket.to_str().unwrap()).unwrap(),
        metrics: Arc::default(),
        path: "",
        started: config.clone(),
        current: config,
        pending_restart: Vec::new(),
        health_url: launch.health_url.clone(),
    });
}

#[test]
fn a_node_that_hangs_is_asked_to_stop_and_radixd_goes_on() {
    let node = std::process::Command::new("sleep").arg("60").spawn();
    with_runner(Some(node.unwrap()), |runner| {
        assert!(!runner.act(Action::StopHung, 1));
        let status = runner.child.as_mut().unwrap().wait().unwrap();
        assert_eq!(status.signal(), Some(15));
    });
}

/// The supervisor asks for the kill at every tick until the process is gone, which may take long.
#[test]
fn a_node_is_killed_and_told_so_only_once() {
    let node = std::process::Command::new("sleep").arg("60").spawn();
    with_runner(Some(node.unwrap()), |runner| {
        assert!(runner.kill());
        assert!(!runner.kill());
        let status = runner.child.as_mut().unwrap().wait().unwrap();
        assert_eq!(status.signal(), Some(9));
    });
}

/// Between two starts there is no process to signal.
#[test]
fn a_stop_with_no_node_running_signals_nobody() {
    with_runner(None, |runner| {
        assert!(!runner.act(Action::Stop, 1));
        assert!(runner.child.is_none());
    });
}

/// Somebody else changed the file meanwhile, or it is a link: told as that, not by the
/// system's name for it.
#[test]
fn a_configuration_file_that_is_not_replaced_is_told_why() {
    use std::io::{Error, ErrorKind};
    with_runner(None, |runner| {
        let changed = runner.unwritten(&ErrorKind::InvalidData.into());
        let link = runner.unwritten(&ErrorKind::InvalidInput.into());
        assert_eq!(changed, runner.catalog.text("admin-reason-changed", &[]));
        assert_eq!(link, runner.catalog.text("admin-reason-link", &[]));
        assert_eq!(runner.unwritten(&Error::other("disk full")), "disk full");
    });
}
