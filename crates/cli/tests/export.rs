//! `export run` against a fake N10a server on 127.0.0.1 (the hermetic namespace has loopback).
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure there is the test failing"
)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;

use base64::Engine as _;

mod common;

/// Serves versions 1..=top as N10a pages; or answers `refusal` to everything.
fn fake_node(top: u64, refusal: Option<&'static str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let (status, text) = if let Some(status) = refusal {
                (status, String::from("{}"))
            } else {
                let from = request["from_state_version"].as_u64().unwrap();
                let limit = request["limit"].as_u64().unwrap();
                let last = (from + limit - 1).min(top);
                let items: Vec<String> = (from..=last)
                    .map(|v| {
                        format!(
                            r#"{{"state_version":{v},"raw_ledger_transaction_base64":"qg==","ledger_receipt_sbor_base64":"uw==","identifiers_sbor_base64":"{}"}}"#,
                            base64::engine::general_purpose::STANDARD.encode([(v % 256) as u8])
                        )
                    })
                    .collect();
                let next = if last < top {
                    (last + 1).to_string()
                } else {
                    "null".into()
                };
                (
                    "200 OK",
                    format!(
                        r#"{{"from_state_version":{from},"max_ledger_state_version":{top},"next_state_version":{next},"transactions":[{}]}}"#,
                        items.join(",")
                    ),
                )
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    format!("http://{addr}")
}

fn export(url: &str, out: &std::path::Path, extra: &[&str]) -> std::process::Output {
    common::radixd()
        .args([
            "export",
            "run",
            &format!("--core-api={url}"),
            "--network=localnet",
        ])
        .arg(format!("--out={}", out.display()))
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn exports_complete_segments_resumes_and_stops_at_the_tip() {
    let url = fake_node(2_000_500, None);
    let dir = tempfile::tempdir().unwrap();
    let out = export(&url, dir.path(), &["--max-segments=1"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("Segment 0: 1000000 versions"));
    let out = export(&url, dir.path(), &[]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("2 segments"),
        "the third is incomplete"
    );
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["segments"].as_array().unwrap().len(), 2);
    assert_eq!(manifest["segments"][1]["last_version"], 2_000_000);
    assert!(
        dir.path()
            .join("localnet-000001000001-000002000000.parquet")
            .exists()
    );
}

#[test]
fn a_manifest_of_another_network_and_a_failing_node_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("manifest.json"),
        r#"{"schema":1,"network":"mainnet","segment_versions":1000000,"segments":[]}"#,
    )
    .unwrap();
    let out = export(&fake_node(10, None), dir.path(), &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a manifest of this network"));

    let empty = tempfile::tempdir().unwrap();
    for (status, told) in [
        ("500 Internal Server Error", "500"),
        ("410 Gone", "Pruned"),
        ("404 Not Found", "NotServed"),
    ] {
        let node = fake_node(10, Some(status));
        let out = export(&node, empty.path(), &["--retries=1"]);
        assert_eq!(out.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("Run it again to resume"), "{stderr}");
        assert!(stderr.contains(told), "{stderr}");
    }

    // A folder that cannot be made, and a manifest that cannot be written after a segment.
    let file = empty.path().join("a-file");
    std::fs::write(&file, "").unwrap();
    let out = export(&fake_node(10, None), &file.join("out"), &[]);
    assert_eq!(out.status.code(), Some(2));
    let cannot = |out: &std::process::Output| {
        String::from_utf8_lossy(&out.stderr).contains("Could not write in")
    };
    assert!(cannot(&out), "{}", String::from_utf8_lossy(&out.stderr));
    let blocked = tempfile::tempdir().unwrap();
    std::fs::create_dir(blocked.path().join("manifest.json.tmp")).unwrap();
    let out = export(&fake_node(1_000_500, None), blocked.path(), &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(cannot(&out), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Segment 0"));

    let out = common::radixd().args(["export", "run"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Usage: export run"));
}

#[test]
fn verify_checks_files_and_compares_with_the_node() {
    let url = fake_node(1_000_000, None);
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(export(&url, dir.path(), &[]).status.code(), Some(0));
    let verify = |extra: &[&str]| {
        common::radixd()
            .args([
                "export",
                "verify",
                &format!("--out={}", dir.path().display()),
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    let out = verify(&[
        &format!("--core-api={url}"),
        "--network=localnet",
        "--sample=50",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 segments match"));

    // Permission to prune: only after checking against the node, for the copy's network.
    let allowed = dir.path().join("history_pruning_allowed");
    let allow = format!("--allow-pruning={}", allowed.display());
    let api = format!("--core-api={url}");
    let out = verify(&[&api, "--network=localnet", "--sample=50", &allow]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(std::fs::read_to_string(&allowed).unwrap(), "1000001\n");
    assert!(String::from_utf8_lossy(&out.stdout).contains("Pruning allowed below version 1000001"));
    std::fs::remove_file(&allowed).unwrap();
    let out = verify(&[&allow]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs --core-api and --network"));
    let out = verify(&[&api, "--network=mainnet", &allow]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("is on mainnet but the copy is of localnet")
    );
    assert!(!allowed.exists());

    std::fs::write(
        dir.path()
            .join("localnet-000000000001-000001000000.parquet"),
        b"changed",
    )
    .unwrap();
    let out = verify(&[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("HashMismatch"));
    // A copy with problems never gives permission.
    let out = verify(&[&api, "--network=localnet", "--sample=50", &allow]);
    assert_eq!(out.status.code(), Some(2));
    assert!(!allowed.exists());
    let empty = tempfile::tempdir().unwrap();
    let out = common::radixd()
        .args([
            "export",
            "verify",
            &format!("--out={}", empty.path().display()),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = common::radixd()
        .args(["export", "verify"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}
