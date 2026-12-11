//! `radixd run` against a fake node: restarts with back-off, orderly stop, kill after the grace.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure there is the test failing"
)]

use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn fake_node(dir: &std::path::Path, script: &str) {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let core = bin.join("core");
    std::fs::write(&core, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn radixd(dir: &std::path::Path, grace: u32) -> Child {
    radixd_with_index(dir, grace, "")
}

/// `radixd run` on a fake node; `index` is added to the `[index]` table.
fn radixd_with_index(dir: &std::path::Path, grace: u32, index: &str) -> Child {
    let env_file = dir.join("environment");
    std::fs::write(&env_file, "# fake\nFAKE_FLAG=\"on\"\n").unwrap();
    let config = dir.join("radixd.toml");
    std::fs::write(
        &config,
        format!(
            "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
             dist_dir = \"{d}\"\nconfig_file = \"{d}/node.config\"\nenvironment_file = \"{e}\"\n\
             health_url = \"http://127.0.0.1:9/system/health\"\nstop_grace_seconds = {grace}\n\
             [admin]\nsocket = \"{d}/admin.sock\"\n\
             [index]\ndir = \"{d}/index\"\napi_bind = \"127.0.0.1:0\"\n{index}",
            d = dir.display(),
            e = env_file.display()
        ),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(["run", config.to_str().unwrap()])
        .env("LANG", "C")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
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
    fake_node(
        dir.path(),
        &format!("echo \"$FAKE_FLAG $1\" >> {}; sleep 0.3", log.display()),
    );
    let child = radixd(dir.path(), 5);
    std::thread::sleep(Duration::from_millis(6500));
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(10));
    assert_eq!(code, 0, "{err}");
    let starts = std::fs::read_to_string(&log).unwrap();
    let n = starts.lines().count();
    // Waits of 1, 2 and 4 s (plus up to half a second each to notice the exit): the third start
    // lands by about 5 s, a fourth not before 8.5 s.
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
}

#[test]
fn a_node_that_stops_when_asked_ends_the_run_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    fake_node(
        dir.path(),
        "trap 'exit 0' TERM; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
    );
    let child = radixd(dir.path(), 5);
    std::thread::sleep(Duration::from_millis(800));
    let asked = Instant::now();
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    assert!(asked.elapsed() < Duration::from_secs(3), "{err}");
    assert!(
        err.contains("Stopping the Java node") && !err.contains("killed"),
        "{err}"
    );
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

#[test]
fn with_the_index_turned_off_the_run_says_nothing_about_it() {
    let dir = tempfile::tempdir().unwrap();
    fake_node(
        dir.path(),
        "trap 'exit 0' TERM; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
    );
    let child = radixd_with_index(dir.path(), 5, "enabled = false\n");
    std::thread::sleep(Duration::from_millis(800));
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
    let dir = tempfile::tempdir().unwrap();
    fake_node(
        dir.path(),
        "trap '' TERM; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
    );
    let child = radixd(dir.path(), 1);
    std::thread::sleep(Duration::from_millis(800));
    let asked = Instant::now();
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(6));
    assert_eq!(code, 0, "{err}");
    assert!(asked.elapsed() >= Duration::from_millis(900), "{err}");
    assert!(err.contains("was killed"), "{err}");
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
    let out = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(["run", config.to_str().unwrap()])
        .env("LANG", "C")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("set [java] dist_dir"));
}

#[test]
fn config_set_replaces_the_real_file_atomically_with_a_backup_and_the_same_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("radixd.toml");
    let original = "# keep me\nschema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
    std::fs::write(&path, original).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args([
            "config",
            "set",
            "iroh.serve",
            "public",
            path.to_str().unwrap(),
        ])
        .env("LANG", "C")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let new = std::fs::read_to_string(&path).unwrap();
    assert!(
        new.starts_with("# keep me\n") && new.contains("serve = \"public\""),
        "{new}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("radixd.toml.bak")).unwrap(),
        original
    );
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
    assert!(!dir.path().join(".radixd.toml.tmp").exists());
}

#[test]
fn status_asks_the_running_service_over_its_socket() {
    let dir = tempfile::tempdir().unwrap();
    fake_node(
        dir.path(),
        "trap 'exit 0' TERM; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
    );
    let child = radixd(dir.path(), 5);
    let socket = dir.path().join("admin.sock");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !socket.exists() {
        assert!(Instant::now() < deadline, "no socket");
        std::thread::sleep(Duration::from_millis(50));
    }
    let mode = std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    std::thread::sleep(Duration::from_millis(700));
    let out = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args([
            "status",
            "--json",
            dir.path().join("radixd.toml").to_str().unwrap(),
        ])
        .env("LANG", "C")
        .output()
        .unwrap();
    // Booting (the fake node never answers health): a warning, with its pid.
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["phase"], "booting");
    assert!(v["pid"].as_u64().is_some());
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    assert!(!socket.exists(), "the socket is removed on exit");
}

#[test]
fn a_stale_socket_is_replaced_and_a_second_radixd_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fake_node(
        dir.path(),
        "trap 'exit 0' TERM; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
    );
    // A socket file left by a crash: nobody listens on it.
    let socket = dir.path().join("admin.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    let first = radixd(dir.path(), 5);
    std::thread::sleep(Duration::from_millis(800));
    let second = radixd(dir.path(), 5);
    let (code, err) = finish(second, Duration::from_secs(5));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("another radixd running"), "{err}");
    term(&first);
    let (code, err) = finish(first, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
}

#[test]
fn mcp_answers_a_real_client_session_over_stdio() {
    use std::io::Write as _;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("radixd.toml");
    std::fs::write(&config, format!(
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[admin]\nsocket = \"{}/none.sock\"\n",
        dir.path().display()
    ))
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(["mcp", config.to_str().unwrap()])
        .env("LANG", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let session = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"config_effective","arguments":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"node_status","arguments":{}}}"#,
        "\n",
    );
    child
        .stdin
        .take()
        .unwrap()
        .write_all(session.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let lines: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3, "the notification gets no answer");
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(
        lines[1]["result"]["structuredContent"]["values"]["node_type"]["value"],
        "full"
    );
    assert_eq!(
        lines[2]["result"]["isError"], true,
        "no service runs in this test"
    );
}

fn hup(child: &Child) {
    let pid = rustix::process::Pid::from_child(child);
    rustix::process::kill_process(pid, rustix::process::Signal::HUP).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
}

#[test]
fn sighup_applies_hot_settings_lists_the_rest_and_keeps_a_broken_file_out() {
    let dir = tempfile::tempdir().unwrap();
    fake_node(
        dir.path(),
        "trap 'exit 0' TERM; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
    );
    let child = radixd(dir.path(), 5);
    let socket = dir.path().join("admin.sock");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !socket.exists() {
        assert!(Instant::now() < deadline, "no socket");
        std::thread::sleep(Duration::from_millis(50));
    }
    let config = dir.path().join("radixd.toml");
    let good = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, "schema_version = ").unwrap();
    hup(&child);
    let changed =
        good.replace("stop_grace_seconds = 5", "stop_grace_seconds = 7") + "enabled = false\n";
    std::fs::write(&config, changed).unwrap();
    hup(&child);
    let out = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(["status", "--json", config.to_str().unwrap()])
        .env("LANG", "C")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["pending_restart"], serde_json::json!(["index.enabled"]));
    std::fs::write(&config, &good).unwrap();
    hup(&child);
    let out = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(["status", "--json", config.to_str().unwrap()])
        .env("LANG", "C")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.get("pending_restart").is_none(), "{v}");
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(10));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("The settings were not reloaded"), "{err}");
    assert!(
        err.contains("java.stop_grace_seconds changed and applies now"),
        "{err}"
    );
    assert!(
        err.contains("Reloaded: index.enabled changed in the file"),
        "{err}"
    );
    assert!(err.contains("Stopping the Java node"), "{err}");
}
