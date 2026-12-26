//! `radixd run` against a fake node: restarts with back-off, orderly stop, kill after the grace.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure there is the test failing"
)]

use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

#[path = "../common/mod.rs"]
mod common;
mod probe;
mod service;

fn radixd(dir: &std::path::Path, grace: u32) -> Child {
    radixd_with_index(dir, grace, "")
}

/// `radixd run` on a fake node; `index` is added to the `[index]` table.
fn radixd_with_index(dir: &std::path::Path, grace: u32, index: &str) -> Child {
    radixd_with(dir, grace, index, "http://127.0.0.1:9/system/health")
}

/// The same, probing the node's health at `health_url`.
fn radixd_with(dir: &std::path::Path, grace: u32, index: &str, health_url: &str) -> Child {
    common::run(&config(dir, grace, index, health_url), Stdio::piped())
}

/// Writes the configuration of [`radixd_with`]; gives its path.
fn config(dir: &std::path::Path, grace: u32, index: &str, health_url: &str) -> std::path::PathBuf {
    let env_file = dir.join("environment");
    std::fs::write(&env_file, "# fake\nFAKE_FLAG=\"on\"\n").unwrap();
    std::fs::write(dir.join("node.config"), "network.id=240\n").unwrap();
    let config = dir.join("radixd.toml");
    std::fs::write(
        &config,
        format!(
            "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
             dist_dir = \"{d}\"\nconfig_file = \"{d}/node.config\"\nenvironment_file = \"{e}\"\n\
             health_url = \"{health_url}\"\nstop_grace_seconds = {grace}\n\
             [admin]\nsocket = \"{d}/admin.sock\"\n\
             [index]\ndir = \"{d}/index\"\n{bind}{index}",
            d = dir.display(),
            e = env_file.display(),
            // A free port unless the test names its own.
            bind = if index.contains("api_bind") {
                ""
            } else {
                "api_bind = \"127.0.0.1:0\"\n"
            },
        ),
    )
    .unwrap();
    config
}

/// A folder whose node runs until its parent is gone, or a SIGTERM runs `on_term` (nothing: it
/// ignores the signal). The file `up` says that it runs and has heard of the signal.
fn waiting_node(on_term: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::fake_core(
        dir.path(),
        &format!(
            "trap '{on_term}' TERM; : > {}/up; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
            dir.path().display()
        ),
    );
    dir
}

/// Waits until the node of [`waiting_node`] runs.
fn wait_for_node(dir: &std::path::Path) {
    common::wait_until("the fake node", || dir.join("up").exists());
}

/// The service's admin socket, once it is there.
fn open_socket(dir: &std::path::Path) -> std::path::PathBuf {
    let socket = dir.join("admin.sock");
    common::wait_until("the socket", || socket.exists());
    socket
}

fn term(child: &Child) {
    let pid = rustix::process::Pid::from_child(child);
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
}

fn finish(mut child: Child, within: Duration) -> (i32, String) {
    let deadline = Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            let mut err = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut err)
                .unwrap();
            return (status.code().unwrap_or(-1), err);
        }
        assert!(Instant::now() < deadline, "radixd did not exit in time");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_node_that_keeps_exiting_is_restarted_with_growing_waits_and_stops_on_sigterm() {
    let dir = tempfile::tempdir().unwrap();
    // Records each start, with the environment file's variable and the -config argument.
    let log = dir.path().join("starts");
    common::fake_core(
        dir.path(),
        &format!("echo \"$FAKE_FLAG $1\" >> {}; sleep 0.3", log.display()),
    );
    let child = radixd(dir.path(), 5);
    let count = || std::fs::read_to_string(&log).map_or(0, |s| s.lines().count());
    common::wait_until("the third start", || count() >= 3);
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(10));
    assert_eq!(code, 0, "{err}");
    let starts = std::fs::read_to_string(&log).unwrap();
    let n = starts.lines().count();
    // The third start is waited for; a fourth comes 4 s after its end at the soonest.
    assert_eq!(n, 3, "{starts}\n{err}");
    assert!(
        starts
            .lines()
            .all(|l| l.starts_with("on -config=") && l.ends_with("/node.config"))
    );
    assert!(
        err.contains("Restarting in 1 s") && err.contains("Restarting in 2 s"),
        "{err}"
    );
    assert!(
        err.contains("ended on its own; radixd had not told it to stop (exit code 0)"),
        "{err}"
    );
}

/// A node killed from outside (what the system does when memory runs out) is told as that, and
/// not as an ordinary end.
#[test]
fn a_node_killed_by_the_system_is_told_with_its_most_likely_cause() {
    let dir = tempfile::tempdir().unwrap();
    let up = dir.path().join("up");
    let script = format!(": > {}; kill -KILL $$", up.display());
    common::fake_core(dir.path(), &script);
    let child = radixd_with_index(dir.path(), 5, "enabled = false\n");
    common::wait_until("the first start", || up.exists());
    std::thread::sleep(Duration::from_millis(1500));
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    assert!(
        err.contains("signal 9") && err.contains("ran out of memory"),
        "{err}"
    );
}

#[test]
fn a_node_that_stops_when_asked_ends_the_run_cleanly() {
    let dir = waiting_node("exit 0");
    let child = radixd(dir.path(), 5);
    wait_for_node(dir.path());
    let asked = Instant::now();
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    assert!(asked.elapsed() < Duration::from_secs(3), "{err}");
    assert!(
        err.contains("Stopping the Java node") && !err.contains("killed"),
        "{err}"
    );
    // From the first line to the last: which radixd, how the node ended, and that all is over.
    let version = format!("radixd: radixd {} starts.", env!("CARGO_PKG_VERSION"));
    assert!(err.starts_with(&version), "{err}");
    assert!(err.contains("as radixd told it to (exit code 0)"), "{err}");
    assert!(err.ends_with("radixd: radixd has stopped.\n"), "{err}");
    // A full node keeps its index and serves the API from the same process.
    #[cfg(feature = "index")]
    {
        assert!(
            err.contains("Index ") && err.contains("Gateway-compatible API at http://127.0.0.1:"),
            "{err}"
        );
        assert!(dir.path().join("index").is_dir(), "{err}");
    }
    // Built without the index (a validator's build), the node runs and says why there is none.
    #[cfg(not(feature = "index"))]
    {
        assert!(
            err.contains("built without the index") && !err.contains("Gateway-compatible API"),
            "{err}"
        );
        assert!(!dir.path().join("index").exists(), "{err}");
    }
}

/// The API opened to other machines too: the run says where, and what each client gets.
#[cfg(feature = "index")]
#[test]
fn an_api_open_to_other_machines_is_told_with_its_address() {
    let dir = waiting_node("exit 0");
    let file = config(dir.path(), 5, "", "http://127.0.0.1:9/system/health");
    let child = common::radixd()
        .args(["run", file.to_str().unwrap()])
        .env("RADIXD_PUBLIC_HTTP", "true")
        .env("RADIXD_PUBLIC__BIND", "127.0.0.1:0")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_for_node(dir.path());
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    assert!(
        err.contains("open to other machines at http://127.0.0.1:") && err.contains("each client"),
        "{err}"
    );
}

/// The API's port taken by another program: the node runs on without its index and API.
#[cfg(feature = "index")]
#[test]
fn a_taken_api_port_leaves_the_node_running_without_its_index() {
    let dir = waiting_node("exit 0");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = taken.local_addr().unwrap().to_string();
    let child = radixd_with_index(dir.path(), 5, &format!("api_bind = \"{bind}\"\n"));
    wait_for_node(dir.path());
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    assert!(
        err.contains(&format!("Could not open the API at {bind}"))
            && !err.contains("Gateway-compatible API at"),
        "{err}"
    );
    assert!(err.contains("Stopping the Java node"), "{err}");
}

#[test]
fn with_the_index_turned_off_the_run_says_nothing_about_it() {
    let dir = waiting_node("exit 0");
    let child = radixd_with_index(dir.path(), 5, "enabled = false\n");
    wait_for_node(dir.path());
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("Stopping the Java node"), "{err}");
    // Neither the index nor a word about it, in either build (a validator's default).
    assert!(!err.contains("ndex"), "{err}");
    assert!(!dir.path().join("index").exists(), "{err}");
}

#[test]
fn a_node_that_ignores_sigterm_is_killed_after_the_grace() {
    let dir = waiting_node("");
    let child = radixd(dir.path(), 1);
    wait_for_node(dir.path());
    let asked = Instant::now();
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(6));
    assert_eq!(code, 0, "{err}");
    assert!(asked.elapsed() >= Duration::from_millis(900), "{err}");
    assert!(
        err.contains("did not stop within 1 s") && err.contains("as radixd told it to (signal 9)"),
        "{err}"
    );
}

#[test]
fn a_configuration_without_the_node_paths_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("radixd.toml");
    std::fs::write(
        &config,
        "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n",
    )
    .unwrap();
    let out = common::radixd()
        .args(["run", config.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("set [java] dist_dir"));
}
