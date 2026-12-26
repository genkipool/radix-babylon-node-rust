use super::*;

#[test]
fn config_set_replaces_the_real_file_atomically_with_a_backup_and_the_same_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("radixd.toml");
    let original = "# keep me\nschema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
    std::fs::write(&path, original).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let out = super::common::radixd()
        .args([
            "config",
            "set",
            "iroh.serve",
            "public",
            path.to_str().unwrap(),
        ])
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
    let dir = waiting_node("exit 0");
    let child = radixd(dir.path(), 5);
    let socket = open_socket(dir.path());
    let mode = std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    super::wait_for_node(dir.path());
    // The service notes the start just after the node makes its file.
    std::thread::sleep(Duration::from_millis(300));
    let out = super::common::radixd()
        .args([
            "status",
            "--json",
            dir.path().join("radixd.toml").to_str().unwrap(),
        ])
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
    let dir = waiting_node("exit 0");
    // A socket file left by a crash: nobody listens on it.
    let socket = dir.path().join("admin.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    let first = radixd(dir.path(), 5);
    super::wait_for_node(dir.path());
    open_socket(dir.path());
    let second = radixd(dir.path(), 5);
    let (code, err) = finish(second, Duration::from_secs(5));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("Another radixd is already running"), "{err}");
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
    let mut child = super::common::radixd()
        .args(["mcp", config.to_str().unwrap()])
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
    let dir = waiting_node("exit 0");
    let child = radixd(dir.path(), 5);
    open_socket(dir.path());
    super::wait_for_node(dir.path());
    let config = dir.path().join("radixd.toml");
    let good = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, "schema_version = ").unwrap();
    hup(&child);
    let changed = good
        .replace("stop_grace_seconds = 5", "stop_grace_seconds = 7")
        .replace("http://127.0.0.1:9/", "http://127.0.0.1:10/")
        + "enabled = false\n";
    std::fs::write(&config, changed).unwrap();
    hup(&child);
    let out = super::common::radixd()
        .args(["status", "--json", config.to_str().unwrap()])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["pending_restart"], serde_json::json!(["index.enabled"]));
    std::fs::write(&config, &good).unwrap();
    hup(&child);
    let out = super::common::radixd()
        .args(["status", "--json", config.to_str().unwrap()])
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
        err.contains("apply after a restart") && err.contains(": index.enabled."),
        "{err}"
    );
    assert!(err.contains("Stopping the Java node"), "{err}");
}

/// A file where the socket's folder would go: radixd says which socket and starts nothing. Outside the journal
/// no line carries a severity mark.
#[test]
fn a_socket_that_cannot_be_made_is_refused_before_the_node_starts() {
    let dir = waiting_node("exit 0");
    let config = dir.path().join("radixd.toml");
    let (d, socket) = (dir.path().display(), dir.path().join("none/admin.sock"));
    let text = format!(
        "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
         dist_dir = \"{d}\"\nconfig_file = \"{d}/node.config\"\n[admin]\nsocket = \"{}\"\n",
        socket.display()
    );
    std::fs::write(&config, text).unwrap();
    std::fs::write(dir.path().join("none"), "a file").unwrap();
    let child = common::radixd()
        .args(["run", config.to_str().unwrap()])
        .env_remove("JOURNAL_STREAM")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (code, err) = finish(child, Duration::from_secs(10));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains(socket.to_str().unwrap()), "{err}");
    assert!(err.starts_with("radixd: "), "{err}");
    assert!(!err.contains("Another radixd"), "{err}");
    assert!(!dir.path().join("up").exists(), "{err}");
}
