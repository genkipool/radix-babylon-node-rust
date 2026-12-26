//! The node's Core API, as the Gateway-compatible API asks it for what only the node can answer.

use std::time::Duration;

use radixd_api_compat::http::{CoreApi, NodeAnswer};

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
                .http_status_as_error(false)
                .build()
                .into(),
            base: core_api.trim_end_matches('/').to_owned(),
        }
    }
}

impl CoreApi for CoreClient {
    fn post(&self, path: &str, body: &[u8], within: Duration) -> NodeAnswer {
        let why = |error: ureq::Error| match error {
            ureq::Error::Timeout(_) => format!("timeout after {within:?}"),
            other => other.to_string(),
        };
        let mut answer = self
            .agent
            .post(&format!("{}{path}", self.base))
            .config()
            .timeout_global(Some(within))
            .build()
            .header("Content-Type", "application/json")
            // The node keeps the end of an answer of over 64 KB until the rest is acknowledged,
            // which takes 40 ms; closing sends it at once, and a connection costs 0.1.
            .header("Connection", "close")
            .send(body)
            .map_err(why)?;
        let status = answer.status().as_u16();
        let bytes = answer
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .map_err(why)?;
        Ok((status, bytes))
    }
}

#[cfg(test)]
#[path = "index_node_tests.rs"]
mod tests;
