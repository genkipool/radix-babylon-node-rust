use std::os::unix::process::ExitStatusExt as _;

use radix_babylon_node_rust::admin_actions::Caller;
use radixd_admin_core::Request;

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
    let path = dir.path().join("radixd.toml");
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
        silent_at: None,
        held: false,
        failed_start: None,
        admin: crate::admin_server::AdminServer::bind(socket.to_str().unwrap()).unwrap(),
        metrics: Arc::default(),
        path: path.to_str().unwrap(),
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

/// A node that never tells its health is told once more when it has run for long, and only then.
#[test]
fn a_node_that_never_tells_its_health_is_told_once_after_a_while() {
    with_runner(None, |runner| {
        let due = service_rules::SILENT_MS;
        runner.silent_at = Some(due);
        runner.tell_silence(&Probed::Status(404), due - 1);
        assert_eq!(runner.silent_at, Some(due));
        runner.tell_silence(&Probed::Status(404), due);
        assert_eq!(runner.silent_at, None);
        runner.tell_silence(&Probed::Nothing("refused".into()), due + 1);
        runner.silent_at = Some(due);
        runner.tell_silence(&Probed::Nothing("refused".into()), due);
        assert_eq!(runner.silent_at, None);
        // Told at the very end: there is nothing to say.
        runner.silent_at = Some(due);
        runner.tell_silence(&Probed::Health(radixd_supervisor::Health::Up), due);
        assert_eq!(runner.silent_at, None);
        // One that has told it is not silent, however long ago.
        runner.silent_at = Some(due);
        runner.answered = true;
        runner.tell_silence(&Probed::Nothing("refused".into()), due);
        assert_eq!(runner.silent_at, Some(due));
    });
}

/// The operator asked for the start and waits for how it ends, the same as the last one or not.
#[test]
fn a_start_asked_for_tells_its_failure_again() {
    with_runner(None, |runner| {
        runner.start(0);
        let told = runner.failed_start.clone();
        assert!(matches!(told, Some((_, 0))));
        runner.start(1);
        assert_eq!(runner.failed_start, told);
        let audit = tempfile::tempdir().unwrap();
        let path = audit.path().join("audit.jsonl");
        let text = format!("{FILE}[admin]\naudit_log = \"{}\"\n", path.display());
        runner.current = radixd_config::check(&text, []).unwrap().config;
        let root = Caller { uid: 0, pid: 1 };
        let asked = runner.carry_out(&Request::NodeRestart, Some(root), 2);
        assert!(asked.is_ok());
        assert!(!matches!(runner.failed_start, Some((_, 0))));
    });
}

/// What one address answered says nothing of another; the same one's still counts.
#[test]
fn a_reload_forgets_the_last_health_only_with_another_address() {
    with_runner(None, |runner| {
        let path = runner.path;
        let health = |port: u16| {
            let url = format!("http://127.0.0.1:{port}/system/health");
            std::fs::write(path, format!("{FILE}[java]\nhealth_url = \"{url}\"\n")).unwrap();
        };
        health(9);
        runner.last_probe = Some(Probed::Status(500));
        runner.reload();
        assert!(runner.last_probe.is_some());
        health(10);
        runner.reload();
        assert!(runner.last_probe.is_none());
    });
}
