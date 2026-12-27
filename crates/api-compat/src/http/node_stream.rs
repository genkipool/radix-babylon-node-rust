//! The node's stream of transactions, for the routes that tell them: how it is asked, and why it
//! may tell none.

use std::time::Duration;

use axum::response::Response;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::cost::{Busy, Work};
use crate::http::ApiState;
use crate::http::errors::internal;
use crate::http::node::{NotAsked, asked, does_not_read, message_in, refused};
use crate::turns::Turns;

/// The longest answer waited for: the largest transactions take the node a second or two.
const WITHIN: Duration = Duration::from_secs(10);

/// How many transactions the node is asked for at once for this API; more wait, holding no
/// thread.
pub(super) const AT_ONCE: usize = 8;
static TRANSACTIONS: Turns = Turns::new(AT_ONCE, Work::Transactions);

/// Why the node's stream gave no transactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Untold {
    /// It has pruned some of what was asked for: the first version it still has.
    Pruned(u64),
    /// It gave nothing of use: why, for the operator.
    Unusable(String),
    /// Too many ask it now.
    Busy,
}

impl From<Busy> for Untold {
    fn from(why: Busy) -> Self {
        NotAsked::from(why).into()
    }
}

impl From<NotAsked> for Untold {
    fn from(why: NotAsked) -> Self {
        match why {
            NotAsked::Busy => Self::Busy,
            NotAsked::Failed(why) => Self::Unusable(why),
        }
    }
}

impl Untold {
    /// Its answer is not what this API knows how to read.
    pub(super) fn unread(why: impl std::fmt::Display) -> Self {
        Self::Unusable(does_not_read(why))
    }

    fn not_asked(self) -> NotAsked {
        match self {
            Self::Busy => NotAsked::Busy,
            Self::Unusable(why) => NotAsked::Failed(why),
            Self::Pruned(first) => NotAsked::Failed(format!(
                "it has pruned that version; the first it still has is {first}"
            )),
        }
    }
}

/// The answer to a client whose transactions the node did not give.
pub(super) fn not_told(why: Untold) -> Response {
    let why = why.not_asked();
    why.answer("the node did not give the transaction")
}

/// The first version a node that has pruned still has, as its `410 Gone` tells it: the only
/// number of its message.
fn first_kept(refusal: &[u8]) -> Option<u64> {
    message_in(refusal)?
        .split(' ')
        .find_map(|word| word.parse().ok())
}

/// What the node's stream answers `request` with.
pub(super) async fn stream<R: DeserializeOwned + Send + 'static>(
    api: &ApiState,
    request: Value,
) -> Result<R, Untold> {
    ask(api, "/core/stream/transactions", request).await
}

/// What the node answers `request` with at `path`.
pub(super) async fn ask<R: DeserializeOwned + Send + 'static>(
    api: &ApiState,
    path: &'static str,
    request: Value,
) -> Result<R, Untold> {
    let request = (path, request);
    let said = asked(api, &TRANSACTIONS, request, WITHIN, |answer| {
        let (status, body) = answer.map_err(Untold::Unusable)?;
        if status == 200 {
            return serde_json::from_slice(&body).map_err(Untold::unread);
        }
        match (status, first_kept(&body)) {
            (410, Some(first)) => Err(Untold::Pruned(first)),
            _ => Err(Untold::Unusable(refused(status, &body))),
        }
    })
    .await;
    said?
}

/// The error of a transaction whose round neither the index nor the node tells.
pub(super) fn no_round() -> Response {
    internal("the transaction's round is not known")
}

#[cfg(test)]
#[test]
fn why_the_node_told_nothing_is_said_as_it_is() {
    let pruned = "it has pruned that version; the first it still has is 47";
    let said = Untold::Pruned(47).not_asked();
    assert_eq!(said, NotAsked::Failed(pruned.into()));
    for why in [NotAsked::Busy, NotAsked::Failed("refused".into())] {
        assert_eq!(Untold::from(why.clone()).not_asked(), why);
    }
    assert_eq!(Untold::from(Busy).not_asked(), NotAsked::Busy);
}
