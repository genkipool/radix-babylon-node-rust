//! radixd's own budget (plan §4.4): under 4 000 admin-socket requests and 1 000 metrics scrapes
//! its resident memory stays below a ceiling and stops growing once warm; a request is answered
//! within a fraction of the supervisor's tick, and an idle radixd does not spin.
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
    /// SIGTERM, so radixd stops its node first; no process is left behind. A child already reaped
    /// is left alone (`Child` keeps its status), so no pid the system reused is ever signalled.
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(None)) {
            return;
        }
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
    start_probing(dir, metrics_port, "http://127.0.0.1:9/system/health")
}

fn start_probing(dir: &Path, metrics_port: u16, health_url: &str) -> Service {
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
         health_url = \"{health_url}\"\nstop_grace_seconds = 1\n\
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

fn ask(socket: &Path, line: &str) -> String {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.write_all(line.as_bytes()).unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    assert!(answer.contains("\"schema\""), "{answer}");
    answer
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
        let _ = ask(socket, "{\"method\":\"status\"}\n");
        let _ = ask(socket, "{\"method\":\"shutdown\"}\n");
        let _ = ask(socket, "not json\n");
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

/// CPU time (user + system) of `pid`, in clock ticks.
fn cpu_ticks(pid: u32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    // Fields after the command name, which ends with the last ')'.
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
}

#[test]
fn a_request_is_answered_at_once_and_an_idle_radixd_does_not_spin() {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let service = start(dir.path(), port);
    let socket = dir.path().join("admin.sock");
    let pid = service.0.id();
    // The supervisor's tick is 500 ms: every answer here must come well before the next one.
    for _ in 0..20 {
        let asked = Instant::now();
        let _ = ask(&socket, "{\"method\":\"status\"}\n");
        let took = asked.elapsed();
        assert!(took < Duration::from_millis(150), "answered in {took:?}");
        std::thread::sleep(Duration::from_millis(37));
    }
    // Over a second since start: the uptime is counted in whole seconds.
    std::thread::sleep(Duration::from_millis(1200));
    let status: serde_json::Value =
        serde_json::from_str(&ask(&socket, "{\"method\":\"status\"}\n")).unwrap();
    let uptime = status["uptime_seconds"].as_u64().unwrap();
    assert!((1..=10).contains(&uptime), "{status}");
    let before = cpu_ticks(pid);
    std::thread::sleep(Duration::from_secs(2));
    let used = cpu_ticks(pid) - before;
    // 2 s of wall time; a spinning loop would use about 200 ticks.
    assert!(used < 20, "idle radixd used {used} ticks in 2 s");
}

/// A health endpoint that only counts the requests it gets.
fn counting_health() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/system/health", listener.local_addr().unwrap());
    let hits = std::sync::Arc::new(AtomicUsize::new(0));
    let counted = std::sync::Arc::clone(&hits);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });
    (url, hits)
}

#[test]
fn health_is_not_probed_before_its_interval() {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (url, hits) = counting_health();
    let _service = start_probing(dir.path(), port, &url);
    // The first probe is due 10 s after the node starts; the loop ticks every 500 ms.
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// Many local clients trickling bytes and reconnecting do not hold supervision: `status` is
/// answered at once and SIGTERM still stops radixd quickly (measured 7.8 s and 6.3 s before the
/// socket stopped waiting on clients).
#[test]
fn slow_clients_do_not_hold_status_or_shutdown() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut service = start(dir.path(), port);
    let socket = dir.path().join("admin.sock");
    let stop = Arc::new(AtomicBool::new(false));
    let tricklers: Vec<_> = (0..32)
        .map(|_| {
            let (stop, socket) = (Arc::clone(&stop), socket.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Ok(mut s) = UnixStream::connect(&socket) else {
                        std::thread::sleep(Duration::from_millis(20));
                        continue;
                    };
                    while !stop.load(Ordering::Relaxed) && s.write_all(b"x").is_ok() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(1000));
    let mut worst = Duration::ZERO;
    for _ in 0..10 {
        let asked = Instant::now();
        ask(&socket, "{\"method\":\"status\"}\n");
        worst = worst.max(asked.elapsed());
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(worst < Duration::from_millis(300), "{worst:?}");
    let pid = rustix::process::Pid::from_child(&service.0);
    let asked = Instant::now();
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    service.0.wait().unwrap();
    let took = asked.elapsed();
    stop.store(true, Ordering::Relaxed);
    for t in tricklers {
        t.join().unwrap();
    }
    assert!(took < Duration::from_millis(1500), "{took:?}");
}
