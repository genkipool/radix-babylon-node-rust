//! The one HTTP client for the node's N10a stream: the page's URL and the POST that fetches it,
//! tried again with backoff. The index's follower and the Parquet export both use it, so the
//! two never drift apart. What the body says is checked by `radixd-ledger-source`, not here.
// Its numbers come from outside: every sum says what it does when it does not fit.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![warn(missing_docs)]

use std::time::{Duration, Instant};

use radixd_ledger_source::STREAM_PATH;

/// The first wait after a failed attempt; each later one doubles, up to [`MAX_WAIT`].
pub const FIRST_WAIT: Duration = Duration::from_secs(1);
/// The longest wait between two attempts.
pub const MAX_WAIT: Duration = Duration::from_secs(30);
/// How often a wait between attempts looks whether to stop.
const STOP_CHECK: Duration = Duration::from_millis(100);

/// The stream's URL under the Core API at `core_api` (a trailing `/` is allowed).
#[must_use]
pub fn stream_url(core_api: &str) -> String {
    format!("{}{STREAM_PATH}", core_api.trim_end_matches('/'))
}

/// The wait after `wait`: twice as long, never over [`MAX_WAIT`].
#[must_use]
pub fn next_wait(wait: Duration) -> Duration {
    wait.saturating_mul(2).min(MAX_WAIT)
}

/// Why a page request got no page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostError {
    /// The node has pruned the versions asked for (`410 Gone`): asking again changes nothing.
    Pruned,
    /// The node has no such stream (`404 Not Found`), as the official releases: asking again
    /// changes nothing.
    NotServed,
    /// The last failure's text.
    Failed(String),
}

/// The status a node answers with when it has pruned the versions asked for.
const GONE: u16 = 410;
/// The status of a node without the stream's route.
pub const NO_SUCH_ROUTE: u16 = 404;

/// How to post a page request.
pub struct Post<'a> {
    /// The connection, reused from page to page.
    pub agent: &'a ureq::Agent,
    /// The stream's URL ([`stream_url`]).
    pub url: &'a str,
    /// How many times to try (at least once).
    pub attempts: u32,
    /// Bodies larger than this are refused.
    pub max_bytes: usize,
    /// Asked before each attempt and during each wait: `false` ends the post at once.
    pub keep_going: &'a dyn Fn() -> bool,
}

impl std::fmt::Debug for Post<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Post")
            .field("url", &self.url)
            .field("attempts", &self.attempts)
            .field("max_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}

impl Post<'_> {
    /// Posts `body` (a JSON page request) and returns the answer's bytes. A failed request is
    /// tried again after [`FIRST_WAIT`], doubling up to [`MAX_WAIT`]; a body that cannot be read
    /// whole is not, because the node answered, nor is a request for versions the node has
    /// pruned or to a node without the stream. After the last attempt nothing waits.
    ///
    /// # Errors
    /// [`PostError`].
    pub fn send(&self, body: &str) -> Result<Vec<u8>, PostError> {
        let mut wait = FIRST_WAIT;
        let mut last = String::new();
        let attempts = self.attempts.max(1);
        for attempt in 1..=attempts {
            if !(self.keep_going)() {
                break;
            }
            match self
                .agent
                .post(self.url)
                .header("Content-Type", "application/json")
                .send(body)
            {
                Ok(mut response) => {
                    return response
                        .body_mut()
                        .with_config()
                        .limit(u64::try_from(self.max_bytes).unwrap_or(u64::MAX))
                        .read_to_vec()
                        .map_err(|e| PostError::Failed(e.to_string()));
                }
                Err(ureq::Error::StatusCode(GONE)) => return Err(PostError::Pruned),
                Err(ureq::Error::StatusCode(NO_SUCH_ROUTE)) => return Err(PostError::NotServed),
                Err(e) => last = e.to_string(),
            }
            if attempt == attempts {
                break;
            }
            let since = Instant::now();
            while (self.keep_going)() {
                let left = wait.saturating_sub(since.elapsed());
                if left.is_zero() {
                    break;
                }
                std::thread::sleep(STOP_CHECK.min(left));
            }
            wait = next_wait(wait);
        }
        Err(PostError::Failed(last))
    }
}

#[cfg(test)]
mod tests;
