//! Lab server: `api_lab <index> <stokenet|mainnet> <port>` serves the compatible routes from an
//! index (opened read-write: stop anything else using it, or point at a copy) on 127.0.0.1.
//! `RADIXD_LAB_NODE` is the Core API of a node to ask what only a node can answer.

#![allow(clippy::print_stdout, reason = "a lab tool")]

use std::str::FromStr as _;
use std::sync::Arc;
use std::time::Duration;

use radix_common::network::NetworkDefinition;
use radixd_api_compat::http::{ApiState, CoreApi, NodeAnswer, router};
use radixd_index_store::Store;

/// The node at one Core API address.
#[derive(Debug)]
struct Node(String);

impl CoreApi for Node {
    fn post(&self, path: &str, body: &[u8], within: Duration) -> NodeAnswer {
        let mut answer = ureq::post(&format!("{}{path}", self.0))
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(within))
            .build()
            .header("Content-Type", "application/json")
            // As `radixd` itself: the end of a large answer would wait 40 ms.
            .header("Connection", "close")
            .send(body)
            .map_err(|e| e.to_string())?;
        let status = answer.status().as_u16();
        // As much as `radixd` itself reads: genesis alone fills an answer of 16 MB.
        let body = answer.body_mut().with_config().limit(64 << 20);
        Ok((status, body.read_to_vec().map_err(|e| e.to_string())?))
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    // `any-lag`: answer however far behind the index is (a lab index left still), instead of
    // refusing past 30 s as the Gateway does.
    let (index, network, port, max_lag) = match args.as_slice() {
        [_, i, n, p] => (i, n, p, Some(radixd_api_compat::http::MAX_LAG)),
        [_, i, n, p, lag] if lag == "any-lag" => (i, n, p, None),
        _ => return Err("usage: api_lab <index> <stokenet|mainnet> <port> [any-lag]".into()),
    };
    let network =
        NetworkDefinition::from_str(network).map_err(|_| format!("unknown network {network}"))?;
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let state = Arc::new(ApiState {
        store: Arc::new(store),
        network,
        max_lag,
        now_ms: radixd_api_compat::http::system_now_ms,
        node_tip: None,
        node: std::env::var("RADIXD_LAB_NODE")
            .ok()
            .map(|url| Arc::new(Node(url)) as Arc<dyn CoreApi>),
        genesis_end: std::sync::OnceLock::new(),
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind((
            "127.0.0.1",
            port.parse::<u16>().map_err(|e| e.to_string())?,
        ))
        .await
        .map_err(|e| e.to_string())?;
        println!(
            "serving on {}",
            listener.local_addr().map_err(|e| e.to_string())?
        );
        let guarded = radixd_api_compat::guard::GuardedListener::new(
            listener,
            radixd_api_compat::guard::LIMITS,
        );
        radixd_api_compat::serve::serve_guarded(guarded, router(state), std::future::pending())
            .await;
        Ok(())
    })
}
