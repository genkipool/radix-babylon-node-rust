//! Growth test: 3 000 rounds of MCP lines (initialize, tool lists, reads, actions,
//! malformed and oversized lines) leave no live bytes behind.
#![allow(
    clippy::unwrap_used,
    reason = "a test binary: a failure is the test failing"
)]

use radixd_mcp::test_support::FakeTools;
use radixd_mcp::{MAX_LINE_BYTES, handle};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

fn lines() -> Vec<String> {
    let call = |name: &str, args: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"{name}","arguments":{args}}}}}"#
        )
    };
    vec![
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#.to_owned(),
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#.to_owned(),
        call("node_status", "{}"),
        call("metrics", r#"{"prefix":"rn_"}"#),
        call("node_restart", "{}"),
        call("node_stop", "{}"),
        call("config_set", r#"{"key":"metrics.enabled","value":"true"}"#),
        "{not json".to_owned(),
        format!(r#"{{"x":"{}"}}"#, "y".repeat(MAX_LINE_BYTES)),
    ]
}

#[test]
fn lines_leave_nothing_behind() {
    let lines = lines();
    let fake = FakeTools::running();
    let _profiler = dhat::Profiler::builder().testing().build();
    for _ in 0..100 {
        for line in &lines {
            let _ = handle(line, &fake);
        }
    }
    let base = dhat::HeapStats::get();
    for _ in 0..3_000 {
        for line in &lines {
            let _ = handle(line, &fake);
        }
    }
    let after = dhat::HeapStats::get();
    dhat::assert_eq!(after.curr_bytes, base.curr_bytes);
    dhat::assert_eq!(after.curr_blocks, base.curr_blocks);
}
