//! radixd's own memory budget (plan §4.4): under 4 000 admin-socket requests and 1 000 metrics
//! scrapes its resident memory stays below a ceiling and stops growing once warm.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// radixd's resident memory may never pass this (supervisor, admin socket and metrics only).
const CEILING_KB: u64 = 32 * 1024;
/// Growth allowed between the warm sample and the end: allocator noise, not a leak.
const GROWTH_KB: u64 = 1024;

struct Service(Child);

impl Drop for Service {
    /// SIGTERM, so radixd stops its node first; no process is left behind.
    fn drop(&mut self) {
        let pid = rustix::process::Pid::from_child(&self.0);
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        let _ = self.0.wait();
    }
}

fn rss_kb(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let line = status.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn start(dir: &Path, metrics_port: u16) -> Service {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let core = bin.join("core");
    std::fs::write(&core, "#!/bin/sh\nexec sleep 600 >/dev/null 2>&1\n").unwrap();
    std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("node.config"), "").unwrap();
    let config = dir.join("radixd.toml");
    let text = format!(
        "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
         dist_dir = \"{d}\"\nconfig_file = \"{d}/node.config\"\n\
         health_url = \"http://127.0.0.1:9/system/health\"\nstop_grace_seconds = 1\n\
         [admin]\nsocket = \"{d}/admin.sock\"\naudit_log = \"{d}/audit.jsonl\"\n\
         [metrics]\nbind = \"127.0.0.1:{metrics_port}\"\n",
        d = dir.display()
    );
    std::fs::write(&config, text).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args(["run", config.to_str().unwrap()])
        .env("LANG", "C")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dir.join("admin.sock").exists() {
        assert!(Instant::now() < deadline, "no admin socket");
        std::thread::sleep(Duration::from_millis(50));
    }
    Service(child)
}

fn ask(socket: &Path, line: &str) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.write_all(line.as_bytes()).unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    assert!(answer.contains("\"schema\""), "{answer}");
}

fn scrape(port: u16) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .write_all(b"GET /metrics HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut body = String::new();
    stream.read_to_string(&mut body).unwrap();
    assert!(body.starts_with("HTTP/1.1"), "{body}");
}

fn load(socket: &Path, port: u16, rounds: usize) {
    for i in 0..rounds {
        // Accepted and refused requests alike.
        ask(socket, "{\"method\":\"status\"}\n");
        ask(socket, "{\"method\":\"shutdown\"}\n");
        ask(socket, "not json\n");
        ask(
            socket,
            &format!(
                "{{\"method\":\"status\",\"pad\":\"{}\"}}\n",
                "x".repeat(i % 512)
            ),
        );
        scrape(port);
    }
}

#[test]
fn radixd_stays_under_its_ceiling_and_stops_growing() {
    let dir = tempfile::tempdir().unwrap();
    // A port no other test uses, picked by the system.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let service = start(dir.path(), port);
    let socket = dir.path().join("admin.sock");
    let pid = service.0.id();
    load(&socket, port, 200);
    let warm = rss_kb(pid);
    load(&socket, port, 800);
    let end = rss_kb(pid);
    eprintln!("radixd RSS: warm {warm} kB, after 4000 requests and 1000 scrapes {end} kB");
    assert!(
        end < CEILING_KB,
        "RSS {end} kB over the {CEILING_KB} kB ceiling"
    );
    assert!(
        end <= warm + GROWTH_KB,
        "RSS grew from {warm} kB to {end} kB under a steady load"
    );
}
