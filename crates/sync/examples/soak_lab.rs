//! Soak test, the node's shape: `soak_lab <core api url> <stokenet|mainnet> <index dir>
//! <port> <hours> [<system api url> [<poll ms> [<read threads>]]]` follows the tip into the index and serves the
//! API from the same index in the same process (behind the guarded listener, refusing reads past
//! 30 s behind), for `hours`. With a System API it follows with [`radixd_sync::follow_tip`]
//! (asking again every `poll ms`, 200 by default) and tells the API the node's top, so a quiet
//! network is not refused as an index behind; without one it syncs to the top and sleeps 1 s,
//! as before, for comparisons. `read threads` caps the threads the API reads the index on
//! (0, the default, leaves tokio's own cap of 512).
//!
//! Every minute it prints a tab-separated line: UTC time, index version, how far the index's
//! round is behind the clock (s; mainnet commits about every 3 s, so the node itself shows
//! some 3 s here), versions the index is behind the node's top read at the same moment
//! (`-1` when the node does not answer), versions indexed that minute, RSS and peak RSS (MiB), index
//! size on disk (MiB), sync errors so far, the index's memtables (MiB) and whether the API sees
//! the index level with the node (1/0). A sync error is logged and retried after 5 s: the test
//! is how it holds up, not how it stops.

#![allow(clippy::print_stdout, clippy::print_stderr, reason = "a lab tool")]

use std::path::{Path, PathBuf};
use std::str::FromStr as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use radix_common::network::NetworkDefinition;
use radixd_api_compat::guard::{GuardedListener, LIMITS};
use radixd_api_compat::http::{ApiState, MAX_LAG, NodeTip, router, system_now_ms};
use radixd_index_store::{Rows, Store};

fn status_kib(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The node's committed top, from its Core API (`/core/status/network-status`).
fn node_version(agent: &ureq::Agent, core_api: &str, network: &str) -> Option<u64> {
    let url = format!(
        "{}/core/status/network-status",
        core_api.trim_end_matches('/')
    );
    let body = format!(r#"{{"network":"{network}"}}"#);
    let mut response = agent
        .post(&url)
        .header("Content-Type", "application/json")
        .send(body.as_str())
        .ok()?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(1 << 16)
        .read_to_vec()
        .ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    json.get("current_state_identifier")?
        .get("state_version")?
        .as_u64()
}

fn serve(
    store: Arc<Store>,
    network: NetworkDefinition,
    port: u16,
    node_tip: Option<Arc<NodeTip>>,
    read_threads: usize,
) {
    let state = Arc::new(ApiState {
        store,
        network,
        max_lag: Some(MAX_LAG),
        now_ms: system_now_ms,
        node_tip,
        node: None,
        genesis_end: std::sync::OnceLock::new(),
    });
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder.worker_threads(2).enable_all();
    if read_threads > 0 {
        builder.max_blocking_threads(read_threads);
    }
    let Ok(runtime) = builder.build() else {
        eprintln!("the API runtime does not start");
        return;
    };
    runtime.block_on(async move {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => {
                let guarded = GuardedListener::new(listener, LIMITS);
                radixd_api_compat::serve::serve_guarded(
                    guarded,
                    router(state),
                    std::future::pending(),
                )
                .await;
            }
            Err(e) => eprintln!("port {port}: {e}"),
        }
    });
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (core_api, network, dir, port, hours, system_api, poll_ms, threads) = match args.as_slice()
    {
        [_, c, n, d, p, h] => (c, n, d, p, h, None, "200", "0"),
        [_, c, n, d, p, h, s] => (c, n, d, p, h, Some(s.clone()), "200", "0"),
        [_, c, n, d, p, h, s, ms] => (c, n, d, p, h, Some(s.clone()), ms.as_str(), "0"),
        [_, c, n, d, p, h, s, ms, t] => (c, n, d, p, h, Some(s.clone()), ms.as_str(), t.as_str()),
        _ => {
            return Err(
                "usage: soak_lab <core api url> <stokenet|mainnet> <index dir> <port> \
                        <hours> [<system api url> [<poll ms> [<read threads>]]]"
                    .into(),
            );
        }
    };
    let definition =
        NetworkDefinition::from_str(network).map_err(|_| format!("unknown network {network}"))?;
    let port: u16 = port.parse().map_err(|_| "port must be a number")?;
    let hours: f64 = hours.parse().map_err(|_| "hours must be a number")?;
    let poll = Duration::from_millis(poll_ms.parse().map_err(|_| "poll ms must be a number")?);
    let read_threads: usize = threads
        .parse()
        .map_err(|_| "read threads must be a number")?;
    let dir = PathBuf::from(dir);
    let store = Arc::new(Store::open(&dir, false).map_err(|e| format!("{e:?}"))?);
    let node_tip = system_api.is_some().then(|| Arc::new(NodeTip::new()));
    let api_store = Arc::clone(&store);
    let api_tip = node_tip.clone();
    std::thread::spawn(move || serve(api_store, definition, port, api_tip, read_threads));

    let source = radixd_sync::Source {
        core_api: core_api.clone(),
        network: network.clone(),
        limit: 1000,
        max_page_bytes: radixd_ledger_source::MAX_PAGE_BYTES,
        ahead: 4,
        attempts: 5,
        system_api,
    };
    let end = Instant::now() + Duration::from_secs_f64(hours * 3600.0);
    let errors = Arc::new(AtomicU64::new(0));
    {
        let (store, errors, node_tip, dir) = (
            Arc::clone(&store),
            Arc::clone(&errors),
            node_tip.clone(),
            dir.clone(),
        );
        let node = (core_api.clone(), network.clone());
        std::thread::spawn(move || lines(&store, &errors, node_tip.as_deref(), &dir, &node, end));
    }
    let keep_going = || Instant::now() < end;
    let on_top = |top: radixd_sync::NodeTop| {
        if let Some(tip) = &node_tip {
            tip.record(top.top, top.target, system_now_ms());
        }
    };
    while keep_going() {
        let mut pipeline = radixd_indexer::Pipeline::resume(Arc::clone(&store), 1 << 20)
            .map_err(|e| format!("{e:?}"))?;
        let result = if node_tip.is_some() {
            radixd_sync::follow_tip(&mut pipeline, &source, poll, &keep_going, &on_top, |_| {})
        } else {
            radixd_sync::follow_stream(&mut pipeline, &source, u64::MAX, |_| {})
        };
        match result {
            Ok(_) => std::thread::sleep(Duration::from_secs(1)),
            Err(e) => {
                let n = errors.fetch_add(1, Ordering::Relaxed) + 1;
                eprintln!("{} sync error {n}: {e:?}", utc_now());
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
    Ok(())
}

/// The minute lines, until `end`.
fn lines(
    store: &Store,
    errors: &AtomicU64,
    node_tip: Option<&NodeTip>,
    dir: &Path,
    (core_api, network): &(String, String),
    end: Instant,
) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    println!(
        "utc\tversion\tbehind_s\tnode_lag\tversions_min\trss_mib\tpeak_mib\tindex_mib\terrors\tmemtable_mib\tlevel"
    );
    let mut previous: Option<u64> = None;
    let mut next_line = Instant::now();
    while Instant::now() < end {
        std::thread::sleep(next_line.saturating_duration_since(Instant::now()));
        next_line += Duration::from_secs(60);
        let version = store.cursor().ok().flatten().unwrap_or(0);
        let now = system_now_ms();
        let round = radixd_api_compat::ledger::tip_round_ms(&store.view())
            .ok()
            .flatten();
        let behind_s = round.map_or(-1, |ms| (now - ms) / 1000);
        // Read after the index, so a version committed meanwhile shows as lag, never as lead.
        let node_lag = node_version(&agent, core_api, network).map_or(-1, |top| {
            i64::try_from(top.saturating_sub(version)).unwrap_or(i64::MAX)
        });
        let level = node_tip
            .zip(round)
            .is_some_and(|(tip, round)| tip.level_with(version, round, now));
        println!(
            "{}\t{version}\t{behind_s}\t{node_lag}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            utc_now(),
            previous.map_or(0, |p| version.saturating_sub(p)),
            status_kib("VmRSS:") / 1024,
            status_kib("VmHWM:") / 1024,
            dir_bytes(dir) >> 20,
            errors.load(Ordering::Relaxed),
            store.memtable_bytes().unwrap_or(0) >> 20,
            u8::from(level)
        );
        previous = Some(version);
    }
}
