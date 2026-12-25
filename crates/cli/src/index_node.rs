//! The node's Core API, as the Gateway-compatible API asks it for what only the node can answer.

use std::time::Duration;

use radixd_api_compat::http::CoreApi;

/// The longest answer waited for: the Gateway's client gives up sooner or at the same time.
const TIMEOUT: Duration = Duration::from_secs(10);
/// A receipt of the largest transaction is far below this.
const MAX_ANSWER: u64 = 64 * 1024 * 1024;

/// A client of the Core API at one address.
#[derive(Debug)]
pub(crate) struct CoreClient {
    agent: ureq::Agent,
    /// Without a slash at the end: the paths asked begin with one.
    base: String,
}

impl CoreClient {
    pub(crate) fn new(core_api: &str) -> Self {
        Self {
            agent: ureq::Agent::config_builder()
                .timeout_global(Some(TIMEOUT))
                .http_status_as_error(false)
                .build()
                .into(),
            base: core_api.trim_end_matches('/').to_owned(),
        }
    }
}

impl CoreApi for CoreClient {
    fn post(&self, path: &str, body: &[u8]) -> Option<(u16, Vec<u8>)> {
        let mut answer = self
            .agent
            .post(&format!("{}{path}", self.base))
            .header("Content-Type", "application/json")
            .send(body)
            .ok()?;
        let status = answer.status().as_u16();
        let bytes = answer
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .ok()?;
        Some((status, bytes))
    }
}

#[cfg(test)]
#[path = "index_node_tests.rs"]
mod tests;
