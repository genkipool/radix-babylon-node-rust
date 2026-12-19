//! Operations over the administration socket against a real `radixd run` and a fake node: stop
//! and keep stopped, start, restart, routine and dangerous settings, MCP, and the audit record.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure there is the test failing"
)]

use std::io::{BufRead as _, Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A node that records each start and leaves at once on SIGTERM.
fn node_that_counts(dir: &Path) {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let core = bin.join("core");
    let script = format!(
        "#!/bin/sh\necho start >> {}\ntrap 'exit 0' TERM\nn=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done\n",
        dir.join("starts").display()
    );
    std::fs::write(&core, script).unwrap();
    std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The service under test, stopped with SIGTERM if the test fails before stopping it, so it stops
/// its fake node too and no process is left behind.
struct Service(Child);

impl Drop for Service {
    /// A child already reaped (`stop_service` waits for it) is left alone, so no pid the system
    /// reused is ever signalled.
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(None)) {
            return;
        }
        let pid = rustix::process::Pid::from_child(&self.0);
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, audit: &Path) -> Service {
    std::fs::write(dir.join("environment"), "").unwrap();
    std::fs::write(
        dir.join("radixd.toml"),
        format!(
            "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
             dist_dir = \"{d}\"\nconfig_file = \"{d}/node.config\"\nenvironment_file = \"{d}/environment\"\n\
             health_url = \"http://127.0.0.1:9/system/health\"\nstop_grace_seconds = 5\n\
             [admin]\nsocket = \"{d}/admin.sock\"\naudit_log = \"{a}\"\n[metrics]\nenabled = false\n",
            d = dir.display(),
            a = audit.display()
        ),
    )
    .unwrap();
    let service = Service(
        Command::new(env!("CARGO_BIN_EXE_radixd"))
            .args(["run", dir.join("radixd.toml").to_str().unwrap()])
            .env("LANG", "C")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while starts(dir) == 0 {
        assert!(Instant::now() < deadline, "the node never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    service
}

fn starts(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("starts")).map_or(0, |s| s.lines().count())
}

fn cli(dir: &Path, words: &[&str]) -> (i32, String) {
    let mut args: Vec<&str> = words.to_vec();
    let config = dir.join("radixd.toml");
    args.push(config.to_str().unwrap());
    let out = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(&args)
        .env("LANG", "C")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code().unwrap_or(-1), text)
}

fn phase(dir: &Path) -> String {
    let (_, out) = cli(dir, &["status", "--json"]);
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    v["phase"].as_str().unwrap().to_owned()
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Talks to the socket directly, as any local client could.
fn raw(dir: &Path, request: &str) -> serde_json::Value {
    let mut s = UnixStream::connect(dir.join("admin.sock")).unwrap();
    s.write_all(format!("{request}\n").as_bytes()).unwrap();
    let mut line = String::new();
    std::io::BufReader::new(&s).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn stop_service(mut service: Service) -> String {
    let child = &mut service.0;
    let pid = rustix::process::Pid::from_child(child);
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    let status = child.wait().unwrap();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(status.code(), Some(0), "{err}");
    err
}

/// A routine setting is written, a dangerous one refused (unless the test runs as root) and a
/// bad value refused. Returns whether the test runs as root.
fn settings_routine_dangerous_and_bad(d: &Path) -> bool {
    let v = raw(
        d,
        r#"{"method":"config_set","key":"java.stop_grace_seconds","value":"7"}"#,
    );
    assert_eq!(v["done"], "config_set", "{v}");
    let file = std::fs::read_to_string(d.join("radixd.toml")).unwrap();
    assert!(file.contains("stop_grace_seconds = 7"), "{file}");
    let v = raw(
        d,
        r#"{"method":"config_set","key":"public_http","value":"true"}"#,
    );
    let root = rustix::process::geteuid().is_root();
    if !root {
        assert_eq!(v["error"], "not-root", "{v}");
        let file = std::fs::read_to_string(d.join("radixd.toml")).unwrap();
        assert!(!file.contains("public_http"), "{file}");
    }
    let v = raw(
        d,
        r#"{"method":"config_set","key":"java.stop_grace_seconds","value":"soon"}"#,
    );
    assert_eq!(v["error"], "config-refused", "{v}");
    root
}

/// The MCP tool reaches the same service.
fn mcp_restart(d: &Path) {
    let mut mcp = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(["mcp", d.join("radixd.toml").to_str().unwrap()])
        .env("LANG", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    mcp.stdin
        .take()
        .unwrap()
        .write_all(br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"node_restart","arguments":{}}}
"#)
        .unwrap();
    let out = mcp.wait_with_output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["isError"], false, "{v}");
}

#[test]
fn stop_start_restart_and_settings_are_carried_out_and_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let audit = d.join("audit.jsonl");
    node_that_counts(d);
    let child = serve(d, &audit);

    let (code, out) = cli(d, &["node", "stop"]);
    assert_eq!(code, 0, "{out}");
    wait_for("held", || phase(d) == "held");
    let (_, out) = cli(d, &["status", "--json"]);
    assert!(
        out.contains("\"health\":null"),
        "a stopped node has no health: {out}"
    );
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(starts(d), 1, "a held node is never started again by itself");
    let (code, _) = cli(d, &["status"]);
    assert_eq!(code, 2, "held is critical for monitoring");

    let (code, out) = cli(d, &["node", "start"]);
    assert_eq!(code, 0, "{out}");
    wait_for("second start", || starts(d) == 2);

    let (code, out) = cli(d, &["node", "restart"]);
    assert_eq!(code, 0, "{out}");
    wait_for("third start", || starts(d) == 3);
    let (_, out) = cli(d, &["status", "--json"]);
    assert!(
        out.contains("\"restarts\":0"),
        "asked restarts are not failures: {out}"
    );

    let root = settings_routine_dangerous_and_bad(d);
    mcp_restart(d);
    wait_for("fourth start", || starts(d) == 4);

    let err = stop_service(child);
    assert!(
        err.contains("Done over the administration socket: node_stop"),
        "{err}"
    );

    let mode = std::fs::metadata(&audit).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let lines: Vec<serde_json::Value> = std::fs::read_to_string(&audit)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // Each line carries the wall-clock time it was written (after 2026-01-01, not in the future).
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for l in &lines {
        let at = l["unix"].as_u64().unwrap();
        assert!((1_767_225_600..=now).contains(&at), "{l}");
    }
    let seen: Vec<(String, String)> = lines
        .iter()
        .map(|l| {
            (
                l["method"].as_str().unwrap().to_owned(),
                l["outcome"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let want_public = if root { "accepted" } else { "not-root" };
    let want: Vec<(String, String)> = [
        ("node_stop", "accepted"),
        ("node_start", "accepted"),
        ("node_restart", "accepted"),
        ("config_set", "accepted"),
        ("config_set", want_public),
        ("config_set", "config-refused"),
        ("node_restart", "accepted"),
    ]
    .iter()
    .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
    .collect();
    assert_eq!(seen, want);
    let uid = rustix::process::geteuid().as_raw();
    assert!(
        lines
            .iter()
            .all(|l| l["uid"] == uid && l["pid"].as_i64().is_some())
    );
    assert_eq!(lines[3]["key"], "java.stop_grace_seconds");
}

#[test]
fn an_action_that_cannot_be_recorded_is_not_carried_out() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    node_that_counts(d);
    let child = serve(d, &d.join("missing-folder/audit.jsonl"));
    let (code, out) = cli(d, &["node", "stop"]);
    assert_eq!(code, 2);
    assert!(out.contains("audit record"), "{out}");
    std::thread::sleep(Duration::from_millis(700));
    assert_ne!(phase(d), "held");
    assert_eq!(starts(d), 1);
    let v = raw(
        d,
        r#"{"method":"config_set","key":"java.stop_grace_seconds","value":"9"}"#,
    );
    assert_eq!(v["error"], "no-audit", "{v}");
    assert!(
        !std::fs::read_to_string(d.join("radixd.toml"))
            .unwrap()
            .contains("= 9")
    );
    let err = stop_service(child);
    assert!(err.contains("Could not write the audit record"), "{err}");
}
