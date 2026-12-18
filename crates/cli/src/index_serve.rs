//! The API's listener: every request passes the `Host` check (see `radixd_api_compat::host`),
//! then is answered from the index once it is open, `NotSyncedUpError` before.

use radixd_api_compat::guard::{GuardedListener, LIMITS};

use super::*;

/// The API's runtime: 2 async threads and at most `read_threads` (at least 1) for index reads.
pub(super) fn api_runtime(read_threads: usize) -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(read_threads.max(1))
        .enable_all()
        .build()
}

/// Serves the API until `stop`: from the index once `ready`, `NotSyncedUpError` before.
/// Index reads run on at most `read_threads` threads (`[index] api_read_threads`); more wait
/// their turn, so a busy API cannot take the CPU the node needs.
pub(super) fn serve(
    listener: std::net::TcpListener,
    ready: &Arc<OnceLock<axum::Router>>,
    stop: &Arc<AtomicBool>,
    hosts: HostRule,
    read_threads: usize,
) {
    let Ok(runtime) = api_runtime(read_threads) else {
        return;
    };
    let (ready, stop) = (Arc::clone(ready), Arc::clone(stop));
    runtime.block_on(async move {
        let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
            return;
        };
        let stopped = async move {
            while !stop.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let ready = Arc::clone(&ready);
            let host = request.headers().get(axum::http::header::HOST);
            let allowed = hosts.allows(host.map(axum::http::HeaderValue::as_bytes));
            async move {
                if !allowed {
                    return radixd_api_compat::host::refused();
                }
                match ready.get() {
                    Some(routes) => match routes.clone().oneshot(request).await {
                        Ok(answer) => answer,
                        Err(never) => match never {},
                    },
                    None => waiting_for_index(),
                }
            }
        });
        let guarded = GuardedListener::new(listener, LIMITS);
        radixd_api_compat::serve::serve_guarded(guarded, app, stopped).await;
    });
}

#[cfg(test)]
#[path = "index_serve_tests.rs"]
mod tests;
