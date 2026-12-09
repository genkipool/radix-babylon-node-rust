//! Lab server: `api_lab <index> <stokenet|mainnet> <port>` serves the compatible routes from an
//! index (opened read-write: stop anything else using it, or point at a copy) on 127.0.0.1.

#![allow(clippy::print_stdout, reason = "a lab tool")]

use std::sync::Arc;

use radix_common::network::NetworkDefinition;
use radixd_api_compat::http::{ApiState, router};
use radixd_index_store::Store;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, index, network, port] = args.as_slice() else {
        return Err("usage: api_lab <index> <stokenet|mainnet> <port>".into());
    };
    let network = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let state = Arc::new(ApiState {
        store: Arc::new(store),
        network,
        max_lag: Some(radixd_api_compat::http::MAX_LAG),
        now_ms: radixd_api_compat::http::system_now_ms,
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
        axum::serve(listener, router(state))
            .await
            .map_err(|e| e.to_string())
    })
}
