//! Growth test (plan §4.4): answering the admin socket's requests, accepted or refused, and
//! rendering the metrics page, 10 000 times, leaves no live bytes behind.
#![allow(
    clippy::unwrap_used,
    reason = "a test binary: a failure is the test failing"
)]

use radixd_admin_core::{
    SCHEMA, Status, encode, parse_request, parse_status, prometheus_text, refuse_with, verdict,
};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

const LINES: &[&str] = &[
    r#"{"method":"status"}"#,
    r#"{"method":"node_restart"}"#,
    r#"{"method":"config_set","key":"metrics.enabled","value":"true"}"#,
    r#"{"method":"shutdown"}"#,
    "not json",
];

fn one_round(status: &Status) {
    for line in LINES {
        let answer = match parse_request(line) {
            Ok(_) => encode(status),
            Err(refusal) => encode(&refuse_with(&refusal.error)),
        };
        let _ = parse_status(&answer);
    }
    let _ = verdict(status);
    let _ = prometheus_text(status);
}

#[test]
fn requests_and_scrapes_leave_nothing_behind() {
    let _profiler = dhat::Profiler::builder().testing().build();
    let status = Status {
        schema: SCHEMA,
        version: "0.0.1".into(),
        phase: "running".into(),
        health: Some("up".into()),
        pid: Some(42),
        restarts: 3,
        uptime_seconds: 5,
        pending_restart: vec!["java.dist_dir".into()],
    };
    for _ in 0..100 {
        one_round(&status);
    }
    let base = dhat::HeapStats::get();
    for _ in 0..10_000 {
        one_round(&status);
    }
    let after = dhat::HeapStats::get();
    dhat::assert_eq!(after.curr_bytes, base.curr_bytes);
    dhat::assert_eq!(after.curr_blocks, base.curr_blocks);
    // Each round frees what it allocates: no answer outlives its request.
    dhat::assert!(after.max_bytes < 64 * 1024);
}
