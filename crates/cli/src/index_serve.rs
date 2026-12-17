//! The API's listener: every request passes the `Host` check (see `radixd_api_compat::host`),
//! then is answered from the index once it is open, `NotSyncedUpError` before.

use radixd_api_compat::guard::{GuardedListener, LIMITS};

use super::*;

/// Serves the API until `stop`: from the index once `ready`, `NotSyncedUpError` before.
pub(super) fn serve(
    listener: std::net::TcpListener,
    ready: &Arc<OnceLock<axum::Router>>,
    stop: &Arc<AtomicBool>,
    hosts: HostRule,
) {
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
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
        let _ = axum::serve(guarded, app)
            .with_graceful_shutdown(stopped)
            .await;
    });
}
